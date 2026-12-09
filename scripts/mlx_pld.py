"""Universal Prompt Lookup Speculative Decoding (PLD / N-gram) for MLX.

Zero-memory, zero-download lossless speculative decoding that drafts candidate
token blocks directly from n-gram matches in the prompt and generated history.
Excels on edit/copy/extract workloads (Dictation Cleanup, Meeting Enhance,
Summarize quotes) with 0 MB extra RAM and exact parity with standard decode.

Supports:
  - KVCache (O(1) trim)
  - RotatingKVCache (O(1) trim when below max_size, exact slot restore when full)
  - Stateful logits_processors including llguidance `_JsonGrammar`
"""

from __future__ import annotations

import time
from types import SimpleNamespace
from typing import Any, Iterator

import mlx.core as mx


class PromptLookupIndex:
    """Fast incremental n-gram lookup index over prompt + generated tokens."""

    def __init__(self, initial_tokens: list[int], *, max_ngram: int = 4, min_ngram: int = 2) -> None:
        self.max_ngram = max_ngram
        self.min_ngram = min_ngram
        self.tokens: list[int] = []
        # Map n-gram tuple -> most recent end index (exclusive) in self.tokens
        self._index: dict[tuple[int, ...], int] = {}
        self.extend(initial_tokens)

    def extend(self, new_tokens: list[int]) -> None:
        start = len(self.tokens)
        self.tokens.extend(new_tokens)
        total = len(self.tokens)
        for end in range(max(start, self.min_ngram), total):
            for n in range(self.min_ngram, min(self.max_ngram, end) + 1):
                key = tuple(self.tokens[end - n : end])
                self._index[key] = end

    def propose(self, history: list[int], max_draft: int = 6) -> list[int]:
        """Return up to `max_draft` candidate continuation tokens from the longest matching n-gram."""
        hlen = len(history)
        if hlen < self.min_ngram or max_draft <= 0:
            return []
        total = len(self.tokens)
        for n in range(min(self.max_ngram, hlen), self.min_ngram - 1, -1):
            key = tuple(history[-n:])
            pos = self._index.get(key)
            if pos is not None and pos < total:
                # Do not match the very end of the currently generated tail itself
                if pos == total:
                    continue
                cand = self.tokens[pos : min(pos + max_draft, total)]
                if cand:
                    return cand
        return []


def can_use_pld_cache(cache: list[Any]) -> bool:
    """Return True if every cache entry supports exact zero-replay rollback (KVCache / RotatingKVCache)."""
    for c in cache:
        cls_name = type(c).__name__
        if cls_name in ("KVCache", "RotatingKVCache"):
            continue
        return False
    return len(cache) > 0


def _snapshot_rotating_caches(cache: list[Any], verify_len: int) -> dict[int, tuple[Any, Any, int, int]]:
    """Unused placeholder kept for API clarity; RotatingKVCache._update_concat is directly sliceable."""
    return {}


def rollback_kv_caches(
    cache: list[Any],
    rotating_snaps: dict[int, tuple[Any, Any, int, int]],
    accepted_len: int,
    total_len: int,
) -> None:
    """Bit-exact zero-replay rollback for KVCache and RotatingKVCache.

    During multi-token verification (total_len > 1), RotatingKVCache._update_concat
    leaves keys/values in temporal order with the `total_len` verified tokens at the
    tail, so slicing `:-reject_n` is exact even when offset >= max_size.
    """
    if accepted_len >= total_len:
        return
    reject_n = total_len - accepted_len
    for c in cache:
        if type(c).__name__ == "RotatingKVCache" and c.keys is not None and not c.is_trimmable():
            c.keys = c.keys[:, :, :-reject_n, :]
            c.values = c.values[:, :, :-reject_n, :]
            c.offset -= reject_n
            c._idx = int(c.keys.shape[2])
        elif hasattr(c, "trim"):
            c.trim(reject_n)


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


def _sample_token(logits_1d: mx.array, sampler: Any | None) -> int:
    if sampler is None:
        return int(mx.argmax(logits_1d, axis=-1).item())
    return int(sampler(logits_1d[None, :]).item())


def _filter_draft_with_grammar(
    drafted: list[int],
    grammar_proc: Any,
    anchor_id: int,
) -> list[int]:
    """Keep the longest prefix of `drafted` that is valid under a cloned grammar matcher."""
    if not drafted:
        return []
    snap = grammar_proc.snapshot()
    # Advance snapshot with the already-committed anchor_id
    if not snap.try_consume_token(anchor_id):
        return []
    valid: list[int] = []
    for tok in drafted:
        if snap.try_consume_token(tok):
            valid.append(tok)
        else:
            break
    return valid


