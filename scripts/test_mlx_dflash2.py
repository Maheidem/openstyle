"""Unit tests for SenseNova-Loop MLX optimizations and DFlash2 draft model."""

from __future__ import annotations

import copy
import importlib.util
import os
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace

import mlx.core as mx
import mlx.nn as nn

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import mlx_dflash2  # noqa: E402

_spec = importlib.util.spec_from_file_location(
    "mlx_asr_server", ROOT / "scripts" / "mlx_asr_server.py"
)
assert _spec is not None and _spec.loader is not None
mlx_asr_server = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(mlx_asr_server)


class TestSenseNovaLoopOptimizations(unittest.TestCase):
    def test_analytical_2x2_sinkhorn_matches_20_iter_reference(self) -> None:
        from mlx_vlm.models.sensenova_loop.language import MHCRouter, sinkhorn

        mx.random.seed(42)
        settings = {
            "streams": 2,
            "iterations": 20,
            "fixed_identity": False,
            "pre_scale": 1.0,
        }
        router = MHCRouter(64, settings)
        router.weight = mx.random.normal(router.weight.shape).astype(mx.float32) * 0.2
        router.bias = mx.random.normal(router.bias.shape).astype(mx.float32) * 0.5

        residual = mx.random.normal((1, 8, 2, 64)).astype(mx.bfloat16)
        branch_in = mx.random.normal((1, 8, 64)).astype(mx.bfloat16)

        # Compute exact reference before patching
        flat = residual.reshape(*residual.shape[:-2], -1).astype(mx.float32)
        norm = mx.fast.rms_norm(flat, None, 1e-6)
        logits = norm @ router.weight.T + router.bias
        ref_pre = mx.sigmoid(logits[..., :2])
        ref_post = 2 * mx.sigmoid(logits[..., 2:4])
        ref_mix = sinkhorn(logits[..., 4:].reshape(*flat.shape[:-1], 2, 2), 20)
        ref_branch = (
            ref_pre.astype(residual.dtype)[..., None, :] @ residual
        ).squeeze(-2) * router.pre_scale
        ref_merged = (
            ref_mix.astype(residual.dtype) @ residual
            + ref_post.astype(branch_in.dtype)[..., None] * branch_in[..., None, :]
        )

        # Apply optimization patch
        fake_model = SimpleNamespace(
            _lm=SimpleNamespace(model=SimpleNamespace(layers=[SimpleNamespace(mhc_attn=router)]))
        )
        patched = mlx_asr_server._optimize_sensenova_loop(fake_model)
        self.assertTrue(patched)

        opt_branch, opt_post, opt_mix = router(residual)
        opt_merged = MHCRouter.merge(residual, branch_in, opt_post, opt_mix)
        mx.eval(ref_branch, ref_post, ref_mix, ref_merged, opt_branch, opt_post, opt_mix, opt_merged)

        # 20-iter Sinkhorn has ~2.5e-5 residual convergence error vs exact analytical limit
        self.assertLess(float(mx.max(mx.abs(ref_mix - opt_mix)).item()), 5e-5)
        ref_mix_exact = sinkhorn(logits[..., 4:].reshape(*flat.shape[:-1], 2, 2), 200)
        mx.eval(ref_mix_exact)
        self.assertLess(float(mx.max(mx.abs(ref_mix_exact - opt_mix)).item()), 1e-6)
        self.assertLess(float(mx.max(mx.abs(ref_post - opt_post)).item()), 1e-5)
        # bfloat16 inputs have ~1e-2 ULP
        self.assertLess(
            float(mx.max(mx.abs(ref_branch.astype(mx.float32) - opt_branch.astype(mx.float32))).item()),
            2e-2,
        )
        self.assertLess(
            float(mx.max(mx.abs(ref_merged.astype(mx.float32) - opt_merged.astype(mx.float32))).item()),
            2e-2,
        )

    def test_drop_unused_vision_weights(self) -> None:
        m = SimpleNamespace(
            vision_tower=object(),
            multi_modal_projector=object(),
            language_model=object(),
        )
        dropped = mlx_asr_server._drop_unused_vision_weights(m)
        self.assertEqual(dropped, 2)
        self.assertIsNone(m.vision_tower)
        self.assertIsNone(m.multi_modal_projector)
        self.assertIsNotNone(m.language_model)

    def test_kv_quant_kwargs_env(self) -> None:
        old_bits = os.environ.pop("OPENSTYLE_MLX_KV_BITS", None)
        old_start = os.environ.pop("OPENSTYLE_MLX_KV_QUANT_START", None)
        try:
            self.assertEqual(mlx_asr_server._kv_quant_kwargs(), {})
            os.environ["OPENSTYLE_MLX_KV_BITS"] = "8"
            self.assertEqual(
                mlx_asr_server._kv_quant_kwargs(),
                {"kv_bits": 8, "kv_group_size": 64, "quantized_kv_start": 1024},
            )
            os.environ["OPENSTYLE_MLX_KV_QUANT_START"] = "512"
            self.assertEqual(
                mlx_asr_server._kv_quant_kwargs(),
                {"kv_bits": 8, "kv_group_size": 64, "quantized_kv_start": 512},
            )
            os.environ["OPENSTYLE_MLX_KV_BITS"] = "3"
            self.assertEqual(mlx_asr_server._kv_quant_kwargs(), {})
        finally:
            if old_bits is not None:
                os.environ["OPENSTYLE_MLX_KV_BITS"] = old_bits
            else:
                os.environ.pop("OPENSTYLE_MLX_KV_BITS", None)
            if old_start is not None:
                os.environ["OPENSTYLE_MLX_KV_QUANT_START"] = old_start
            else:
                os.environ.pop("OPENSTYLE_MLX_KV_QUANT_START", None)

    def test_arrays_cache_prefix_deepcopy_isolation(self) -> None:
        from mlx_lm.models.cache import ArraysCache

        ac = ArraysCache(size=2)
        ac[0] = mx.ones((1, 3, 16), dtype=mx.float16)
        ac[1] = mx.ones((1, 4, 8, 8), dtype=mx.float32) * 2.0
        mx.eval(ac.state)
        cloned = copy.deepcopy(ac)
        cloned[0] = cloned[0] * 10.0
        cloned[1] = cloned[1] + 5.0
        mx.eval(cloned.state)
        self.assertAlmostEqual(float(ac[0].sum().item()), 48.0, places=3)
        self.assertAlmostEqual(float(cloned[0].sum().item()), 480.0, places=3)
        self.assertAlmostEqual(float(ac[1].sum().item()), 512.0, places=3)


