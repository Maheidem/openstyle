"""Unit tests for universal Prompt Lookup Speculative Decoding (mlx_pld)."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

import mlx.core as mx
from mlx_lm.models.cache import KVCache, RotatingKVCache

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import mlx_pld  # noqa: E402


class TestPromptLookupDecoding(unittest.TestCase):
    def test_ngram_index_prefers_longest_most_recent_match(self) -> None:
        prompt = [10, 20, 30, 40, 50, 99, 10, 20, 30, 60, 70, 80]
        idx = mlx_pld.PromptLookupIndex(prompt)
        # Tail [10, 20, 30] matches the second occurrence (followed by [60, 70, 80])
        drafted = idx.propose([1, 2, 10, 20, 30], max_draft=4)
        self.assertEqual(drafted, [60, 70, 80])

    def test_ngram_index_returns_empty_on_no_match(self) -> None:
        idx = mlx_pld.PromptLookupIndex([1, 2, 3, 4, 5])
        self.assertEqual(idx.propose([99, 98, 97], max_draft=4), [])

    def test_rotating_kv_cache_rollback_when_full_is_bit_exact(self) -> None:
        mx.random.seed(7)
        max_size = 8
        c_ref = RotatingKVCache(max_size=max_size, keep=0)
        c_spec = RotatingKVCache(max_size=max_size, keep=0)

        # Fill past max_size (10 tokens > 8)
        k_init = mx.random.normal((1, 2, 10, 4))
        v_init = mx.random.normal((1, 2, 10, 4))
        c_ref.update_and_fetch(k_init, v_init)
        c_spec.update_and_fetch(k_init, v_init)
        mx.eval(c_ref.keys, c_ref.values, c_spec.keys, c_spec.values)

        # Verify block of 5 tokens, accept only 2
        k_blk = mx.random.normal((1, 2, 5, 4))
        v_blk = mx.random.normal((1, 2, 5, 4))
        accepted_len = 2

        # Reference: update with only 2 accepted tokens
        c_ref.update_and_fetch(k_blk[:, :, :accepted_len, :], v_blk[:, :, :accepted_len, :])
        mx.eval(c_ref.keys, c_ref.values)

        # Speculative: update with all 5 -> rollback to 2
        snaps = mlx_pld._snapshot_rotating_caches([c_spec], verify_len=5)
        c_spec.update_and_fetch(k_blk, v_blk)
        mlx_pld.rollback_kv_caches([c_spec], snaps, accepted_len=accepted_len, total_len=5)
        mx.eval(c_spec.keys, c_spec.values)

        self.assertEqual(c_spec.offset, c_ref.offset)
        self.assertEqual(c_spec._idx, c_ref._idx)
        self.assertLess(float(mx.max(mx.abs(c_spec.keys - c_ref.keys)).item()), 1e-6)
        self.assertLess(float(mx.max(mx.abs(c_spec.values - c_ref.values)).item()), 1e-6)

    def test_kv_cache_trim_rollback(self) -> None:
        c = KVCache()
        c.update_and_fetch(mx.ones((1, 2, 6, 4)), mx.ones((1, 2, 6, 4)))
        self.assertEqual(c.offset, 6)
        mlx_pld.rollback_kv_caches([c], {}, accepted_len=2, total_len=5)
        self.assertEqual(c.offset, 3)

    def test_grammar_filter_truncates_at_first_invalid_token(self) -> None:
        class _MockGram:
            def __init__(self, allowed: list[int]) -> None:
                self._allowed = list(allowed)
                self._pos = 0

            def snapshot(self) -> "_MockGram":
                g = _MockGram(self._allowed)
                g._pos = self._pos
                return g

            def try_consume_token(self, tok: int) -> bool:
                if self._pos < len(self._allowed) and tok == self._allowed[self._pos]:
                    self._pos += 1
                    return True
                return False

        gram = _MockGram([100, 11, 22, 99])
        # Anchor=100, drafted=[11, 22, 33, 44] -> only [11, 22] valid
        valid = mlx_pld._filter_draft_with_grammar([11, 22, 33, 44], gram, anchor_id=100)
        self.assertEqual(valid, [11, 22])
        # Parent grammar untouched
        self.assertEqual(gram._pos, 0)


if __name__ == "__main__":
    unittest.main()
