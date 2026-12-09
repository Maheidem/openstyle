"""Gemma 4 Assistant (MTP) speculative decoding adapter for Openstyle MLX worker.

Uses mlx-vlm's built-in `Gemma4AssistantDraftModel` (e.g. `google/gemma-4-E4B-it-assistant`,
159 MB Apache-2.0) for free-form / Ask / Cleanup calls, and delegates JSON-grammar calls
(Enhance / Summarize) to `mlx_pld.pld_stream_generate` where prompt-lookup n-grams +
llguidance grammar masking deliver lossless speedups.
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Iterator

import mlx.core as mx


def resolve_draft_dir(model_path: str | Path) -> Path:
    path = Path(model_path)
    if path.is_dir():
        return path
    from huggingface_hub import snapshot_download

    offline = os.environ.get("HF_HUB_OFFLINE", "").strip().lower() in ("1", "true", "yes")
    return Path(
        snapshot_download(
            repo_id=str(model_path),
            local_files_only=offline,
            allow_patterns=["*.json", "*.safetensors"],
        )
    )


def draft_model_type(model_path: str | Path) -> str | None:
    try:
        cfg_path = resolve_draft_dir(model_path) / "config.json"
        if cfg_path.is_file():
            return json.loads(cfg_path.read_text(encoding="utf-8")).get("model_type")
    except Exception:
        return None
    return None


def load_gemma4_assistant_draft(model_path: str | Path) -> Any:
    from mlx_vlm.speculative.drafters import load_drafter

    local_dir = resolve_draft_dir(model_path)
    draft_model, _kind = load_drafter(str(local_dir), kind="mtp")
    mx.eval(draft_model.parameters())
    return draft_model


def gemma4_assistant_stream_generate(
    model: Any,
    draft_model: Any,
    tokenizer: Any,
    prompt: list[int] | mx.array,
    *,
    max_tokens: int = 256,
    sampler: Any | None = None,
    logits_processors: list[Any] | None = None,
    prompt_cache: list[Any] | None = None,
    prefill_step_size: int = 2048,
    draft_block_size: int = 6,
    **_unused: Any,
) -> Iterator[Any]:
    """Run Gemma 4 Assistant MTP speculative decoding matching mlx_lm.stream_generate."""
    # When stateful logits_processors (llguidance JSON grammar, penalties) are active,
    # delegate to grammar-constrained Prompt Lookup Decoding for exact parity.
    if logits_processors:
        import mlx_pld

        yield from mlx_pld.pld_stream_generate(
            model,
            tokenizer,
            prompt,
            max_tokens=max_tokens,
            sampler=sampler,
            logits_processors=logits_processors,
            prompt_cache=prompt_cache,
            prefill_step_size=prefill_step_size,
        )
        return

    from mlx_vlm.speculative.utils import (
        run_speculative_rounds,
        speculative_prefill_kwargs,
    )

    t_start = time.perf_counter()
    prompt_ids = list(prompt) if not isinstance(prompt, list) else prompt
    prompt_len = len(prompt_ids)
    if prompt_len == 0 or max_tokens <= 0:
        return

    root_model = getattr(model, "_root", model)
    lm = getattr(model, "_lm", getattr(root_model, "language_model", root_model))
    eos_ids = set(getattr(tokenizer, "eos_token_ids", set()) or set())

    cache = prompt_cache if prompt_cache is not None else model.make_cache()
    draft_model.reset(root_model)
    prefill_kw = speculative_prefill_kwargs("mtp", draft_model)

    # 1. Prefill prompt chunks capturing hidden_states + shared_kv_states on the last chunk
    outputs = None
    for start in range(0, prompt_len, prefill_step_size):
        chunk = prompt_ids[start : start + prefill_step_size]
        is_last = start + prefill_step_size >= prompt_len
        chunk_arr = mx.array([chunk], dtype=mx.int32)
        if is_last:
            outputs = lm(chunk_arr, cache=cache, **prefill_kw)
        else:
            outputs = lm(chunk_arr, cache=cache)
        mx.eval([c.state for c in cache], outputs.logits)

    assert outputs is not None
    logits = outputs.logits[:, -1, :]
    logprobs = logits - mx.logsumexp(logits, axis=-1, keepdims=True)
    if sampler is None:
        first_token = mx.argmax(logprobs, axis=-1)
        is_greedy = True
    else:
        first_token = sampler(logprobs)
        # Detect greedy sampler (temp == 0.0)
        is_greedy = bool(getattr(sampler, "temp", None) == 0.0)
    mx.eval(first_token)

    t_prefill_end = time.perf_counter()
    prompt_tps = prompt_len / max(t_prefill_end - t_start, 1e-6)

    detokenizer = tokenizer.detokenizer
    detokenizer.reset()
    gen_tokens = 0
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
        )

    eff_sampler = sampler if sampler is not None else (lambda lp: mx.argmax(lp, axis=-1))
    input_ids_arr = mx.array([prompt_ids], dtype=mx.int32)
    for tok, _lp in run_speculative_rounds(
        lm,
        draft_model,
        cache,
        input_ids_arr,
        first_token,
        logprobs,
        outputs,
        draft_kind="mtp",
        max_tokens=max_tokens,
        sampler=eff_sampler,
        draft_block_size=draft_block_size,
        sampler_is_greedy=is_greedy,
    ):
        tok_id = int(tok.item()) if hasattr(tok, "item") else int(tok)
        if tok_id in eos_ids:
            yield _emit(tok_id, finish_reason="stop")
            return
        if gen_tokens + 1 >= max_tokens:
            yield _emit(tok_id, finish_reason="length")
            return
        yield _emit(tok_id, finish_reason=None)