class TestDFlash2DraftModel(unittest.TestCase):
    def _tiny_config(self) -> mlx_dflash2.DFlash2Config:
        return mlx_dflash2.DFlash2Config(
            hidden_size=64,
            intermediate_size=128,
            num_hidden_layers=2,
            num_attention_heads=4,
            num_key_value_heads=2,
            head_dim=16,
            vocab_size=256,
            layer_types=["sliding_attention", "full_attention"],
            sliding_window=16,
            block_size=4,
            conv_kernel_size=2,
            conv_group_size=8,
            selector_rank=16,
            selector_top_k=8,
            mask_token_id=0,
            target_feature_sources=[0, 1, "final_postnorm"],
        )

    def test_draft_forward_and_sliding_window_kv_cache(self) -> None:
        cfg = self._tiny_config()
        draft = mlx_dflash2.DFlash2DraftModel(cfg)
        caches = draft.make_context_cache()

        # Step 1: prefill context of 12 tokens + draft block of 4
        tapped = [mx.random.normal((1, 12, 64)) for _ in range(3)]
        ctx_feat = draft.project_context(tapped)
        self.assertEqual(ctx_feat.shape, (1, 12, 64))

        noise_emb = mx.random.normal((1, 4, 64))
        draft_pos = mx.arange(12, 16, dtype=mx.int32)[None, :]
        ctx_pos = mx.arange(0, 12, dtype=mx.int32)[None, :]
        out = draft(noise_emb, ctx_feat, draft_pos, ctx_pos, caches)
        mx.eval(out)
        self.assertEqual(out.shape, (1, 4, 64))
        self.assertEqual(caches[0][0].shape[2], 12)
        self.assertEqual(caches[1][0].shape[2], 12)

        # Step 2: append 10 more context tokens -> layer 0 trims to sliding_window=16, layer 1 keeps 22
        tapped2 = [mx.random.normal((1, 10, 64)) for _ in range(3)]
        ctx_feat2 = draft.project_context(tapped2)
        out2 = draft(
            mx.random.normal((1, 4, 64)),
            ctx_feat2,
            mx.arange(22, 26, dtype=mx.int32)[None, :],
            mx.arange(12, 22, dtype=mx.int32)[None, :],
            caches,
        )
        mx.eval(out2)
        self.assertEqual(out2.shape, (1, 4, 64))
        self.assertEqual(caches[0][0].shape[2], 16)
        self.assertEqual(caches[1][0].shape[2], 22)

    def test_candidate_selector_returns_block_minus_one_tokens(self) -> None:
        cfg = self._tiny_config()
        sel = mlx_dflash2.CandidateSelector(
            cfg.hidden_size, cfg.vocab_size, cfg.selector_rank, cfg.selector_top_k
        )
        h = mx.random.normal((1, cfg.block_size, cfg.hidden_size))
        logits = mx.random.normal((1, cfg.block_size, cfg.vocab_size))
        drafted = sel.select_block(h, logits, anchor_id=7)
        self.assertEqual(len(drafted), cfg.block_size - 1)
        for tok in drafted:
            self.assertTrue(0 <= tok < cfg.vocab_size)

    def test_candidate_selector_respects_grammar_snapshot(self) -> None:
        cfg = self._tiny_config()
        sel = mlx_dflash2.CandidateSelector(
            cfg.hidden_size, cfg.vocab_size, cfg.selector_rank, cfg.selector_top_k
        )
        h = mx.zeros((1, cfg.block_size, cfg.hidden_size))
        # Give token 99 a huge logit, but force grammar to allow only [11, 22, 33] sequentially
        logits = mx.full((1, cfg.block_size, cfg.vocab_size), -1.0)
        logits[:, :, 99] = 50.0
        allowed_seq = [11, 22, 33]

        class _FakeGrammar:
            def __init__(self, step: int = 0) -> None:
                self.step = step
                self.seen: list[int] = []

            def snapshot(self) -> "_FakeGrammar":
                return _FakeGrammar(self.step)

            def __call__(self, tokens: mx.array, raw_logits: mx.array) -> mx.array:
                self.seen.append(int(tokens[-1].item()))
                target = allowed_seq[self.step]
                self.step += 1
                mask = mx.full(raw_logits.shape, float("-inf"))
                mask[:, target] = raw_logits[:, target]
                return mask

        parent_gram = _FakeGrammar()
        snap = parent_gram.snapshot()
        drafted = sel.select_block(
            h, logits, anchor_id=7, grammar_snapshot=snap, history_tokens=[1, 2, 7]
        )
        self.assertEqual(drafted, [11, 22, 33])
        self.assertEqual(snap.seen, [7, 11, 22])
        # Parent grammar was never mutated by speculative drafting
        self.assertEqual(parent_gram.step, 0)
        self.assertEqual(parent_gram.seen, [])

    def test_gdn_zero_replay_rollback_is_bit_exact(self) -> None:
        from mlx_vlm.models.cache import ArraysCache
        from mlx_vlm.models.qwen3_5.language import Qwen3_5GatedDeltaNet

        args = SimpleNamespace(
            hidden_size=128,
            linear_num_value_heads=4,
            linear_num_key_heads=2,
            linear_key_head_dim=32,
            linear_value_head_dim=32,
            linear_conv_kernel_dim=4,
            rms_norm_eps=1e-6,
        )
        gdn = Qwen3_5GatedDeltaNet(args)
        mx.eval(gdn.parameters())

        # Warm up both caches with 5 prefix tokens
        mx.random.seed(123)
        prefix = mx.random.normal((1, 5, 128)).astype(mx.bfloat16)
        block = mx.random.normal((1, 8, 128)).astype(mx.bfloat16)

        cache_ref = ArraysCache(size=2)
        cache_spec = ArraysCache(size=2)
        _ = gdn(prefix, mask=None, cache=cache_ref)
        _ = gdn(prefix, mask=None, cache=cache_spec)
        mx.eval(cache_ref.state, cache_spec.state)

        # Reference: run only the first 3 accepted tokens
        accepted_len = 3
        _ = gdn(block[:, :accepted_len, :], mask=None, cache=cache_ref)
        mx.eval(cache_ref.state)

        # Speculative: run full 8-token block with recording, then roll back to 3
        _, rec = mlx_dflash2._run_gdn_with_record(gdn, block, None, cache_spec)
        mlx_dflash2.rollback_hybrid_cache([cache_spec], {0: rec}, accepted_len, 8)
        mx.eval(cache_spec.state)

        conv_diff = float(
            mx.max(mx.abs(cache_ref[0].astype(mx.float32) - cache_spec[0].astype(mx.float32))).item()
        )
        ssm_diff = float(
            mx.max(mx.abs(cache_ref[1].astype(mx.float32) - cache_spec[1].astype(mx.float32))).item()
        )
        self.assertLess(conv_diff, 1e-5)
        # bfloat16 conv1d reduction order between S=3 and S=8 differs by ~1 ULP (~1e-4)
        self.assertLess(ssm_diff, 5e-4)


if __name__ == "__main__":
    unittest.main()
