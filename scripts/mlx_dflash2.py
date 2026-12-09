"""DFlash2 block-diffusion speculative decoding for SenseNova-Loop in MLX.

Implements the DFlash2 draft architecture from OpenSenseNova/SenseSpec (MIT)
for `sensenova/SenseNova-Loop-9B-DFlash2` on Apple Silicon MLX, including:
  - DFlashGroupedConv (dynamic per-group short convolution around attn & MLP)
  - CandidateSelector (low-rank predecessor/successor bigram candidate reranker)
  - Dual-source KV attention (cached projected target context + bidirectional draft block)
  - Exact zero-replay rollback for hybrid KVCache + GatedDeltaNet ArraysCache
  - Lossless verification matching greedy and stochastic target decoding
"""

from __future__ import annotations

import json
import math
import os
import time
from dataclasses import dataclass, field
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Iterator

import mlx.core as mx
import mlx.nn as nn


@dataclass
class DFlash2Config:
    hidden_size: int = 4096
    intermediate_size: int = 8192
    num_hidden_layers: int = 5
    num_attention_heads: int = 16
    num_key_value_heads: int = 4
    head_dim: int = 256
    vocab_size: int = 248320
    rms_norm_eps: float = 1e-6
    max_position_embeddings: int = 262144
    rope_theta: float = 10_000_000.0
    layer_types: list[str] = field(
        default_factory=lambda: [
            "sliding_attention",
            "sliding_attention",
            "sliding_attention",
            "sliding_attention",
            "full_attention",
        ]
    )
    sliding_window: int | None = 2048
    block_size: int = 8
    conv_kernel_size: int = 2
    conv_group_size: int = 16
    selector_rank: int = 256
    selector_top_k: int = 16
    mask_token_id: int = 248044
    target_feature_sources: list[int | str] = field(
        default_factory=lambda: [3, 27, 51, 54, "final_postnorm"]
    )
    input_embedding_scale: float = 1.0
    output_multiplier: float = 1.0
    final_logit_softcapping: float | None = None
    fc_norm: bool = False

    @classmethod
    def from_dict(cls, raw: dict[str, Any]) -> "DFlash2Config":
        dc = raw.get("dflash_config") or {}
        rope_params = raw.get("rope_parameters") or {}
        rope_theta = float(
            rope_params.get("rope_theta", raw.get("rope_theta", 10_000_000.0))
        )
        num_layers = int(raw.get("num_hidden_layers", 5))
        layer_types = list(raw.get("layer_types") or ["full_attention"] * num_layers)
        sources = raw.get("target_feature_sources")
        if sources is None:
            sources = list(dc.get("target_layer_ids") or raw.get("target_layer_ids") or [3, 27, 51, 54])
        hidden_size = int(raw.get("hidden_size", 4096))
        num_heads = int(raw.get("num_attention_heads", 16))
        return cls(
            hidden_size=hidden_size,
            intermediate_size=int(raw.get("intermediate_size", 8192)),
            num_hidden_layers=num_layers,
            num_attention_heads=num_heads,
            num_key_value_heads=int(raw.get("num_key_value_heads", 4)),
            head_dim=int(raw.get("head_dim", hidden_size // num_heads)),
            vocab_size=int(raw.get("vocab_size", 248320)),
            rms_norm_eps=float(raw.get("rms_norm_eps", 1e-6)),
            max_position_embeddings=int(raw.get("max_position_embeddings", 262144)),
            rope_theta=rope_theta,
            layer_types=layer_types,
            sliding_window=raw.get("sliding_window", 2048),
            block_size=int(dc.get("block_size", raw.get("block_size", 8))),
            conv_kernel_size=int(dc.get("conv_kernel_size", raw.get("conv_kernel_size", 2))),
            conv_group_size=int(dc.get("conv_group_size", raw.get("conv_group_size", 16))),
            selector_rank=int(dc.get("selector_rank", raw.get("selector_rank", 256))),
            selector_top_k=int(dc.get("selector_top_k", raw.get("selector_top_k", 16))),
            mask_token_id=int(dc.get("mask_token_id", raw.get("mask_token_id", 248044))),
            target_feature_sources=list(sources),
            input_embedding_scale=float(
                dc.get("input_embedding_scale", raw.get("input_embedding_scale", 1.0))
            ),
            output_multiplier=float(
                dc.get("output_multiplier", raw.get("output_multiplier", 1.0))
            ),
            final_logit_softcapping=dc.get(
                "final_logit_softcapping", raw.get("final_logit_softcapping")
            ),
            fc_norm=bool(raw.get("fc_norm", False)),
        )


def _apply_rope_at_positions(
    x: mx.array,
    position_ids: mx.array,
    head_dim: int,
    base: float,
) -> mx.array:
    """Apply NeoX/HF-style RoPE (rotate_half) to x [B, H, T, D] at explicit position_ids [B, T]."""
    inv_freq = 1.0 / (base ** (mx.arange(0, head_dim, 2, dtype=mx.float32) / head_dim))
    # angles: [B, T, D/2]
    angles = position_ids.astype(mx.float32)[..., None] * inv_freq[None, None, :]
    cos = mx.concatenate([mx.cos(angles), mx.cos(angles)], axis=-1)[:, None, :, :].astype(x.dtype)
    sin = mx.concatenate([mx.sin(angles), mx.sin(angles)], axis=-1)[:, None, :, :].astype(x.dtype)
    half = head_dim // 2
    x1 = x[..., :half]
    x2 = x[..., half:]
    rotated = mx.concatenate([-x2, x1], axis=-1)
    return (x * cos) + (rotated * sin)


class DFlashGroupedConv(nn.Module):
    """Dynamic grouped causal short-conv within each draft block."""

    def __init__(
        self,
        hidden_size: int,
        block_size: int,
        kernel_size: int,
        group_size: int,
    ) -> None:
        super().__init__()
        self.block_size = int(block_size)
        self.kernel_size = int(kernel_size)
        self.group_size = int(group_size)
        self.num_groups = int(hidden_size) // self.group_size
        base = mx.zeros((2, self.kernel_size, hidden_size), dtype=mx.float32)
        base = mx.concatenate(
            [mx.ones((2, 1, hidden_size), dtype=mx.float32), base[:, 1:, :]],
            axis=1,
        )
        self.base_kernel = base
        self.kernel_projection = nn.Linear(
            hidden_size,
            2 * self.kernel_size * self.num_groups,
            bias=False,
        )

    def _convolve(
        self,
        hidden_states: mx.array,
        dynamic_kernel: mx.array,
        side: int,
    ) -> mx.array:
        batch, length, hidden_size = hidden_states.shape
        blocks = hidden_states.reshape(-1, self.block_size, self.num_groups, self.group_size)
        dynamic = dynamic_kernel.reshape(-1, self.block_size, self.kernel_size, self.num_groups)
        base = self.base_kernel[side].reshape(
            1, 1, self.kernel_size, self.num_groups, self.group_size
        )
        coefficients = base.astype(hidden_states.dtype) + dynamic[..., None]

        output = coefficients[:, :, 0] * blocks
        for offset in range(1, self.kernel_size):
            zeros = mx.zeros(
                (blocks.shape[0], offset, self.num_groups, self.group_size),
                dtype=blocks.dtype,
            )
            shifted = mx.concatenate([zeros, blocks[:, :-offset]], axis=1)
            output = output + coefficients[:, :, offset] * shifted
        return output.reshape(batch, length, hidden_size)

    def prepare(self, hidden_states: mx.array) -> tuple[mx.array, mx.array]:
        dynamic = self.kernel_projection(hidden_states).reshape(
            *hidden_states.shape[:-1],
            2,
            self.kernel_size,
            self.num_groups,
        )
        return self._convolve(hidden_states, dynamic[..., 0, :, :], 0), dynamic[..., 1, :, :]

    def finish(self, hidden_states: mx.array, dynamic_kernel: mx.array) -> mx.array:
        return self._convolve(hidden_states, dynamic_kernel, 1)


class CandidateSelector(nn.Module):
    """Low-rank predecessor/successor bigram candidate selector for DFlash2."""

    def __init__(self, hidden_size: int, vocab_size: int, rank: int, top_k: int) -> None:
        super().__init__()
        self.top_k = int(top_k)
        self.predecessor_codebook = mx.zeros((vocab_size, rank), dtype=mx.bfloat16)
        self.successor_codebook = mx.zeros((vocab_size, rank), dtype=mx.bfloat16)
        self.hidden_projection = nn.Linear(hidden_size, rank, bias=False)

    def select_block(
        self,
        hidden_states: mx.array,
        logits: mx.array,
        anchor_id: int,
        *,
        grammar_snapshot: Any | None = None,
        history_tokens: list[int] | None = None,
    ) -> list[int]:
        """Autoregressively select the block_size - 1 drafted tokens conditioned on anchor_id.

        When `grammar_snapshot` is provided (e.g. a cloned llguidance `_JsonGrammar`),
        each draft position is masked by the live grammar state before top-k candidate
        scoring so every drafted token is guaranteed grammar-valid.

        Args:
            hidden_states: [1, B, hidden_size] final draft hidden states
            logits: [1, B, vocab_size] target lm_head logits over the draft block
            anchor_id: committed anchor token id at position 0
        Returns:
            list of B - 1 drafted token ids (for positions 1..B-1)
        """
        block_size = int(logits.shape[1])
        proj_h = self.hidden_projection(hidden_states[0])  # [B, rank]
        k = min(self.top_k, int(logits.shape[-1]))
        h_all = proj_h[1:].astype(mx.float32)  # [B-1, rank]

        if grammar_snapshot is None:
            # Fast batched top-k path when no stateful grammar mask is active
            pos_logits = logits[0, 1:, :]  # [B-1, V]
            top_idx = mx.argpartition(pos_logits, -k, axis=-1)[:, -k:]  # [B-1, k]
            unary = mx.take_along_axis(pos_logits, top_idx, axis=-1).astype(mx.float32)  # [B-1, k]
            succ_emb = self.successor_codebook[top_idx].astype(mx.float32)  # [B-1, k, rank]

            prev_id = anchor_id
            drafted: list[int] = []
            for idx in range(block_size - 1):
                pred_vec = self.predecessor_codebook[prev_id].astype(mx.float32) * h_all[idx]
                bigram = mx.sum(succ_emb[idx] * pred_vec[None, :], axis=-1)
                scores = unary[idx] + bigram
                best = int(mx.argmax(scores).item())
                chosen = int(top_idx[idx, best].item())
                drafted.append(chosen)
                prev_id = chosen
            return drafted

        # Grammar-constrained sequential candidate selection
        draft_history = list(history_tokens) if history_tokens is not None else [anchor_id]
        prev_id = anchor_id
        drafted = []
        for idx in range(block_size - 1):
            tok_arr = mx.array(draft_history, dtype=mx.int32)
            masked_2d = grammar_snapshot(tok_arr, logits[0, idx + 1 : idx + 2, :])
            masked_1d = masked_2d[0]
            top_idx_1d = mx.argpartition(masked_1d, -k, axis=-1)[-k:]  # [k]
            unary_1d = masked_1d[top_idx_1d].astype(mx.float32)  # [k]
            succ_emb_1d = self.successor_codebook[top_idx_1d].astype(mx.float32)  # [k, rank]
            pred_vec = self.predecessor_codebook[prev_id].astype(mx.float32) * h_all[idx]
            bigram = mx.sum(succ_emb_1d * pred_vec[None, :], axis=-1)
            scores = unary_1d + bigram
            best = int(mx.argmax(scores).item())
            chosen = int(top_idx_1d[best].item())
            drafted.append(chosen)
            draft_history.append(chosen)
            prev_id = chosen
        return drafted


class DFlash2Attention(nn.Module):
    """Dual-source KV attention with cached context KV and optional sliding window."""

    def __init__(self, config: DFlash2Config, layer_type: str) -> None:
        super().__init__()
        self.hidden_size = config.hidden_size
        self.num_heads = config.num_attention_heads
        self.num_kv_heads = config.num_key_value_heads
        self.head_dim = config.head_dim
        self.rope_theta = config.rope_theta
        self.scale = 1.0 / math.sqrt(self.head_dim)
        self.sliding_window = (
            config.sliding_window if layer_type == "sliding_attention" else None
        )

        self.q_proj = nn.Linear(self.hidden_size, self.num_heads * self.head_dim, bias=False)
        self.k_proj = nn.Linear(self.hidden_size, self.num_kv_heads * self.head_dim, bias=False)
        self.v_proj = nn.Linear(self.hidden_size, self.num_kv_heads * self.head_dim, bias=False)
        self.o_proj = nn.Linear(self.num_heads * self.head_dim, self.hidden_size, bias=False)
        self.q_norm = nn.RMSNorm(self.head_dim, eps=config.rms_norm_eps)
        self.k_norm = nn.RMSNorm(self.head_dim, eps=config.rms_norm_eps)

    def __call__(
        self,
        draft_hidden: mx.array,
        new_context_hidden: mx.array | None,
        draft_position_ids: mx.array,
        new_context_position_ids: mx.array | None,
        ctx_kv_cache: list[mx.array | None],
    ) -> mx.array:
        bsz, draft_len, _ = draft_hidden.shape

        # Update cached context KV only for newly accepted target tokens
        if new_context_hidden is not None and new_context_hidden.shape[1] > 0:
            ctx_len = int(new_context_hidden.shape[1])
            k_new = self.k_proj(new_context_hidden).reshape(
                bsz, ctx_len, self.num_kv_heads, self.head_dim
            )
            k_new = self.k_norm(k_new).transpose(0, 2, 1, 3)
            k_new = _apply_rope_at_positions(
                k_new, new_context_position_ids, self.head_dim, self.rope_theta
            )
            v_new = (
                self.v_proj(new_context_hidden)
                .reshape(bsz, ctx_len, self.num_kv_heads, self.head_dim)
                .transpose(0, 2, 1, 3)
            )
            if ctx_kv_cache[0] is None:
                k_ctx, v_ctx = k_new, v_new
            else:
                k_ctx = mx.concatenate([ctx_kv_cache[0], k_new], axis=2)
                v_ctx = mx.concatenate([ctx_kv_cache[1], v_new], axis=2)
            if self.sliding_window is not None and k_ctx.shape[2] > self.sliding_window:
                k_ctx = k_ctx[:, :, -self.sliding_window :, :]
                v_ctx = v_ctx[:, :, -self.sliding_window :, :]
            ctx_kv_cache[0] = k_ctx
            ctx_kv_cache[1] = v_ctx

        # Draft Q, K, V
        q = self.q_proj(draft_hidden).reshape(bsz, draft_len, self.num_heads, self.head_dim)
        q = self.q_norm(q).transpose(0, 2, 1, 3)
        q = _apply_rope_at_positions(q, draft_position_ids, self.head_dim, self.rope_theta)

        k_draft = self.k_proj(draft_hidden).reshape(
            bsz, draft_len, self.num_kv_heads, self.head_dim
        )
        k_draft = self.k_norm(k_draft).transpose(0, 2, 1, 3)
        k_draft = _apply_rope_at_positions(
            k_draft, draft_position_ids, self.head_dim, self.rope_theta
        )
        v_draft = (
            self.v_proj(draft_hidden)
            .reshape(bsz, draft_len, self.num_kv_heads, self.head_dim)
            .transpose(0, 2, 1, 3)
        )

        if ctx_kv_cache[0] is not None:
            k_full = mx.concatenate([ctx_kv_cache[0], k_draft], axis=2)
            v_full = mx.concatenate([ctx_kv_cache[1], v_draft], axis=2)
        else:
            k_full, v_full = k_draft, v_draft

        # Non-causal bidirectional attention over [context_kv, draft_kv]
        out = mx.fast.scaled_dot_product_attention(
            q, k_full, v_full, scale=self.scale, mask=None
        )
        out = out.transpose(0, 2, 1, 3).reshape(bsz, draft_len, self.num_heads * self.head_dim)
        return self.o_proj(out)


class DFlashMLP(nn.Module):
    def __init__(self, config: DFlash2Config) -> None:
        super().__init__()
        self.gate_proj = nn.Linear(config.hidden_size, config.intermediate_size, bias=False)
        self.up_proj = nn.Linear(config.hidden_size, config.intermediate_size, bias=False)
        self.down_proj = nn.Linear(config.intermediate_size, config.hidden_size, bias=False)

    def __call__(self, x: mx.array) -> mx.array:
        return self.down_proj(nn.silu(self.gate_proj(x)) * self.up_proj(x))


class DFlash2DecoderLayer(nn.Module):
    def __init__(self, config: DFlash2Config, layer_type: str) -> None:
        super().__init__()
        self.self_attn = DFlash2Attention(config, layer_type)
        self.mlp = DFlashMLP(config)
        self.input_layernorm = nn.RMSNorm(config.hidden_size, eps=config.rms_norm_eps)
        self.post_attention_layernorm = nn.RMSNorm(config.hidden_size, eps=config.rms_norm_eps)
        self.attention_conv = DFlashGroupedConv(
            hidden_size=config.hidden_size,
            block_size=config.block_size,
            kernel_size=config.conv_kernel_size,
            group_size=config.conv_group_size,
        )
        self.mlp_conv = DFlashGroupedConv(
            hidden_size=config.hidden_size,
            block_size=config.block_size,
            kernel_size=config.conv_kernel_size,
            group_size=config.conv_group_size,
        )

    def __call__(
        self,
        draft_hidden: mx.array,
        new_context_hidden: mx.array | None,
        draft_position_ids: mx.array,
        new_context_position_ids: mx.array | None,
        ctx_kv_cache: list[mx.array | None],
    ) -> mx.array:
        residual = draft_hidden
        h = self.input_layernorm(draft_hidden)
        h, attn_kernel = self.attention_conv.prepare(h)
        h = self.self_attn(
            draft_hidden=h,
            new_context_hidden=new_context_hidden,
            draft_position_ids=draft_position_ids,
            new_context_position_ids=new_context_position_ids,
            ctx_kv_cache=ctx_kv_cache,
        )
        h = self.attention_conv.finish(h, attn_kernel)
        draft_hidden = residual + h

        residual = draft_hidden
        h = self.post_attention_layernorm(draft_hidden)
        h, mlp_kernel = self.mlp_conv.prepare(h)
        h = self.mlp(h)
        h = self.mlp_conv.finish(h, mlp_kernel)
        return residual + h


class DFlash2DraftModel(nn.Module):
    """DFlash2 block-diffusion draft model in MLX."""

    def __init__(self, config: DFlash2Config) -> None:
        super().__init__()
        self.config = config
        proj_in = len(config.target_feature_sources) * config.hidden_size
        self.fc = nn.Linear(proj_in, config.hidden_size, bias=False)
        self.hidden_norm = nn.RMSNorm(config.hidden_size, eps=config.rms_norm_eps)
        self.layers = [
            DFlash2DecoderLayer(config, ltype) for ltype in config.layer_types
        ]
        self.norm = nn.RMSNorm(config.hidden_size, eps=config.rms_norm_eps)
        self.candidate_selector = CandidateSelector(
            hidden_size=config.hidden_size,
            vocab_size=config.vocab_size,
            rank=config.selector_rank,
            top_k=config.selector_top_k,
        )

    def make_context_cache(self) -> list[list[mx.array | None]]:
        return [[None, None] for _ in range(len(self.layers))]

    def project_context(self, tapped_features: list[mx.array]) -> mx.array:
        concat = mx.concatenate(tapped_features, axis=-1).astype(self.fc.weight.dtype)
        return self.hidden_norm(self.fc(concat))

    def __call__(
        self,
        noise_embedding: mx.array,
        new_context_feature: mx.array | None,
        draft_position_ids: mx.array,
        new_context_position_ids: mx.array | None,
        ctx_kv_caches: list[list[mx.array | None]],
    ) -> mx.array:
        h = noise_embedding * self.config.input_embedding_scale
        if new_context_feature is not None:
            h = h.astype(new_context_feature.dtype)
        for idx, layer in enumerate(self.layers):
            h = layer(
                draft_hidden=h,
                new_context_hidden=new_context_feature,
                draft_position_ids=draft_position_ids,
                new_context_position_ids=new_context_position_ids,
                ctx_kv_cache=ctx_kv_caches[idx],
            )
        return self.norm(h)


_SERVING_KEY_REMAP = (
    ("context_proj.", "fc."),
    ("context_norm.", "hidden_norm."),
    ("final_norm.", "norm."),
)


def load_dflash2_draft(
    model_path: str | Path,
    *,
    quantize_bits: int | None = None,
) -> DFlash2DraftModel:
    """Load a DFlash2 draft checkpoint from a local directory or HF repo id."""
    path = Path(model_path)
    if not path.is_dir():
        from huggingface_hub import snapshot_download

        offline = os.environ.get("HF_HUB_OFFLINE", "").strip().lower() in ("1", "true", "yes")
        path = Path(
            snapshot_download(
                repo_id=str(model_path),
                local_files_only=offline,
                allow_patterns=["*.json", "*.safetensors"],
            )
        )
    cfg = DFlash2Config.from_dict(
        json.loads((path / "config.json").read_text(encoding="utf-8"))
    )
    draft = DFlash2DraftModel(cfg)
    raw_weights: dict[str, mx.array] = {}
    st_files = sorted(path.glob("*.safetensors"))
    if not st_files:
        raise FileNotFoundError(f"No .safetensors files found in {path}")
    for st_file in st_files:
        raw_weights.update(mx.load(str(st_file)))
    remapped: list[tuple[str, mx.array]] = []
    for k, v in raw_weights.items():
        if k.startswith("embed_tokens.") or k.startswith("lm_head."):
            continue
        nk = k
        for old, new in _SERVING_KEY_REMAP:
            if nk.startswith(old):
                nk = new + nk[len(old) :]
                break
        remapped.append((nk, v))
    draft.load_weights(remapped, strict=True)
    if quantize_bits in (4, 8):
        # Quantize only transformer/projection Linear layers; keep candidate_selector intact.
        nn.quantize(
            draft,
            group_size=64,
            bits=quantize_bits,
            class_predicate=lambda p, m: isinstance(m, nn.Linear)
            and not p.startswith("candidate_selector"),
        )
    mx.eval(draft.parameters())
    return draft


# ---------------------------------------------------------------------------
# Target feature tapping & zero-replay hybrid cache rollback for SenseNova-Loop
# ---------------------------------------------------------------------------


def _run_gdn_with_record(
    gdn: Any,
    inputs: mx.array,
    mask: mx.array | None,
    cache: Any,
) -> tuple[mx.array, dict[str, Any]]:
    """Run Qwen3_5GatedDeltaNet while recording tiny per-step inputs for exact rollback."""
    from mlx_vlm.models.qwen3_5.language import (
        _qwen3_5_advance_lengths_info,
        gated_delta_update,
    )

    B, S, _ = inputs.shape
    mixed_qkv = gdn.in_proj_qkv(inputs)
    z = gdn.in_proj_z(inputs).reshape(B, S, -1, gdn.head_v_dim)
    b, a = gdn._project_gates(inputs)

    prev_conv = cache[0] if cache is not None and cache[0] is not None else None
    prev_ssm = cache[1] if cache is not None and cache[1] is not None else None

    if prev_conv is not None and prev_conv.shape[0] == B:
        conv_state = prev_conv
    else:
        conv_state = mx.zeros((B, gdn.conv_kernel_size - 1, gdn.conv_dim), dtype=inputs.dtype)

    if mask is not None and mask.shape[0] == B:
        mixed_qkv = mx.where(mask[..., None], mixed_qkv, 0)
    else:
        mask = None

    conv_input = mx.concatenate([conv_state, mixed_qkv], axis=1)
    if cache is not None:
        cache.update_window(0, conv_input, gdn.conv_kernel_size - 1, lengths=cache.lengths)

    if (
        S == 1
        and conv_input.shape[1] == gdn.conv_kernel_size
        and gdn.conv1d.weight.dtype in (mx.bfloat16, mx.float16)
    ):
        conv_out = nn.silu(gdn._causal_conv1d_decode(conv_input))
    else:
        conv_out = nn.silu(gdn.conv1d(conv_input))

    q, k, v = [
        t.reshape(B, S, h, d)
        for t, h, d in zip(
            mx.split(conv_out, [gdn.key_dim, 2 * gdn.key_dim], -1),
            [gdn.num_k_heads, gdn.num_k_heads, gdn.num_v_heads],
            [gdn.head_k_dim, gdn.head_k_dim, gdn.head_v_dim],
        )
    ]
    q, k = gdn._normalize_qk(q, k)

    out, _ = gated_delta_update(
        q,
        k,
        v,
        a,
        b,
        gdn.A_log,
        gdn.dt_bias,
        mask=mask,
        use_kernel=True,
        cache=cache,
    )
    if cache is not None and hasattr(cache, "advance"):
        cache.advance(S)
        _qwen3_5_advance_lengths_info(cache, S)

    out = gdn.norm(out, z)
    record = {
        "prev_ssm": prev_ssm,
        "conv_input": conv_input,
        "conv_k": gdn.conv_kernel_size - 1,
        "q": q,
        "k": k,
        "v": v,
        "a": a,
        "b": b,
        "A_log": gdn.A_log,
        "dt_bias": gdn.dt_bias,
    }
    return gdn.out_proj(out.reshape(B, S, -1)), record


def target_forward_with_taps(
    model: Any,
    input_ids: mx.array,
    cache: list[Any],
    feature_sources: list[int | str],
    *,
    record_gdn: bool = False,
) -> tuple[mx.array, list[mx.array], dict[int, dict[str, Any]]]:
    """Run SenseNova-Loop target model, tapping specified logical layer hidden states.

    Returns:
        logits: [B, T, vocab_size]
        tapped: list of [B, T, hidden_size] aligned with `feature_sources`
        gdn_records: map of logical_layer_idx -> GDN rollback record (if record_gdn=True)
    """
    from mlx_vlm.models.base import create_attention_mask
    from mlx_vlm.models.sensenova_loop.language import MHCRouter

    lm = getattr(model, "_lm", getattr(model, "language_model", model))
    text_model = lm.model
    exec_layers = text_model.execution_layers

    h = text_model.embed_tokens(input_ids)
    fa_mask = create_attention_mask(h, cache[text_model.fa_idx])
    ssm_mask = None

    wanted_indices = {s for s in feature_sources if isinstance(s, int)}
    captured: dict[int | str, mx.array] = {}
    gdn_records: dict[int, dict[str, Any]] = {}

    for i, (layer, c) in enumerate(zip(exec_layers, cache)):
        if record_gdn and layer.is_linear:
            settings = layer._mhc_settings
            if settings is None:
                r, rec = _run_gdn_with_record(
                    layer.linear_attn, layer.input_layernorm(h), ssm_mask, c
                )
                h = h + r
                h = h + layer.mlp(layer.post_attention_layernorm(h))
            else:
                n = settings["streams"]
                if layer._physical_index == settings["start"]:
                    residual = mx.broadcast_to(h[..., None, :], (*h.shape[:-1], n, h.shape[-1]))
                else:
                    residual = h.reshape(*h.shape[:-1], n, -1)
                branch, post, mix = layer.mhc_attn(residual)
                branch = layer.input_layernorm(branch)
                branch, rec = _run_gdn_with_record(layer.linear_attn, branch, ssm_mask, c)
                residual = MHCRouter.merge(residual, branch, post, mix)
                branch, post, mix = layer.mhc_ffn(residual)
                branch = layer.mlp(layer.post_attention_layernorm(branch))
                residual = MHCRouter.merge(residual, branch, post, mix)
                if layer._physical_index == settings["end"] - 1:
                    h = residual.mean(axis=-2)
                else:
                    h = residual.reshape(*residual.shape[:-2], -1)
            gdn_records[i] = rec
        else:
            mask = ssm_mask if layer.is_linear else fa_mask
            h = layer(h, mask=mask, cache=c)
        if i in wanted_indices:
            captured[i] = h

    h = text_model.norm(h)
    if "final_postnorm" in feature_sources:
        captured["final_postnorm"] = h

    if hasattr(lm, "lm_head") and lm.lm_head is not None:
        logits = lm.lm_head(h)
    else:
        logits = text_model.embed_tokens.as_linear(h)

    tapped = [captured[src] for src in feature_sources]
    return logits, tapped, gdn_records


def rollback_hybrid_cache(
    cache: list[Any],
    gdn_records: dict[int, dict[str, Any]],
    accepted_len: int,
    total_len: int,
) -> None:
    """Bit-exact zero-replay rollback of KVCache and GatedDeltaNet ArraysCache."""
    if accepted_len >= total_len:
        return
    from mlx_vlm.models.qwen3_5.language import gated_delta_update

    trim_n = total_len - accepted_len
    for idx, c in enumerate(cache):
        if idx in gdn_records:
            rec = gdn_records[idx]
            k_win = rec["conv_k"]
            # Exact conv state after `accepted_len` tokens
            c[0] = rec["conv_input"][:, accepted_len : accepted_len + k_win, :]
            # Exact recurrent SSM state after `accepted_len` tokens (tiny, zero weight reads)
            _, new_ssm = gated_delta_update(
                rec["q"][:, :accepted_len],
                rec["k"][:, :accepted_len],
                rec["v"][:, :accepted_len],
                rec["a"][:, :accepted_len],
                rec["b"][:, :accepted_len],
                rec["A_log"],
                rec["dt_bias"],
                state=rec["prev_ssm"],
                use_kernel=True,
            )
            c[1] = new_ssm
        elif hasattr(c, "trim"):
            c.trim(trim_n)


# ---------------------------------------------------------------------------
# Lossless DFlash2 speculative stream_generate
# ---------------------------------------------------------------------------


def _sample_token(logits_1d: mx.array, sampler: Any | None) -> int:
    if sampler is None:
        return int(mx.argmax(logits_1d, axis=-1).item())
    # mlx-lm samplers expect shape [..., vocab_size] and return token id array
    tok = sampler(logits_1d[None, :])
    return int(tok.item())


def _apply_logits_processors(
    history_tokens: list[int],
    logits_1d: mx.array,
    procs: list[Any],
) -> mx.array:
    if not procs:
        return logits_1d
    tok_arr = mx.array(history_tokens, dtype=mx.int32)
    out = logits_1d[None, :]
    for proc in procs:
        out = proc(tok_arr, out)
    return out[0]


def dflash2_stream_generate(
    model: Any,
    draft_model: DFlash2DraftModel,
    tokenizer: Any,
    prompt: list[int] | mx.array,
    *,
    max_tokens: int = 256,
    sampler: Any | None = None,
    logits_processors: list[Any] | None = None,
    prompt_cache: list[Any] | None = None,
    prefill_step_size: int = 2048,
) -> Iterator[Any]:
    """Speculative decoding generator with the same response shape as mlx_lm.stream_generate.

    Supports stateful logits_processors (including llguidance `_JsonGrammar`):
    - Drafting uses an isolated grammar snapshot so every drafted token is grammar-valid.
    - Verification applies the real processors sequentially on committed tokens only,
      guaranteeing exact parity with standard autoregressive decoding.
    """
    t_start = time.perf_counter()
    prompt_ids = list(prompt) if not isinstance(prompt, list) else prompt
    prompt_len = len(prompt_ids)
    if prompt_len == 0 or max_tokens <= 0:
        return

    procs = list(logits_processors or [])
    grammar_proc = next((p for p in procs if hasattr(p, "snapshot")), None)

    lm = getattr(model, "_lm", getattr(model, "language_model", model))
    embed_tokens = lm.model.embed_tokens
    lm_head = getattr(lm, "lm_head", None)
    cfg = draft_model.config
    block_size = cfg.block_size
    eos_ids = set(getattr(tokenizer, "eos_token_ids", set()) or set())

    cache = prompt_cache if prompt_cache is not None else model.make_cache()
    # Determine starting position offset from the first KVCache layer
    pos_offset = 0
    for c in cache:
        if hasattr(c, "offset"):
            pos_offset = int(c.offset)
            break

    # 1. Prefill prompt chunks while capturing target context features for DFlash2
    draft_ctx_caches = draft_model.make_context_cache()
    pending_ctx_features: list[mx.array] = []
    logits = None
    for start in range(0, prompt_len, prefill_step_size):
        chunk = prompt_ids[start : start + prefill_step_size]
        chunk_arr = mx.array([chunk], dtype=mx.int32)
        logits, tapped, _ = target_forward_with_taps(
            model, chunk_arr, cache, cfg.target_feature_sources, record_gdn=False
        )
        proj = draft_model.project_context(tapped)
        pending_ctx_features.append(proj)
        mx.eval([c.state for c in cache], proj, logits)

    # First generated token from prefill's last position (with logits_processors)
    assert logits is not None
    committed_tokens: list[int] = list(prompt_ids)
    first_logits = _apply_logits_processors(committed_tokens, logits[0, -1, :], procs)
    anchor_id = _sample_token(first_logits, sampler)
    committed_tokens.append(anchor_id)
    t_prefill_end = time.perf_counter()
    prompt_tps = prompt_len / max(t_prefill_end - t_start, 1e-6)

    new_ctx_feat = mx.concatenate(pending_ctx_features, axis=1)
    ctx_start_pos = pos_offset
    ctx_len = int(new_ctx_feat.shape[1])
    cur_pos = pos_offset + prompt_len  # position of anchor_id

    detokenizer = tokenizer.detokenizer
    detokenizer.reset()

    gen_tokens = 0
    total_drafted = 0
    total_accepted = 0
    t_gen_start = time.perf_counter()

    def _emit(tok_id: int, finish_reason: str | None = None) -> Any:
        nonlocal gen_tokens
        gen_tokens += 1
        if finish_reason == "stop":
            detokenizer.finalize()
        else:
            detokenizer.add_token(tok_id)
            if finish_reason is not None:
                detokenizer.finalize()
        piece = detokenizer.last_segment
        elapsed = max(time.perf_counter() - t_gen_start, 1e-6)
        return SimpleNamespace(
            text=piece,
            token=tok_id,
            finish_reason=finish_reason,
            prompt_tokens=prompt_len,
            prompt_tps=prompt_tps,
            generation_tokens=gen_tokens,
            generation_tps=gen_tokens / elapsed,
            peak_memory=mx.get_peak_memory() / 1e9,
            speculative_accepted=total_accepted,
            speculative_drafted=total_drafted,
        )

    if anchor_id in eos_ids:
        yield _emit(anchor_id, finish_reason="stop")
        return
    if max_tokens == 1:
        yield _emit(anchor_id, finish_reason="length")
        return
    yield _emit(anchor_id, finish_reason=None)

    mask_tail = [cfg.mask_token_id] * (block_size - 1)

    # 2. Block-diffusion draft -> target verify -> zero-replay rollback loop
    while gen_tokens < max_tokens:
        # Draft [anchor, MASK, ..., MASK] of length block_size
        draft_ids_arr = mx.array([[anchor_id, *mask_tail]], dtype=mx.int32)
        noise_emb = embed_tokens(draft_ids_arr)
        draft_pos = mx.arange(cur_pos, cur_pos + block_size, dtype=mx.int32)[None, :]
        ctx_pos = (
            mx.arange(ctx_start_pos, ctx_start_pos + ctx_len, dtype=mx.int32)[None, :]
            if new_ctx_feat is not None
            else None
        )
        draft_h = draft_model(
            noise_embedding=noise_emb,
            new_context_feature=new_ctx_feat,
            draft_position_ids=draft_pos,
            new_context_position_ids=ctx_pos,
            ctx_kv_caches=draft_ctx_caches,
        )
        if cfg.output_multiplier != 1.0:
            draft_h = draft_h * cfg.output_multiplier
        if lm_head is not None:
            draft_logits = lm_head(draft_h)
        else:
            draft_logits = embed_tokens.as_linear(draft_h)
        if cfg.final_logit_softcapping:
            cap = cfg.final_logit_softcapping
            draft_logits = mx.tanh(draft_logits / cap) * cap

        draft_gram = grammar_proc.snapshot() if grammar_proc is not None else None
        drafted_ids = draft_model.candidate_selector.select_block(
            draft_h,
            draft_logits,
            anchor_id,
            grammar_snapshot=draft_gram,
            history_tokens=committed_tokens,
        )
        total_drafted += len(drafted_ids)

        # Target verify forward on [anchor, d_1, ..., d_{B-1}] in one parallel pass
        verify_ids = mx.array([[anchor_id, *drafted_ids]], dtype=mx.int32)
        target_logits, tapped, gdn_records = target_forward_with_taps(
            model, verify_ids, cache, cfg.target_feature_sources, record_gdn=True
        )
        mx.eval(target_logits)

        # Verify sequentially, advancing real logits_processors only on committed tokens
        n_accept = 0
        bonus_token: int | None = None
        for idx, d_tok in enumerate(drafted_ids):
            step_logits = _apply_logits_processors(
                committed_tokens, target_logits[0, idx, :], procs
            )
            t_tok = _sample_token(step_logits, sampler)
            if t_tok == d_tok:
                n_accept += 1
                committed_tokens.append(t_tok)
            else:
                bonus_token = t_tok
                committed_tokens.append(bonus_token)
                break
        if bonus_token is None:
            # All B - 1 drafted tokens matched; sample bonus token from last position
            step_logits = _apply_logits_processors(
                committed_tokens, target_logits[0, block_size - 1, :], procs
            )
            bonus_token = _sample_token(step_logits, sampler)
            committed_tokens.append(bonus_token)

        total_accepted += n_accept
        accepted_len = 1 + n_accept  # anchor + n_accept verified tokens

        # Bit-exact rollback of KVCache + GatedDeltaNet ArraysCache to `accepted_len`
        rollback_hybrid_cache(cache, gdn_records, accepted_len, block_size)

        # Slice tapped target features to the exact committed `accepted_len` positions
        accepted_tapped = [t[:, :accepted_len, :] for t in tapped]
        new_ctx_feat = draft_model.project_context(accepted_tapped)
        ctx_start_pos = cur_pos
        ctx_len = accepted_len
        cur_pos += accepted_len

        # Emit accepted draft tokens + bonus token
        emitted_seq = [*drafted_ids[:n_accept], bonus_token]
        stopped = False
        for tok_id in emitted_seq:
            if tok_id in eos_ids:
                yield _emit(tok_id, finish_reason="stop")
                stopped = True
                break
            if gen_tokens + 1 >= max_tokens:
                yield _emit(tok_id, finish_reason="length")
                stopped = True
                break
            yield _emit(tok_id, finish_reason=None)
        if stopped:
            return

        anchor_id = bonus_token
        mx.eval([c.state for c in cache], new_ctx_feat)