def pld_stream_generate(
    model: Any,
    tokenizer: Any,
    prompt: list[int] | mx.array,
    *,
    max_tokens: int = 256,
    sampler: Any | None = None,
    logits_processors: list[Any] | None = None,
    prompt_cache: list[Any] | None = None,
    prefill_step_size: int = 2048,
    max_draft_tokens: int = 6,
    kv_bits: int | None = None,
    kv_group_size: int = 64,
    quantized_kv_start: int = 0,
    **_unused: Any,
) -> Iterator[Any]:
    """Lossless Prompt Lookup Speculative Decoding generator matching mlx_lm.stream_generate."""
    t_start = time.perf_counter()
    prompt_ids = list(prompt) if not isinstance(prompt, list) else prompt
    prompt_len = len(prompt_ids)
    if prompt_len == 0 or max_tokens <= 0:
        return

    from mlx_lm.models.cache import make_prompt_cache

    cache = prompt_cache if prompt_cache is not None else make_prompt_cache(model)
    if not can_use_pld_cache(cache):
        # Fall back seamlessly to mlx_lm.stream_generate for unsupported cache types
        from mlx_lm import stream_generate

        extra: dict[str, Any] = {}
        if kv_bits is not None:
            extra.update(
                kv_bits=kv_bits,
                kv_group_size=kv_group_size,
                quantized_kv_start=quantized_kv_start,
            )
        yield from stream_generate(
            model,
            tokenizer,
            prompt_ids,
            max_tokens=max_tokens,
            sampler=sampler,
            logits_processors=logits_processors,
            prompt_cache=cache,
            prefill_step_size=prefill_step_size,
            **extra,
        )
        return

    procs = list(logits_processors or [])
    grammar_proc = next(
        (p for p in procs if hasattr(p, "snapshot") and hasattr(p, "try_consume_token")),
        None,
    )
    eos_ids = set(getattr(tokenizer, "eos_token_ids", set()) or set())

    # 1. Prefill prompt chunks
    logits = None
    for start in range(0, prompt_len, prefill_step_size):
        chunk = prompt_ids[start : start + prefill_step_size]
        logits = model(mx.array([chunk], dtype=mx.int32), cache=cache)
        mx.eval([c.state for c in cache], logits)

    assert logits is not None
    committed_tokens: list[int] = list(prompt_ids)
    first_logits = _apply_logits_processors(committed_tokens, logits[0, -1, :], procs)
    anchor_id = _sample_token(first_logits, sampler)
    committed_tokens.append(anchor_id)

    t_prefill_end = time.perf_counter()
    prompt_tps = prompt_len / max(t_prefill_end - t_start, 1e-6)

    lookup = PromptLookupIndex(prompt_ids)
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

    # 2. Speculative prompt-lookup decode loop
    while gen_tokens < max_tokens:
        remaining = max_tokens - gen_tokens
        draft_budget = min(max_draft_tokens, remaining - 1) if remaining > 1 else 0
        drafted = lookup.propose(committed_tokens, max_draft=draft_budget) if draft_budget > 0 else []
        if drafted and grammar_proc is not None:
            drafted = _filter_draft_with_grammar(drafted, grammar_proc, anchor_id)

        if not drafted:
            # Standard 1-token decode step (zero overhead when no prompt n-gram matches)
            step_logits_all = model(mx.array([[anchor_id]], dtype=mx.int32), cache=cache)
            mx.eval(step_logits_all)
            step_logits = _apply_logits_processors(
                committed_tokens, step_logits_all[0, 0, :], procs
            )
            next_tok = _sample_token(step_logits, sampler)
            committed_tokens.append(next_tok)
            lookup.extend([anchor_id])
            if next_tok in eos_ids:
                yield _emit(next_tok, finish_reason="stop")
                return
            if gen_tokens + 1 >= max_tokens:
                yield _emit(next_tok, finish_reason="length")
                return
            yield _emit(next_tok, finish_reason=None)
            anchor_id = next_tok
            continue

        # Speculative parallel verification of [anchor_id, d_1, ..., d_k]
        total_drafted += len(drafted)
        verify_seq = [anchor_id, *drafted]
        verify_len = len(verify_seq)
        rot_snaps = _snapshot_rotating_caches(cache, verify_len)

        verify_logits = model(mx.array([verify_seq], dtype=mx.int32), cache=cache)
        mx.eval(verify_logits)

        n_accept = 0
        bonus_token: int | None = None
        for idx, d_tok in enumerate(drafted):
            step_logits = _apply_logits_processors(
                committed_tokens, verify_logits[0, idx, :], procs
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
            step_logits = _apply_logits_processors(
                committed_tokens, verify_logits[0, verify_len - 1, :], procs
            )
            bonus_token = _sample_token(step_logits, sampler)
            committed_tokens.append(bonus_token)

        total_accepted += n_accept
        accepted_len = 1 + n_accept
        rollback_kv_caches(cache, rot_snaps, accepted_len, verify_len)
        lookup.extend(verify_seq[:accepted_len])

        emitted_seq = [*drafted[:n_accept], bonus_token]
        for tok_id in emitted_seq:
            if tok_id in eos_ids:
                yield _emit(tok_id, finish_reason="stop")
                return
            if gen_tokens + 1 >= max_tokens:
                yield _emit(tok_id, finish_reason="length")
                return
            yield _emit(tok_id, finish_reason=None)
        anchor_id = bonus_token
