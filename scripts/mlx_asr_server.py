#!/usr/bin/env python3
"""MLX ASR worker for Openstyle (Apple Silicon).

The Node server keeps this process alive and sends newline-delimited JSON over
stdin. Responses are newline-delimited JSON on stdout; logs go to stderr.

Pass any Hugging Face model id that mlx-audio supports via --model, for example:
  mlx-community/Qwen3-ASR-0.6B-5bit
  mlx-community/parakeet-...  (when published for mlx-audio STT)

LLM mode: ``--llm --model <hfId> --port <port> [--context-tokens <n>]`` loads
an mlx-lm model and serves an OpenAI-style HTTP API on 127.0.0.1
(specs/local-mlx-llm.md section 2).

Embed mode: ``--embed --model <hfId> [--revision <sha>] --port <port>`` loads an
embedding model with mlx-vlm and serves ``POST /v1/embeddings`` on 127.0.0.1
(specs/local-semantic-search.md section 5.2).

Rerank mode: ``--rerank --model <hfId> [--revision <sha>] --port <port>`` loads a
Qwen3-Reranker model with mlx-lm and serves ``POST /v1/rerank`` on 127.0.0.1
(specs/meeting-chat-agent.md section 7.4.3).

Re-publish the frozen worker release when this script or mlx-audio dependencies change.
"""

from __future__ import annotations

import argparse
import json
import math
import multiprocessing
import os
import sys
import threading
import time
import wave
from inspect import Parameter, signature
from pathlib import Path
from typing import Any

import numpy as np

_state: dict[str, Any] = {"model": None, "model_id": None}

# mlx-audio STT models use different keyword names for Openstyle word-boost / context.
# Pick the first alias present on ``generate`` — never send all.
_CONTEXT_PARAM_ALIASES: tuple[str, ...] = (
    "system_prompt",  # Qwen3-ASR
    "initial_prompt",  # Whisper
    "prompt",  # Qwen2-Audio, Granite Speech
    "context",  # VibeVoice ASR
)
_LANGUAGE_PARAM_ALIASES: tuple[str, ...] = ("language",)

# Loop guard. Greedy decoding loops on near-silent chunks: a 26 s mic chunk
# at the noise floor gave one word 4,094 times, until the default max_tokens
# 8192 stopped it (meeting 5578edb0, 2026-10-19). A global
# repetition_penalty stopped the loops but damaged normal speech (council
# r226), so the guard below acts only when a loop forms.
#
# 1. Token cap per chunk: ceil(seconds * 10) + 32. Fast speech is about
#    5.6 Qwen tokens/s (Switchboard 5.2 words/s x 1.08 tokens/word), so the
#    cap is near 2x fast speech. Whisper uses 224 tokens per 30 s.
# 2. Online loop stop, after at least 48 tokens. A loop forms when one of
#    these is true:
#    a. The last 24 tokens contain 3 or fewer unique ids
#       (mlx-audio-swift e5ba0d3). This also finds loops that change a
#       little, for example "a b a a b".
#    b. The last max(48, 4 * p) tokens repeat with a period p of 1-40
#       tokens. This finds phrase loops: a 5-word phrase had 6 or more
#       unique ids in 24 tokens, so rule a did not find it.
# 3. On a loop, decode the same audio once more without the context prompt.
# 4. Every final text goes through Qwen's detect_and_fix_repetitions.
_TOKENS_PER_SECOND_CAP = 10
_TOKEN_CAP_MARGIN = 32
_LOOP_WINDOW = 24
_LOOP_MAX_UNIQUE = 3
_LOOP_MIN_TOKENS = 48
_LOOP_MAX_PERIOD = 40
_LOOP_MIN_PERIODS = 4
# Qwen3-ASR generate() splits audio longer than this (chunk_duration
# default) and pads audio shorter than 1 s. The stream path copies only
# the padding, so it takes audio up to this length.
_STREAM_MAX_SECONDS = 1200.0


def _log(msg: str) -> None:
    print(f"[mlx-asr] {msg}", file=sys.stderr, flush=True)


def _send(payload: dict[str, Any]) -> None:
    print(json.dumps(payload, ensure_ascii=True), flush=True)


class _DownloadProgress:
    """Holds aggregate download state and emits JSON progress to stdout."""

    def __init__(self) -> None:
        self.bytes_downloaded: int = 0
        self.bytes_total: int = 0

    def emit(self) -> None:
        if self.bytes_total > 0:
            _send({
                "type": "progress",
                "bytesDownloaded": self.bytes_downloaded,
                "bytesTotal": self.bytes_total,
            })


_dl_progress: _DownloadProgress | None = None


class _ProgressTqdm:
    """Minimal tqdm replacement that emits JSON progress lines to stdout.

    ``huggingface_hub.snapshot_download`` uses this class in two roles:

    1. **Aggregate bytes bar** — created once via ``_create_progress_bar``.
       The internal ``_AggregatedTqdm`` helper mutates ``.total`` and calls
       ``.update(n)`` / ``.refresh()`` as each file chunk arrives.
    2. **File-listing bar** — created by ``thread_map`` to show how many
       files have been fetched.  We ignore this bar (``_is_bytes=False``).

    Only the aggregate bytes bar emits progress JSON to the Node caller.
    Thread safety: ``+= total`` and ``update(n)`` are called from up to 8
    download threads.  Minor races on ``self.n``/``self.total`` are
    acceptable for a progress bar.
    """

    _lock = threading.RLock()

    @classmethod
    def get_lock(cls) -> threading.RLock:
        return cls._lock

    @classmethod
    def set_lock(cls, lock: Any) -> None:
        cls._lock = lock

    def __init__(self, iterable: Any = None, *, total: int | None = None, **_kwargs: Any) -> None:
        self._iterable = iterable
        self.total: int = total or 0
        self.n: int = _kwargs.get("initial", 0)
        self._is_bytes = _kwargs.get("unit") == "B"

    def __iter__(self) -> Any:
        if self._iterable is None:
            return
        for item in self._iterable:
            self.update(1)
            yield item

    def __len__(self) -> int:
        return self.total

    def update(self, n: int | float | None = 1) -> None:
        if n:
            self.n += int(n)
        self._emit()

    def _emit(self) -> None:
        if self._is_bytes and _dl_progress is not None and self.total > 0:
            with self._lock:
                _dl_progress.bytes_downloaded = self.n
                _dl_progress.bytes_total = self.total
                _dl_progress.emit()

    def refresh(self) -> None:
        self._emit()

    def set_description(self, *_args: Any, **_kwargs: Any) -> None:
        pass

    def close(self) -> None:
        pass

    def __enter__(self) -> "_ProgressTqdm":
        return self

    def __exit__(self, *_args: Any) -> None:
        self.close()


def _download_model(model_id: str) -> None:
    global _dl_progress
    from huggingface_hub import snapshot_download

    _dl_progress = _DownloadProgress()
    _log(f"downloading {model_id} ...")
    path = snapshot_download(model_id, tqdm_class=_ProgressTqdm)
    _dl_progress = None
    _send({"type": "downloaded", "model": model_id, "path": path})


def _model_status(model_id: str) -> None:
    from huggingface_hub import snapshot_download

    try:
        path = snapshot_download(model_id, local_files_only=True)
        _send({"downloaded": True, "model": model_id, "path": path})
    except Exception:
        _send({"downloaded": False, "model": model_id})


def _load_model(model_id: str) -> None:
    if _state["model_id"] == model_id and _state["model"] is not None:
        return

    from mlx_audio.stt import load

    _log(f"loading {model_id} ...")
    _state["model"] = load(model_id)
    _state["model_id"] = model_id
    _log("model ready")


def _function_params(fn: Any) -> dict[str, Parameter]:
    try:
        return signature(fn).parameters
    except (TypeError, ValueError):
        return {}


def _pick_supported_param(
    fn: Any,
    aliases: tuple[str, ...],
    value: str | None,
) -> dict[str, Any]:
    if not value:
        return {}
    params = _function_params(fn)
    if not params:
        return {aliases[0]: value}
    for name in aliases:
        if name in params:
            return {name: value}
    _log(f"dropping {aliases[0]!r}: not supported by {_state['model_id']}")
    return {}


def _strip_prompt_kwargs(kwargs: dict[str, Any]) -> dict[str, Any]:
    drop = set(_CONTEXT_PARAM_ALIASES)
    return {key: value for key, value in kwargs.items() if key not in drop}


def _text_from_result(result: Any) -> str:
    if result is None:
        return ""
    if isinstance(result, str):
        return result
    if isinstance(result, list):
        for item in result:
            text = _text_from_result(item)
            if text:
                return text
        return ""
    if isinstance(result, dict):
        for key in ("text", "transcription", "result"):
            if key in result:
                return _text_from_result(result[key])
        return ""
    text = getattr(result, "text", None)
    if text is not None:
        return _text_from_result(text)
    return str(result)


def _language_value(value: Any) -> str | None:
    """A detected language as one non-empty string, else None.

    Qwen3-ASR gives a name ("English"). A list gives its first item.
    Synthetic auto-detect placeholders ("auto", "unklang") are ignored.
    """
    if isinstance(value, (list, tuple)):
        value = value[0] if value else None
    if isinstance(value, str):
        cleaned = value.strip()
        if cleaned and cleaned.lower() not in {"auto", "unklang"}:
            return cleaned
    return None


def _language_from_result(result: Any) -> str | None:
    """The `language` of a generate() result (STTOutput or dict), if any."""
    if isinstance(result, dict):
        return _language_value(result.get("language"))
    return _language_value(getattr(result, "language", None))


def _words_from_result(result: Any) -> list[dict[str, Any]] | None:
    """Extract normalized `{text, start, end}` word spans from a generate() result."""
    segments = (
        result.get("segments")
        if isinstance(result, dict)
        else getattr(result, "segments", None)
    )
    items: list[Any] = []
    if isinstance(segments, (list, tuple)):
        for seg in segments:
            seg_words = (
                seg.get("words")
                if isinstance(seg, dict)
                else getattr(seg, "words", None)
            )
            if isinstance(seg_words, (list, tuple)):
                items.extend(seg_words)
    if not items:
        direct_words = (
            result.get("words")
            if isinstance(result, dict)
            else getattr(result, "words", None)
        )
        if isinstance(direct_words, (list, tuple)):
            items.extend(direct_words)

    words: list[dict[str, Any]] = []
    for item in items:
        wtext = _item_field(item, ("text", "word"))
        start = _item_field(item, ("start", "start_time"))
        end = _item_field(item, ("end", "end_time"))
        if wtext is None or start is None or end is None:
            continue
        text_str = str(wtext).strip()
        if not text_str:
            continue
        try:
            start_f = float(start)
            end_f = float(end)
        except (TypeError, ValueError):
            continue
        if not (math.isfinite(start_f) and math.isfinite(end_f)):
            continue
        words.append({"text": text_str, "start": start_f, "end": end_f})
    return words or None


def _transcribe_kwargs(
    fn: Any,
    *,
    language: str | None,
    context: str | None,
    word_timestamps: bool = False,
    transcript_mode: str | None = None,
) -> dict[str, Any]:
    lang = language.strip() if language and language.strip() else None
    prompt = context.strip() if context and context.strip() else None
    params = _function_params(fn)

    # Cohere Transcribe 2 defaults `language="en"` rather than auto-detect;
    # only `"auto"` or `None` maps to `<|unklang|>` in prompt_tokens.
    if lang is None and "language" in params and params["language"].default == "en":
        lang = "auto"

    kwargs: dict[str, Any] = {}
    kwargs.update(_pick_supported_param(fn, _LANGUAGE_PARAM_ALIASES, lang))
    kwargs.update(_pick_supported_param(fn, _CONTEXT_PARAM_ALIASES, prompt))
    if "transcript_mode" in params:
        raw_mode = (
            transcript_mode.strip().lower()
            if isinstance(transcript_mode, str) and transcript_mode.strip()
            else "clean"
        )
        kwargs["transcript_mode"] = "verbatim" if raw_mode == "verbatim" else "clean"
    if word_timestamps and "word_timestamps" in params:
        kwargs["word_timestamps"] = True
    return kwargs


def _pcm_path_to_wav_path(pcm_path: Path, sample_rate: int) -> str:
    """Convert raw PCM to a 16 kHz mono WAV path.

    Some mlx-audio models (e.g. Parakeet) accept file paths but fail on float32
    ndarrays passed to ``generate()``. Writing a sidecar WAV keeps streaming and
    batch inference on the same code path.
    """
    import wave

    pcm = np.fromfile(pcm_path, dtype=np.int16)
    out_rate = sample_rate
    if sample_rate != 16000:
        from mlx_audio.stt.utils import resample_audio

        f32 = pcm.astype(np.float32) / 32768.0
        f32 = resample_audio(f32, sample_rate, 16000)
        pcm = np.clip(f32 * 32768.0, -32768, 32767).astype(np.int16)
        out_rate = 16000

    wav_path = pcm_path.with_suffix(f"{pcm_path.suffix}.wav")
    with wave.open(str(wav_path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(out_rate)
        wf.writeframes(pcm.tobytes())
    return str(wav_path)


def _audio_from_message(message: dict[str, Any]) -> str:
    audio_path = message.get("audio_path")
    if not isinstance(audio_path, str) or not audio_path:
        raise ValueError("missing audio_path")
    path = Path(audio_path)
    if not path.is_file():
        raise FileNotFoundError(audio_path)

    if message.get("audio_format") != "pcm_s16le":
        return audio_path

    sample_rate = int(message.get("sample_rate") or 16000)
    return _pcm_path_to_wav_path(path, sample_rate)


def _audio_seconds(audio: str) -> float | None:
    """Return the length of a PCM WAV file in seconds, or None."""
    try:
        with wave.open(audio, "rb") as wf:
            rate = wf.getframerate()
            return wf.getnframes() / rate if rate > 0 else None
    except (wave.Error, OSError, EOFError):
        return None


def _max_tokens_for(seconds: float) -> int:
    return math.ceil(seconds * _TOKENS_PER_SECOND_CAP) + _TOKEN_CAP_MARGIN


def _is_periodic(tokens: list[int], period: int) -> bool:
    """True when the tail of max(48, 4 * period) tokens repeats with this period."""
    window = max(_LOOP_MIN_TOKENS, _LOOP_MIN_PERIODS * period)
    n = len(tokens)
    if n < window:
        return False
    return all(tokens[i] == tokens[i - period] for i in range(n - window + period, n))


def _is_loop(tokens: list[int]) -> bool:
    if len(tokens) < _LOOP_MIN_TOKENS:
        return False
    if len(set(tokens[-_LOOP_WINDOW:])) <= _LOOP_MAX_UNIQUE:
        return True
    return any(_is_periodic(tokens, p) for p in range(1, _LOOP_MAX_PERIOD + 1))


def detect_and_fix_repetitions(text: str, threshold: int = 20) -> str:
    """Collapse long repeats, ported from Qwen3-ASR.

    Source: QwenLM/Qwen3-ASR qwen_asr/inference/utils.py, commit
    9567667698f195fa807b1581de5c03184e63d2b0 (Apache-2.0, Copyright 2026
    The Alibaba Qwen team). The logic is the same as the source.
    A character that repeats more than ``threshold`` times becomes one
    character. A pattern of 1-20 characters that repeats ``threshold`` or
    more times becomes one copy.
    """

    def fix_char_repeats(s: str, thresh: int) -> str:
        res = []
        i = 0
        n = len(s)
        while i < n:
            count = 1
            while i + count < n and s[i + count] == s[i]:
                count += 1
            if count > thresh:
                res.append(s[i])
            else:
                res.append(s[i : i + count])
            i += count
        return "".join(res)

    def fix_pattern_repeats(s: str, thresh: int, max_len: int = 20) -> str:
        n = len(s)
        min_repeat_chars = thresh * 2
        if n < min_repeat_chars:
            return s

        i = 0
        result = []
        found = False
        while i <= n - min_repeat_chars:
            found = False
            for k in range(1, max_len + 1):
                if i + k * thresh > n:
                    break
                pattern = s[i : i + k]
                valid = True
                for rep in range(1, thresh):
                    start_idx = i + rep * k
                    if s[start_idx : start_idx + k] != pattern:
                        valid = False
                        break
                if valid:
                    end_index = i + thresh * k
                    while end_index + k <= n and s[end_index : end_index + k] == pattern:
                        end_index += k
                    result.append(pattern)
                    result.append(fix_pattern_repeats(s[end_index:], thresh, max_len))
                    i = n
                    found = True
                    break
            if found:
                break
            result.append(s[i])
            i += 1

        if not found:
            result.append(s[i:])
        return "".join(result)

    text = fix_char_repeats(text, threshold)
    return fix_pattern_repeats(text, threshold)


def _can_stream(model: Any) -> bool:
    """True for a model with the Qwen3-ASR stream contract.

    Qwen3-ASR stream_generate() yields (token, logprobs) and stops at EOS.
    Other mlx-audio models also have stream_generate() but yield other
    types, so the check also asks for the tokenizer and extract_language().
    """
    return all(
        callable(getattr(model, name, None))
        for name in ("stream_generate", "extract_language")
    ) and hasattr(getattr(model, "_tokenizer", None), "decode")


def _load_waveform(audio: str) -> np.ndarray:
    from mlx_audio.stt.utils import load_audio

    return np.array(load_audio(audio))


def _stream_decode(
    model: Any, wav: np.ndarray, kwargs: dict[str, Any]
) -> tuple[str, bool, str | None]:
    """Decode one chunk like Qwen3-ASR _generate_single_chunk(); stop on a loop.

    Without a loop, the text is the same as the text of generate(). Returns
    (text, looped, language). The language is the one that the model
    detected, only when no language was sent.
    """
    tokens: list[int] = []
    looped = False
    for token, _ in model.stream_generate(wav, **kwargs):
        tokens.append(int(token))
        if _is_loop(tokens):
            looped = True
            break
    text = model._tokenizer.decode(tokens, skip_special_tokens=True)
    detected: str | None = None
    if kwargs.get("language") is None:
        lang, text = model.extract_language(text)
        detected = _language_value(lang)
    return text, looped, detected


def _transcribe_streamed(
    model: Any,
    wav: np.ndarray,
    *,
    language: str | None,
    context: str | None,
) -> tuple[str, str | None]:
    sample_rate = int(getattr(model, "sample_rate", 16000))
    seconds = len(wav) / sample_rate
    # generate() pads audio shorter than 1 s to 1 s. Do the same.
    if len(wav) < sample_rate:
        wav = np.pad(wav, (0, sample_rate - len(wav)))

    kwargs = _transcribe_kwargs(model.stream_generate, language=language, context=context)
    if "max_tokens" in _function_params(model.stream_generate):
        kwargs["max_tokens"] = _max_tokens_for(seconds)

    text, looped, detected = _stream_decode(model, wav, kwargs)
    if not looped:
        return text, detected

    trimmed = _strip_prompt_kwargs(kwargs)
    if trimmed == kwargs:
        _log("loop detected; retry without context: skipped (no context)")
        return text, detected
    retry_text, retry_looped, retry_detected = _stream_decode(model, wav, trimmed)
    _log(f"loop detected; retry without context: {'looped' if retry_looped else 'ok'}")
    return retry_text, retry_detected


def _call_generate(model: Any, audio: str, kwargs: dict[str, Any]) -> Any:
    try:
        return model.generate(audio, **kwargs)
    except TypeError:
        trimmed = _strip_prompt_kwargs(kwargs)
        if trimmed == kwargs:
            raise
        return model.generate(audio, **trimmed)


def _transcribe_generate(
    model: Any,
    audio: str,
    *,
    language: str | None,
    context: str | None,
    word_timestamps: bool = False,
    transcript_mode: str | None = None,
) -> tuple[str, str | None, list[dict[str, Any]] | None]:
    kwargs = _transcribe_kwargs(
        model.generate,
        language=language,
        context=context,
        word_timestamps=word_timestamps,
        transcript_mode=transcript_mode,
    )
    params = _function_params(model.generate)
    seconds = _audio_seconds(audio)
    if seconds is not None and "max_tokens" in params:
        budget = _max_tokens_for(seconds)
        if "transcript_mode" in params:
            # Cohere Transcribe 2 iterates per-window and caps greedy tokens;
            # keep long files from expanding silent windows past 1024 tokens.
            budget = min(budget, 1024)
        kwargs["max_tokens"] = budget
    used_word_timestamps = bool(kwargs.get("word_timestamps"))
    try:
        result = _call_generate(model, audio, kwargs)
    except ValueError as exc:
        if not used_word_timestamps:
            raise
        _log(f"word timestamps failed, retrying without word_timestamps: {exc}")
        used_word_timestamps = False
        fallback_kwargs = {k: v for k, v in kwargs.items() if k != "word_timestamps"}
        result = _call_generate(model, audio, fallback_kwargs)
    sent = bool(language and language.strip() and language.strip().lower() != "auto")
    detected = None if sent else _language_from_result(result)
    words = _words_from_result(result) if used_word_timestamps else None
    return _text_from_result(result), detected, words


def _run_transcribe(
    audio: str,
    *,
    language: str | None,
    context: str | None,
    word_timestamps: bool = False,
    transcript_mode: str | None = None,
) -> tuple[str, str | None, list[dict[str, Any]] | None]:
    model = _state["model"]
    if model is None:
        raise RuntimeError("model not loaded")

    result: tuple[str, str | None, list[dict[str, Any]] | None] | None = None
    if _can_stream(model):
        wav = _load_waveform(audio)
        sample_rate = int(getattr(model, "sample_rate", 16000))
        if len(wav) <= _STREAM_MAX_SECONDS * sample_rate:
            stream_text, stream_detected = _transcribe_streamed(
                model, wav, language=language, context=context
            )
            result = (stream_text, stream_detected, None)
    if result is None:
        result = _transcribe_generate(
            model,
            audio,
            language=language,
            context=context,
            word_timestamps=word_timestamps,
            transcript_mode=transcript_mode,
        )

    text, detected, words = result
    return detect_and_fix_repetitions(text.strip()).strip(), detected, words


def _transcribe_detailed(
    audio: str,
    *,
    language: str | None,
    context: str | None,
    transcript_mode: str | None = None,
) -> tuple[str, str | None]:
    """Return (text, detected language). The language is None when a language
    was sent or the model gave none."""
    text, detected, _ = _run_transcribe(
        audio,
        language=language,
        context=context,
        word_timestamps=False,
        transcript_mode=transcript_mode,
    )
    return text, detected


def _transcribe_with_words(
    audio: str,
    *,
    language: str | None,
    context: str | None,
    transcript_mode: str | None = None,
) -> tuple[str, str | None, list[dict[str, Any]] | None]:
    return _run_transcribe(
        audio,
        language=language,
        context=context,
        word_timestamps=True,
        transcript_mode=transcript_mode,
    )


def _transcribe(
    audio: str,
    *,
    language: str | None,
    context: str | None,
    transcript_mode: str | None = None,
) -> str:
    return _transcribe_detailed(
        audio,
        language=language,
        context=context,
        transcript_mode=transcript_mode,
    )[0]


def _handle_transcribe(message: dict[str, Any]) -> None:
    req_id = message.get("id")

    try:
        audio = _audio_from_message(message)
        transcript_mode = message.get("transcript_mode")
        if bool(message.get("word_timestamps")):
            text, detected, words = _transcribe_with_words(
                audio,
                language=message.get("language"),
                context=message.get("context"),
                transcript_mode=transcript_mode,
            )
        else:
            text, detected = _transcribe_detailed(
                audio,
                language=message.get("language"),
                context=message.get("context"),
                transcript_mode=transcript_mode,
            )
            words = None
        reply: dict[str, Any] = {"id": req_id, "type": "final", "text": text}
        if detected:
            reply["language"] = detected
        if words:
            reply["words"] = words
        _send(reply)
    except Exception as exc:
        _log(f"inference error: {exc}")
        _send({"id": req_id, "error": str(exc)})


def _item_field(item: Any, names: tuple[str, ...]) -> Any:
    """Read the first present attribute/key from an aligned-item span."""
    for name in names:
        value = item.get(name) if isinstance(item, dict) else getattr(item, name, None)
        if value is not None:
            return value
    return None


def _handle_align(message: dict[str, Any]) -> None:
    """Forced alignment: word times for (audio, text, language).

    Used only by a worker that loaded a forced-aligner model (specs/
    meeting-transcription-v2.md section 3.6). Input: ``{id, audio_path,
    audio_format, sample_rate, text, language}``. Output: ``{id, type:
    "aligned", words: [{text, start, end}]}`` with start/end in seconds
    relative to the audio start. A worker that loaded an ASR model answers
    with an error (its ``generate`` is not an aligner).
    """
    req_id = message.get("id")
    try:
        model = _state["model"]
        if model is None:
            raise RuntimeError("model not loaded")

        text = message.get("text")
        if not isinstance(text, str) or not text.strip():
            raise ValueError("missing text")

        audio = _audio_from_message(message)
        language = message.get("language")
        result = model.generate(
            audio,
            text,
            language=language if isinstance(language, str) and language else "English",
        )

        # generate() returns a ForcedAlignResult (iterable of items) for a
        # single sample; be defensive about list wrappers.
        items = result.items if hasattr(result, "items") else list(result)
        words = []
        for item in items:
            wtext = _item_field(item, ("text",))
            start = _item_field(item, ("start_time", "start"))
            end = _item_field(item, ("end_time", "end"))
            if wtext is None or start is None or end is None:
                continue
            words.append(
                {
                    "text": str(wtext),
                    "start": float(start),
                    "end": float(end),
                }
            )
        _send({"id": req_id, "type": "aligned", "words": words})
    except Exception as exc:
        _log(f"align error: {exc}")
        _send({"id": req_id, "error": str(exc)})


def _serve() -> None:
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue

        try:
            message = json.loads(line)
        except json.JSONDecodeError as exc:
            _send({"error": f"invalid json: {exc}"})
            continue

        msg_type = message.get("type")
        if msg_type == "shutdown":
            _log("shutting down")
            return
        if msg_type == "transcribe":
            _handle_transcribe(message)
            continue
        if msg_type == "align":
            _handle_align(message)
            continue
        _send({"id": message.get("id"), "error": f"unknown message type: {msg_type}"})


# ---------------------------------------------------------------------------
# LLM mode (specs/local-mlx-llm.md section 2).
#
# ``--llm --model <hfId> --port <port>`` loads an mlx-lm model and serves an
# OpenAI-style API on 127.0.0.1. HTTPServer handles one request at a time, so
# generation is serial. Strict JSON uses an llguidance logits processor
# (probe X2, .scratchpad/probe-x2/harness.py). Keep whitespace_flexible True:
# compact whitespace broke the output in probe X2.
# ---------------------------------------------------------------------------

# The JSON options of every strict grammar. Flexible whitespace stays on, so
# the model can start its natural pretty layout (probe X2: compact JSON made
# Qwen3.5 give empty lists and loops). The pattern bounds each whitespace run
# between two JSON tokens to 24 characters: the deepest pretty indent of our
# schemas is about 13 (newline + 3 levels of 4 spaces). Without the bound,
# Gemma 4 E2B wrote "\n" + 4 spaces until max_tokens after a closed list
# (PR #258, run 954be5f9: 3104 content chars, then only whitespace).
_JSON_GRAMMAR_OPTIONS: dict[str, Any] = {
    "whitespace_flexible": True,
    "whitespace_pattern": r"[\x20\x0A\x0D\x09]{0,24}",
}

# Tokens that the presence penalty looks back over (see _LlmEngine.complete).
_PRESENCE_CONTEXT_TOKENS = 4096
_LLM_DEFAULT_MAX_TOKENS = 4096
# (open, close) of an empty thinking block. Qwen3.5 and Gemma 4.
_THINK_PAIRS: tuple[tuple[str, str], ...] = (("<think>", "</think>"), ("<|channel>", "<channel|>"))


class _BadRequest(Exception):
    pass


class _ContextExceeded(Exception):
    """The prompt and max_tokens do not fit the context window of the model.

    The worker sends no request to the model. The reply is HTTP 400 with the
    OpenAI code context_length_exceeded and the token numbers. The server
    reads them (apps/server/src/lib/llm/gateway-errors.ts, overflowNumbers),
    splits the input and tries again (specs/llm-runtime-tuning.md 9 item 5).
    """

    def __init__(self, prompt_tokens: int, max_tokens: int, context_tokens: int) -> None:
        self.prompt_tokens = prompt_tokens
        self.max_tokens = max_tokens
        self.context_tokens = context_tokens
        super().__init__(
            f"prompt {prompt_tokens} tokens + max_tokens {max_tokens} > context window {context_tokens} tokens"
        )

    def body(self) -> dict[str, Any]:
        return {
            "error": {
                "type": "invalid_request_error",
                "code": "context_length_exceeded",
                "message": str(self),
                "prompt_tokens": self.prompt_tokens,
                "max_tokens": self.max_tokens,
                "context_tokens": self.context_tokens,
            }
        }


# T1: native tool calling (specs/meeting-chat-agent.md 2.1 point 6, decision D11).
#
# Behind the env var OPENSTYLE_MLX_LLM_NATIVE_TOOLS=1. With the flag off (the
# default) the worker ignores `tools`, `tool_choice`, `tool_calls` and `tool`
# roles, as before. With the flag on:
#   - /v1/chat/completions accepts `tools` (OpenAI function format) and
#     `tool_choice` (auto, required, none), assistant messages with
#     `tool_calls` and messages with the role `tool`;
#   - the engine gives `tools` to the chat template and parses the model output
#     with the mlx-lm tool parser of the tokenizer (tok.tool_parser,
#     tool_call_start, tool_call_end), the way mlx_lm/server.py does;
#   - the reply has message.tool_calls and finish_reason "tool_calls";
#   - `tools` together with response_format (the JSON grammar) is a 400;
#   - thinking stays off (enable_thinking false) unless the caller asks.
# tool_choice "required" is advisory: no grammar forces a call.
_NATIVE_TOOLS_ENV = "OPENSTYLE_MLX_LLM_NATIVE_TOOLS"


def _native_tools_enabled() -> bool:
    return os.environ.get(_NATIVE_TOOLS_ENV, "").strip() == "1"


def _parse_tool_calls_field(raw: Any) -> list[dict[str, Any]]:
    """Normalise assistant tool_calls. Arguments become a dict (the template wants one)."""
    if not isinstance(raw, list):
        raise _BadRequest("tool_calls must be a list")
    calls = []
    for call in raw:
        fn = call.get("function") if isinstance(call, dict) else None
        if not isinstance(fn, dict) or not isinstance(fn.get("name"), str):
            raise _BadRequest("each tool call needs function.name")
        args = fn.get("arguments")
        if isinstance(args, str):
            try:
                args = json.loads(args) if args.strip() else {}
            except json.JSONDecodeError as exc:
                raise _BadRequest(f"tool call arguments are not valid JSON: {exc}") from exc
        if args is None:
            args = {}
        if not isinstance(args, dict):
            raise _BadRequest("tool call arguments must be a JSON object")
        calls.append(
            {
                "id": call.get("id") if isinstance(call.get("id"), str) else "",
                "type": "function",
                "function": {"name": fn["name"], "arguments": args},
            }
        )
    return calls


def _parse_tools(body: dict[str, Any]) -> tuple[list[dict[str, Any]] | None, str | None]:
    tools = body.get("tools")
    choice = body.get("tool_choice")
    if choice is not None and choice not in ("auto", "required", "none"):
        raise _BadRequest("tool_choice must be auto, required or none")
    if tools is None or tools == []:
        return None, choice
    if not isinstance(tools, list):
        raise _BadRequest("tools must be a list")
    for tool in tools:
        fn = tool.get("function") if isinstance(tool, dict) else None
        if not isinstance(fn, dict) or not isinstance(fn.get("name"), str) or tool.get("type") != "function":
            raise _BadRequest("each tool must be {type: function, function: {name, ...}}")
    return tools, choice


def _message_text(content: Any) -> str:
    """Flatten OpenAI content (a string or a list of text parts) to a string."""
    if content is None:
        return ""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        parts = []
        for part in content:
            if isinstance(part, dict) and part.get("type") == "text":
                parts.append(str(part.get("text") or ""))
            elif isinstance(part, str):
                parts.append(part)
            else:
                raise _BadRequest("only text content parts are supported")
        return "".join(parts)
    raise _BadRequest("message content must be a string or a list of text parts")


def _opt_number(body: dict[str, Any], name: str, cast: Any) -> Any:
    value = body.get(name)
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise _BadRequest(f"{name} must be a number")
    return cast(value)


def _parse_chat_request(body: Any) -> dict[str, Any]:
    """Validate a /v1/chat/completions body. Unknown fields are ignored."""
    if not isinstance(body, dict):
        raise _BadRequest("request body must be a JSON object")
    stream_val = body.get("stream")
    if stream_val is not None and not isinstance(stream_val, bool):
        raise _BadRequest("stream must be a boolean")
    stream = bool(stream_val)
    stream_options = body.get("stream_options")
    if stream_options is not None and not isinstance(stream_options, dict):
        raise _BadRequest("stream_options must be an object")
    include_usage = bool((stream_options or {}).get("include_usage", False))

    native_tools = _native_tools_enabled()
    messages = body.get("messages")
    if not isinstance(messages, list) or not messages:
        raise _BadRequest("messages must be a non-empty list")
    parsed_messages = []
    for msg in messages:
        if not isinstance(msg, dict) or not isinstance(msg.get("role"), str):
            raise _BadRequest("each message needs a role")
        parsed = {"role": msg["role"], "content": _message_text(msg.get("content"))}
        if native_tools:
            if msg["role"] == "assistant" and msg.get("tool_calls"):
                parsed["tool_calls"] = _parse_tool_calls_field(msg["tool_calls"])
            if msg["role"] == "tool":
                for key in ("tool_call_id", "name"):
                    if isinstance(msg.get(key), str):
                        parsed[key] = msg[key]
        parsed_messages.append(parsed)

    max_tokens = body.get("max_tokens", body.get("max_completion_tokens"))
    if max_tokens is None:
        max_tokens = _LLM_DEFAULT_MAX_TOKENS
    if isinstance(max_tokens, bool) or not isinstance(max_tokens, int) or max_tokens < 1:
        raise _BadRequest("max_tokens must be a positive integer")

    stop = body.get("stop")
    if stop is None:
        stop = []
    elif isinstance(stop, str):
        stop = [stop]
    elif not (isinstance(stop, list) and all(isinstance(s, str) for s in stop)):
        raise _BadRequest("stop must be a string or a list of strings")

    schema: Any = None
    response_format = body.get("response_format")
    if response_format is not None:
        if not isinstance(response_format, dict):
            raise _BadRequest("response_format must be an object")
        kind = response_format.get("type")
        if kind == "json_schema":
            spec = response_format.get("json_schema")
            schema = spec.get("schema") if isinstance(spec, dict) else response_format.get("schema")
            if not isinstance(schema, dict):
                raise _BadRequest("response_format.json_schema.schema must be an object")
        elif kind == "json_object":
            schema = {"type": "object"}
        elif kind not in (None, "text"):
            raise _BadRequest(f"unsupported response_format type: {kind}")

    kwargs = body.get("chat_template_kwargs")
    if kwargs is not None and not isinstance(kwargs, dict):
        raise _BadRequest("chat_template_kwargs must be an object")
    template_kwargs = dict(kwargs) if kwargs else {}
    enable_thinking = bool(template_kwargs.pop("enable_thinking", False))

    tools, tool_choice = _parse_tools(body) if native_tools else (None, None)
    if tools and schema is not None:
        raise _BadRequest("tools and response_format cannot be used in the same request")
    if stream and schema is not None:
        raise _BadRequest("stream and response_format cannot be used in the same request")

    req = {
        "messages": parsed_messages,
        "max_tokens": max_tokens,
        "temperature": _opt_number(body, "temperature", float),
        "top_p": _opt_number(body, "top_p", float),
        "top_k": _opt_number(body, "top_k", int),
        "min_p": _opt_number(body, "min_p", float),
        # `repeat_penalty` is the llama.cpp spelling; a profile may use it.
        "repetition_penalty": _opt_number(body, "repetition_penalty", float)
        if body.get("repetition_penalty") is not None
        else _opt_number(body, "repeat_penalty", float),
        "presence_penalty": _opt_number(body, "presence_penalty", float),
        "stop": [s for s in stop if s],
        "schema": schema,
        "enable_thinking": enable_thinking,
        "chat_template_kwargs": template_kwargs,
        "stream": stream,
        "include_usage": include_usage,
    }
    if tools:
        # tool_choice "none": the model gets no tools and no call is parsed.
        req["tools"] = None if tool_choice == "none" else tools
        req["tool_choice"] = tool_choice
    return req


def _single_token_id(hf_tok: Any, text: str) -> int | None:
    """Return the id of a token that exists as one vocab entry, else None."""
    vocab = hf_tok.get_vocab() if hasattr(hf_tok, "get_vocab") else {}
    token_id = vocab.get(text)
    return int(token_id) if isinstance(token_id, int) else None


def _generation_config_eos(model_id: str) -> set[int]:
    """Read eos_token_id from generation_config.json (an int or a list)."""
    try:
        if Path(model_id).is_dir():
            root = Path(model_id)
        else:
            from huggingface_hub import snapshot_download

            root = Path(snapshot_download(model_id, local_files_only=True))
        data = json.loads((root / "generation_config.json").read_text())
    except Exception:
        return set()
    eos = data.get("eos_token_id")
    if isinstance(eos, int):
        return {eos}
    if isinstance(eos, list):
        return {int(e) for e in eos if isinstance(e, int)}
    return set()


def _stop_token_ids(tok: Any, hf_tok: Any, model_id: str) -> set[int]:
    ids = {int(i) for i in (getattr(tok, "eos_token_ids", None) or [])}
    eos = getattr(hf_tok, "eos_token_id", None)
    if isinstance(eos, int):
        ids.add(eos)
    ids |= _generation_config_eos(model_id)
    im_end = _single_token_id(hf_tok, "<|im_end|>")
    if im_end is not None:
        ids.add(im_end)
    return ids


class _JsonGrammar:
    """mlx-lm logits processor that forces output to match a JSON Schema.

    Copied from the probe X2 harness. One extra: when ``think`` is set
    (thinking on), the first token may also open a thinking block. The grammar
    then waits until the block closes and starts after it. With thinking off,
    an empty block is already in the prompt (Qwen3.5) or absent (Gemma 4), so
    the grammar starts at the first token.
    """

    def __init__(
        self,
        matcher: Any,
        n_vocab: int,
        *,
        think: tuple[int, int] | None,
        allocate: Any,
        fill: Any,
        apply: Any,
    ) -> None:
        self.m = matcher
        self.think = think
        self._n_vocab = n_vocab
        self._allocate = allocate
        self.bitmask = allocate(1, n_vocab)
        self._fill = fill
        self._apply = apply
        self.state = "start"  # start | first | thinking | fresh | grammar
        self.thought = False

    def snapshot(self) -> "_JsonGrammar":
        """Return an independent deep copy of this grammar matcher for speculative drafting."""
        clone = _JsonGrammar(
            self.m.deep_copy(),
            self._n_vocab,
            think=self.think,
            allocate=self._allocate,
            fill=self._fill,
            apply=self._apply,
        )
        clone.state = self.state
        clone.thought = self.thought
        return clone

    def _mask(self, logits: Any, allow_open: bool = False) -> Any:
        self._fill(self.m, self.bitmask, 0)
        if allow_open and self.think is not None:
            open_id = self.think[0]
            words = self.bitmask.view(np.uint32)
            words[0, open_id // 32] |= np.uint32(1 << (open_id % 32))
        return self._apply(logits, self.bitmask)

    def try_consume_token(self, token: int) -> bool:
        """Advance this (cloned) grammar by one token; return False if grammar rejects it."""
        if self.state == "start":
            self.state = "first"
        if self.state == "first":
            if self.think is not None and token == self.think[0]:
                self.state = "thinking"
                self.thought = True
                return True
            self.state = "grammar"
            if self.m.is_stopped() or self.m.validate_tokens([token]) != 1:
                return False
            return bool(self.m.consume_token(token))
        if self.state == "thinking":
            if token == self.think[1]:  # type: ignore[index]
                self.state = "grammar"
            return True
        if self.m.is_stopped() or self.m.validate_tokens([token]) != 1:
            return False
        return bool(self.m.consume_token(token))

    def _consume(self, token: int) -> None:
        if not self.m.is_stopped() and not self.m.consume_token(token):
            raise RuntimeError(f"grammar rejected token {token}: {self.m.get_error()}")

    def __call__(self, tokens: Any, logits: Any) -> Any:
        if self.state == "start":
            self.state = "first"
            return self._mask(logits, allow_open=True)
        token = int(tokens[-1].item())
        if self.state == "first":
            if self.think is not None and token == self.think[0]:
                self.state = "thinking"
                self.thought = True
                return logits
            self.state = "grammar"
            self._consume(token)
        elif self.state == "thinking":
            if token == self.think[1]:  # type: ignore[index]
                self.state = "grammar"
            return logits if self.state == "thinking" else self._mask(logits)
        else:
            self._consume(token)
        # A finished grammar is "stopped" before the stop token is sampled. Its
        # mask then allows the stop token only. Do not return the raw logits
        # here: the step after the closing brace would be free, and at
        # temperature 1.0 a token that is not a stop token starts text after
        # a complete answer that runs to max_tokens (finish_reason length).
        return self._mask(logits)


# Prefix cache for dictation cleanup (specs/llm-runtime-tuning.md 4.3, 7 step 2,
# 9 item 1: the "boundary-consistent" variant).
#
# The server sends this header on cleanup requests only. With the header, the
# worker prefills the system prefix as its own chunks (_PREFILL_STEP each) and
# then gives the rest of the prompt to stream_generate with that KV cache.
# Value "on" keeps the prefix KV in a one-entry cache and gives each request a
# deep copy; value "off" prefills the prefix each time. The two values do the
# same math in the same chunks, so the output is byte-identical. The prefix
# chunks move the chunk borders of the prompt against a request without the
# header, so that output can differ a little (greedy decoding, float order).
# Enhance and Summarize send no header and keep the mlx-lm path.
#
# _PREFILL_STEP is the mlx-lm default prefill_step_size (see complete()).
_PREFIX_CACHE_HEADER = "X-Openstyle-Prefix-Cache"
_PREFIX_CACHE_MODES = ("on", "off")
_PREFILL_STEP = 2048
# Do not keep a prefix KV that is larger than this. The request still uses the
# prefix chunks, so its output does not change.
_PREFIX_CACHE_MAX_BYTES = 1 << 30
# Operator switch: OPENSTYLE_MLX_LLM_PREFIX_CACHE=off makes "on" act as "off"
# (same output, no stored KV). The byte-compare proof uses it with the app path.
_PREFIX_CACHE_ENV = "OPENSTYLE_MLX_LLM_PREFIX_CACHE"
# Operator switches for SenseNova-Loop / MLX runtime optimizations:
# - OPENSTYLE_MLX_SINKHORN_OPT=off disables the analytical 2x2 Sinkhorn + @mx.compile patch.
# - OPENSTYLE_MLX_KV_BITS=8 (or 4) enables KV cache quantization for full-attention layers.
# - OPENSTYLE_MLX_KV_QUANT_START=1024 sets the token threshold before quantizing KV cache.
_SINKHORN_OPT_ENV = "OPENSTYLE_MLX_SINKHORN_OPT"
_KV_BITS_ENV = "OPENSTYLE_MLX_KV_BITS"
_KV_QUANT_START_ENV = "OPENSTYLE_MLX_KV_QUANT_START"
_KV_GROUP_SIZE = 64
_KV_QUANT_START_DEFAULT = 1024
_DRAFT_MODEL_ENV = "OPENSTYLE_MLX_LLM_DRAFT_MODEL"
_DFLASH2_BITS_ENV = "OPENSTYLE_MLX_DFLASH2_BITS"
_PLD_ENV = "OPENSTYLE_MLX_PLD"


def _requested_draft_type() -> str | None:
    draft_path = os.environ.get(_DRAFT_MODEL_ENV, "").strip()
    if not draft_path:
        return None
    try:
        import mlx_gemma4_assistant

        return mlx_gemma4_assistant.draft_model_type(draft_path)
    except Exception:
        return None


def _maybe_load_draft_model(model: Any) -> tuple[str, Any] | None:
    """Optionally load a speculative draft model (DFlash2 or Gemma4Assistant) when
    OPENSTYLE_MLX_LLM_DRAFT_MODEL is set."""
    draft_path = os.environ.get(_DRAFT_MODEL_ENV, "").strip()
    if not draft_path:
        return None
    root = getattr(model, "_root", model)
    lm = getattr(model, "_lm", getattr(root, "language_model", model))
    mtype = (
        getattr(getattr(root, "config", None), "model_type", None)
        or getattr(getattr(lm, "config", None), "model_type", None)
        or getattr(lm, "model_type", None)
    )
    dtype = _requested_draft_type()
    if dtype == "gemma4_assistant" and mtype in ("gemma4", "gemma4_text"):
        try:
            import mlx_gemma4_assistant

            draft = mlx_gemma4_assistant.load_gemma4_assistant_draft(draft_path)
            _log(f"gemma4_assistant: loaded draft model {draft_path}")
            return ("gemma4_assistant", draft)
        except Exception as exc:
            _log(
                f"gemma4_assistant: failed to load draft model {draft_path} ({exc}); "
                "falling back to standard/PLD decode"
            )
            return None
    if mtype != "sensenova_loop":
        _log(f"dflash2: ignoring {_DRAFT_MODEL_ENV} for non-sensenova_loop model ({mtype!r})")
        return None
    bits_raw = os.environ.get(_DFLASH2_BITS_ENV, "4").strip()
    quant_bits = int(bits_raw) if bits_raw in ("4", "8") else None
    try:
        import mlx_dflash2

        draft = mlx_dflash2.load_dflash2_draft(draft_path, quantize_bits=quant_bits)
        _log(f"dflash2: loaded draft model {draft_path} (quantize_bits={quant_bits})")
        return ("dflash2", draft)
    except Exception as exc:
        _log(f"dflash2: failed to load draft model {draft_path} ({exc}); falling back to standard decode")
        return None


def _kv_quant_kwargs() -> dict[str, Any]:
    """Optional KV cache quantization kwargs from OPENSTYLE_MLX_KV_BITS (4 or 8)."""
    raw = os.environ.get(_KV_BITS_ENV, "").strip()
    if not raw:
        return {}
    try:
        bits = int(raw)
    except ValueError:
        return {}
    if bits not in (4, 8):
        return {}
    start_raw = os.environ.get(_KV_QUANT_START_ENV, "").strip()
    try:
        start = int(start_raw) if start_raw else _KV_QUANT_START_DEFAULT
    except ValueError:
        start = _KV_QUANT_START_DEFAULT
    return {"kv_bits": bits, "kv_group_size": _KV_GROUP_SIZE, "quantized_kv_start": max(0, start)}


def _prefix_cache_mode(value: str | None) -> str | None:
    """Read the prefix cache header. None when the header is absent."""
    if value is None:
        return None
    mode = value.strip().lower()
    if mode not in _PREFIX_CACHE_MODES:
        raise _BadRequest(f"{_PREFIX_CACHE_HEADER} must be one of: {', '.join(_PREFIX_CACHE_MODES)}")
    if os.environ.get(_PREFIX_CACHE_ENV, "").strip().lower() == "off":
        return "off"
    return mode


def _common_prefix_len(a: list[int], b: list[int]) -> int:
    n = 0
    for x, y in zip(a, b):
        if x != y:
            break
        n += 1
    return n


def _cache_nbytes(cache: list[Any]) -> int | None:
    try:
        return int(sum(c.nbytes for c in cache))
    except Exception:
        return None


# Keep up to two prefix caches (e.g. dictation cleanup + Ask chat) so they
# do not evict each other, while still bounding total memory by _PREFIX_CACHE_MAX_BYTES.
_PREFIX_CACHE_SLOTS = 2


class _PrefixCache:
    """Two-slot LRU cache: token ids of a system prefix and its KV cache."""

    def __init__(self, make_cache: Any, forward: Any) -> None:
        self._make_cache = make_cache
        self._forward = forward
        self._entries: list[tuple[list[int], Any, int]] = []

    @property
    def ids(self) -> list[int] | None:
        return self._entries[-1][0] if self._entries else None

    @property
    def cache(self) -> Any:
        return self._entries[-1][1] if self._entries else None

    def _prefill(self, ids: list[int]) -> Any:
        cache = self._make_cache()
        for i in range(0, len(ids), _PREFILL_STEP):
            self._forward(cache, ids[i : i + _PREFILL_STEP])
        return cache

    def get(self, ids: list[int], keep: bool) -> tuple[Any, int]:
        """Return a KV cache that holds ``ids`` and the number of tokens that
        came from the stored entry (0 on a miss or when ``keep`` is False)."""
        import copy

        if keep:
            for idx, (entry_ids, entry_cache, entry_size) in enumerate(self._entries):
                if entry_ids == ids:
                    if idx != len(self._entries) - 1:
                        self._entries.pop(idx)
                        self._entries.append((entry_ids, entry_cache, entry_size))
                    return copy.deepcopy(entry_cache), len(ids)
        cache = self._prefill(ids)
        if not keep:
            return cache, 0
        size = _cache_nbytes(cache)
        if size is not None and size > _PREFIX_CACHE_MAX_BYTES:
            _log(f"prefix cache: {size} bytes is over the limit; not kept")
            return cache, 0
        entry_bytes = size if size is not None else 0
        while self._entries and (
            len(self._entries) >= _PREFIX_CACHE_SLOTS
            or sum(e[2] for e in self._entries) + entry_bytes > _PREFIX_CACHE_MAX_BYTES
        ):
            self._entries.pop(0)
        self._entries.append((list(ids), cache, entry_bytes))
        return copy.deepcopy(cache), 0


def _strip_thinking(text: str) -> str:
    """Drop a leading thinking block (empty or not) from the answer text."""
    stripped = text.lstrip()
    # Inkling 2 channel format:
    # <|message_model|><|content_thinking|>...<|end_message|><|message_model|><|content_text|>ANSWER<|end_message|>
    if "<|content_text|>" in stripped:
        after = stripped.split("<|content_text|>", 1)[1]
        if after.endswith("<|end_message|>"):
            after = after[: -len("<|end_message|>")]
        return after.strip()
    for open_s, close_s in _THINK_PAIRS:
        if stripped.startswith(open_s) and close_s in stripped:
            return stripped.split(close_s, 1)[1].lstrip()
        # Some chat templates (e.g. LFM3, SenseNova-Loop) place the opening
        # <think> tag in the prompt itself so generation starts inside the
        # thinking block and emits only the closing tag.
        if close_s in stripped and open_s not in stripped.split(close_s, 1)[0]:
            return stripped.split(close_s, 1)[1].lstrip()
    return text


def _cut_at_stop(text: str, stops: list[str]) -> str | None:
    """Return text before the first stop string, or None when no stop string is in it."""
    hits = [text.find(s) for s in stops if s in text]
    return text[: min(hits)] if hits else None


class _LlmEngine:
    """One loaded mlx-lm model. Collaborators are injected for unit tests."""

    def __init__(
        self,
        model_id: str,
        model: Any,
        tok: Any,
        *,
        stop_ids: set[int],
        n_vocab: int,
        stream_generate: Any,
        make_sampler: Any,
        make_logits_processors: Any,
        grammar_factory: Any,
        reset_peak_memory: Any = None,
        make_prompt_cache: Any = None,
        forward: Any = None,
        context_tokens: int | None = None,
    ) -> None:
        self.model_id = model_id
        # The context window of the model (--context-tokens). None: no guard.
        self.context_tokens = context_tokens
        # forward(cache, ids) runs the model on one chunk and fills the cache.
        self._prefix_cache = _PrefixCache(make_prompt_cache, forward)
        # Resets the MLX peak memory counter before each request, so
        # usage.peak_memory_bytes is the peak of that request only.
        self._reset_peak_memory = reset_peak_memory
        self.model = model
        self.tok = tok
        self.stop_ids = set(stop_ids)
        self.n_vocab = n_vocab
        self._stream_generate = stream_generate
        self._make_sampler = make_sampler
        self._make_logits_processors = make_logits_processors
        self._grammar_factory = grammar_factory
        # mlx-lm stream_generate stops on tokenizer.eos_token_ids.
        tok.eos_token_ids = set(self.stop_ids)
        hf_tok = getattr(tok, "_tokenizer", tok)
        self.think: tuple[int, int] | None = None
        for open_s, close_s in _THINK_PAIRS:
            open_id = _single_token_id(hf_tok, open_s)
            close_id = _single_token_id(hf_tok, close_s)
            if open_id is not None and close_id is not None:
                self.think = (open_id, close_id)
                break
        self._seq = 0

    def _tools_kwargs(self, req: dict[str, Any]) -> dict[str, Any]:
        """T1: the `tools` template argument. Empty unless the request has tools."""
        tools = req.get("tools")
        if not tools:
            return {}
        if getattr(self.tok, "tool_call_start", None) is None:
            raise _BadRequest("this model does not support tool calling")
        return {"tools": tools}

    def _split_tool_calls(self, text: str, tools: list[dict[str, Any]]) -> tuple[str, list[dict[str, Any]]]:
        """T1: cut the tool call blocks out of the answer and parse them with the mlx-lm parser."""
        start, end = self.tok.tool_call_start, self.tok.tool_call_end
        calls: list[dict[str, Any]] = []
        content = ""
        rest = text
        while True:
            i = rest.find(start)
            if i < 0:
                content += rest
                break
            content += rest[:i]
            body = rest[i + len(start) :]
            j = body.find(end) if end else -1
            raw, rest = (body[:j], body[j + len(end) :]) if j >= 0 else (body, "")
            try:
                parsed = self.tok.tool_parser(raw, tools)
            except (ValueError, json.JSONDecodeError) as exc:
                # The same as mlx_lm/server.py: a cut or odd call is dropped.
                _log(f"tool call not parsed ({type(exc).__name__}: {exc}): {raw[:200]!r}")
                continue
            for item in parsed if isinstance(parsed, list) else [parsed]:
                self._seq += 1
                calls.append(
                    {
                        "id": f"call_{os.getpid()}_{self._seq}",
                        "type": "function",
                        "function": {
                            "name": item["name"],
                            "arguments": json.dumps(item.get("arguments", {}), ensure_ascii=False),
                        },
                    }
                )
        return content, calls

    def _prompt_ids(self, req: dict[str, Any]) -> list[int]:
        prompt = self.tok.apply_chat_template(
            req["messages"],
            add_generation_prompt=True,
            enable_thinking=req["enable_thinking"],
            tokenize=False,
            **req.get("chat_template_kwargs", {}),
            **self._tools_kwargs(req),
        )
        return list(self.tok.encode(prompt, add_special_tokens=False))

    def _system_prefix_len(self, req: dict[str, Any], ids: list[int]) -> int:
        """The number of prompt tokens before the first user message text.

        The template is rendered once more with the leading system messages
        and one empty user message. The common token prefix of that render and
        the prompt is the system prefix. This works also for templates that
        refuse a prompt without a user message (Qwen3.8). The value depends on
        the request only, so a cache hit and a miss cut at the same token.
        """
        messages = req["messages"]
        n_sys = 0
        while n_sys < len(messages) and messages[n_sys]["role"] == "system":
            n_sys += 1
        if n_sys == 0:
            return 0
        head = self.tok.apply_chat_template(
            [*messages[:n_sys], {"role": "user", "content": ""}],
            add_generation_prompt=True,
            enable_thinking=req["enable_thinking"],
            tokenize=False,
            **req.get("chat_template_kwargs", {}),
            **self._tools_kwargs(req),
        )
        head_ids = list(self.tok.encode(head, add_special_tokens=False))
        # Keep at least one token for stream_generate.
        return min(_common_prefix_len(head_ids, ids), len(ids) - 1)

    def _prepare_generation(self, req: dict[str, Any]) -> tuple[list[int], list[int], dict[str, Any], int, Any, list[Any], float]:
        started = time.perf_counter()
        if self._reset_peak_memory is not None:
            self._reset_peak_memory()
        ids = self._prompt_ids(req)
        # The context guard (specs/llm-runtime-tuning.md 7 step 4). It counts
        # all prompt tokens, also the tokens that come from the prefix cache.
        # The server keeps each call inside the window before it sends, so a
        # refusal here means that its estimate was too low.
        if self.context_tokens is not None and len(ids) + req["max_tokens"] > self.context_tokens:
            exc = _ContextExceeded(len(ids), req["max_tokens"], self.context_tokens)
            _log(f"CONTEXT EXCEEDED: request refused, not generated: {exc}")
            raise exc
        feed, gen_kwargs, cached = ids, {}, 0
        mode = req.get("prefix_cache")
        if mode is not None:
            n = self._system_prefix_len(req, ids)
            if n > 0:
                cache, cached = self._prefix_cache.get(ids[:n], keep=mode == "on")
                feed, gen_kwargs = ids[n:], {"prompt_cache": cache}
                _log(f"prefix cache {mode}: prefix {n} of {len(ids)} tokens, cached {cached}")
        sampler_kwargs: dict[str, Any] = {"temp": req["temperature"] or 0.0}
        for name in ("top_p", "top_k", "min_p"):
            if req[name] is not None:
                sampler_kwargs[name] = req[name]
        procs: list[Any] = []
        penalties: dict[str, Any] = {}
        if req["repetition_penalty"] is not None:
            penalties["repetition_penalty"] = req["repetition_penalty"]
        if req["presence_penalty"] is not None:
            # mlx-lm subtracts the penalty from the logit of each token that
            # appears in the context (the OpenAI meaning). Its default context
            # is the last 20 tokens. The OpenAI meaning is the whole answer, so
            # the context here is long.
            penalties["presence_penalty"] = req["presence_penalty"]
            penalties["presence_context_size"] = _PRESENCE_CONTEXT_TOKENS
        if penalties:
            procs += self._make_logits_processors(**penalties)
        if req["schema"] is not None:
            # A thinking block may open only when thinking is on. With thinking
            # off, Gemma 4 has no block in the prompt but still opens one when
            # the grammar allows it (about 350 hidden tokens on gemma-4-e2b).
            think = self.think if req["enable_thinking"] else None
            grammar = self._grammar_factory(json.dumps(req["schema"]), think)
            procs.append(grammar)
        kv_kwargs = _kv_quant_kwargs()
        if kv_kwargs:
            gen_kwargs.update(kv_kwargs)
        return ids, feed, gen_kwargs, cached, self._make_sampler(**sampler_kwargs), procs, started

    def complete(self, req: dict[str, Any]) -> dict[str, Any]:
        ids, feed, gen_kwargs, cached, sampler, procs, started = self._prepare_generation(req)

        text, last, finish, first_at = "", None, None, None
        # Keep the mlx-lm defaults: prefill step 2048, no KV quantization, no
        # max_kv_size, no MLX cache limit. Each other value lost on speed,
        # memory or output identity (specs/llm-runtime-tuning.md 4.2, 4.4, 4.5).
        for response in self._stream_generate(
            self.model,
            self.tok,
            feed,
            max_tokens=req["max_tokens"],
            sampler=sampler,
            logits_processors=procs,
            **gen_kwargs,
        ):
            if first_at is None:
                first_at = time.perf_counter()
            text += response.text
            last = response
            if req["stop"]:
                cut = _cut_at_stop(text, req["stop"])
                if cut is not None:
                    text, finish = cut, "stop"
                    break
        if finish is None:
            finish = "length" if last is not None and last.finish_reason == "length" else "stop"

        completion_tokens = int(getattr(last, "generation_tokens", 0) or 0)
        message: dict[str, Any] = {"role": "assistant", "content": _strip_thinking(text)}
        if req.get("tools"):
            content, tool_calls = self._split_tool_calls(text, req["tools"])
            message["content"] = _strip_thinking(content)
            if tool_calls:
                message["tool_calls"] = tool_calls
                if finish == "stop":
                    finish = "tool_calls"
        self._seq += 1
        return {
            "id": f"chatcmpl-{os.getpid()}-{self._seq}",
            "object": "chat.completion",
            "created": int(time.time()),
            "model": self.model_id,
            "choices": [
                {
                    "index": 0,
                    "message": message,
                    "finish_reason": finish,
                }
            ],
            "usage": {
                "prompt_tokens": len(ids),
                "completion_tokens": completion_tokens,
                "total_tokens": len(ids) + completion_tokens,
                # Prompt tokens that came from the prefix cache. The OpenAI
                # field is what the AI SDK reads (inputTokens.cacheRead).
                "cached_tokens": cached,
                "prompt_tokens_details": {"cached_tokens": cached},
                **_generation_stats(last, started, first_at, time.perf_counter()),
            },
        }

    def start_stream(self, req: dict[str, Any]) -> Any:
        """Validate/prefill synchronously, then return an iterator of OpenAI SSE chunks."""
        ids, feed, gen_kwargs, cached, sampler, procs, started = self._prepare_generation(req)
        self._seq += 1
        cmpl_id = f"chatcmpl-{os.getpid()}-{self._seq}"
        created = int(time.time())
        stops: list[str] = req["stop"]
        max_stop_hold = max((len(s) for s in stops), default=0) - 1
        tools = req.get("tools")
        tool_start = getattr(self.tok, "tool_call_start", None) if tools else None
        tool_hold = (len(tool_start) - 1) if tool_start else 0

        def _iter() -> Any:
            last, finish, first_at = None, None, None
            sent_role = False
            think_mode = "check"
            think_buf = ""
            think_close = ""
            pending = ""
            in_tool = False
            tool_buf = ""

            def make_chunk(delta: dict[str, Any], finish_reason: str | None = None) -> dict[str, Any]:
                return {
                    "id": cmpl_id,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": self.model_id,
                    "choices": [{"index": 0, "delta": delta, "finish_reason": finish_reason}],
                }

            def emit_text(piece: str) -> list[dict[str, Any]]:
                nonlocal sent_role
                if not piece:
                    return []
                delta: dict[str, Any] = {"content": piece}
                if not sent_role:
                    delta["role"] = "assistant"
                    sent_role = True
                return [make_chunk(delta, None)]

            def route_visible(piece: str, *, flush: bool = False) -> tuple[list[dict[str, Any]], bool]:
                nonlocal pending, in_tool, tool_buf
                if not piece and not flush:
                    return [], False
                if in_tool:
                    tool_buf += piece
                    return [], False
                pending += piece
                if stops:
                    cut = _cut_at_stop(pending, stops)
                    if cut is not None:
                        pending = ""
                        if tool_start and tool_start in cut:
                            idx = cut.find(tool_start)
                            before = cut[:idx]
                            tool_buf += cut[idx:]
                            in_tool = True
                            return emit_text(before), True
                        return emit_text(cut), True
                if tool_start and tool_start in pending:
                    idx = pending.find(tool_start)
                    before = pending[:idx]
                    tool_buf += pending[idx:]
                    pending = ""
                    in_tool = True
                    return emit_text(before), False
                if flush:
                    out = pending
                    pending = ""
                    return emit_text(out), False
                hold = max(max_stop_hold, tool_hold)
                if hold <= 0 or len(pending) <= hold:
                    if hold <= 0 and pending:
                        out = pending
                        pending = ""
                        return emit_text(out), False
                    return [], False
                out = pending[:-hold]
                pending = pending[-hold:]
                return emit_text(out), False

            for response in self._stream_generate(
                self.model,
                self.tok,
                feed,
                max_tokens=req["max_tokens"],
                sampler=sampler,
                logits_processors=procs,
                **gen_kwargs,
            ):
                if first_at is None:
                    first_at = time.perf_counter()
                last = response
                tok_text = response.text
                if not tok_text:
                    continue
                if think_mode == "check":
                    think_buf += tok_text
                    stripped = think_buf.lstrip()
                    if not stripped:
                        continue
                    matched_open = False
                    partial_open = False
                    for open_s, close_s in _THINK_PAIRS:
                        if stripped.startswith(open_s):
                            matched_open = True
                            think_close = close_s
                            after_open = stripped[len(open_s) :]
                            if close_s in after_open:
                                rest = after_open.split(close_s, 1)[1].lstrip()
                                think_mode = "stream"
                                think_buf = ""
                                chunks, stopped = route_visible(rest)
                                for c in chunks:
                                    yield c
                                if stopped:
                                    finish = "stop"
                                    break
                            else:
                                think_mode = "inside"
                                think_buf = after_open
                            break
                        if open_s.startswith(stripped):
                            partial_open = True
                    if finish == "stop":
                        break
                    if matched_open or partial_open:
                        continue
                    # Not a thinking block: flush buffered start as normal text.
                    out_buf = think_buf
                    think_buf = ""
                    think_mode = "stream"
                    chunks, stopped = route_visible(out_buf)
                    for c in chunks:
                        yield c
                    if stopped:
                        finish = "stop"
                        break
                elif think_mode == "inside":
                    think_buf += tok_text
                    if think_close in think_buf:
                        rest = think_buf.split(think_close, 1)[1].lstrip()
                        think_buf = ""
                        think_mode = "stream"
                        chunks, stopped = route_visible(rest)
                        for c in chunks:
                            yield c
                        if stopped:
                            finish = "stop"
                            break
                else:
                    chunks, stopped = route_visible(tok_text)
                    for c in chunks:
                        yield c
                    if stopped:
                        finish = "stop"
                        break

            # Flush any remaining buffered text (unless cut by stop).
            if finish != "stop":
                if think_mode == "check" and think_buf:
                    chunks, stopped = route_visible(think_buf, flush=True)
                    for c in chunks:
                        yield c
                    if stopped:
                        finish = "stop"
                elif think_mode == "stream":
                    chunks, stopped = route_visible("", flush=True)
                    for c in chunks:
                        yield c
                    if stopped:
                        finish = "stop"
                elif think_mode == "inside" and think_buf:
                    # Unclosed think block at end: keep consistent with _strip_thinking(text)
                    # only if enable_thinking was true; otherwise emit nothing inside <think>.
                    if req["enable_thinking"]:
                        chunks, _ = route_visible(think_buf, flush=True)
                        for c in chunks:
                            yield c

            if finish is None:
                finish = "length" if last is not None and last.finish_reason == "length" else "stop"

            if in_tool and tools:
                extra_content, tool_calls = self._split_tool_calls(tool_buf, tools)
                if extra_content.strip():
                    for c in emit_text(extra_content):
                        yield c
                if tool_calls:
                    delta_calls = [
                        {
                            "index": idx,
                            "id": tc["id"],
                            "type": "function",
                            "function": tc["function"],
                        }
                        for idx, tc in enumerate(tool_calls)
                    ]
                    delta: dict[str, Any] = {"tool_calls": delta_calls}
                    if not sent_role:
                        delta["role"] = "assistant"
                        sent_role = True
                    yield make_chunk(delta, None)
                    if finish == "stop":
                        finish = "tool_calls"

            yield make_chunk({}, finish)

            if req.get("include_usage"):
                completion_tokens = int(getattr(last, "generation_tokens", 0) or 0)
                yield {
                    "id": cmpl_id,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": self.model_id,
                    "choices": [],
                    "usage": {
                        "prompt_tokens": len(ids),
                        "completion_tokens": completion_tokens,
                        "total_tokens": len(ids) + completion_tokens,
                        "cached_tokens": cached,
                        "prompt_tokens_details": {"cached_tokens": cached},
                        **_generation_stats(last, started, first_at, time.perf_counter()),
                    },
                }

        return _iter()


def _generation_stats(last: Any, started: float, first_at: float | None, ended: float) -> dict[str, Any]:
    """The mlx-lm stats of one request, for usage (specs/llm-runtime-tuning.md).

    ttft_ms runs from the request start (template, grammar, prefill) to the
    first token. prompt_tps, generation_tps and peak_memory come from the last
    mlx-lm GenerationResponse; peak_memory there is in GB (1e9 bytes).
    """
    stats: dict[str, Any] = {"total_ms": round((ended - started) * 1000, 1)}
    if first_at is not None:
        stats["ttft_ms"] = round((first_at - started) * 1000, 1)
    for name in ("prompt_tps", "generation_tps"):
        value = getattr(last, name, None)
        if isinstance(value, (int, float)):
            stats[name] = round(float(value), 2)
    peak = getattr(last, "peak_memory", None)
    if isinstance(peak, (int, float)):
        stats["peak_memory_bytes"] = int(peak * 1e9)
    return stats


def _metal_info() -> dict[str, Any]:
    """The Metal memory facts of this Mac for the ready line, or {} without Metal.

    max_recommended_working_set_size is the GPU ceiling that mlx-lm wires to
    (mlx_lm/utils.py). The server uses it for the model fit label.
    """
    try:
        import mlx.core as mx

        info = mx.device_info()
    except Exception:
        return {}
    out = {}
    for key in ("max_recommended_working_set_size", "memory_size"):
        value = info.get(key)
        if isinstance(value, int):
            out[key] = value
    return {"metal": out} if out else {}


def _vocab_size(model: Any, hf_tok: Any) -> int:
    """The logits width. Read it from one forward pass, because Gemma 4 keeps
    vocab_size in a nested text config and a wrong size breaks the bitmask."""
    try:
        import mlx.core as mx

        return int(model(mx.array([[0]])).shape[-1])
    except Exception:
        args = getattr(model, "args", None)
        size = getattr(args, "vocab_size", None)
        return int(size) if size else len(hf_tok)


class _VlmTextAdapter:
    """Wrap an mlx-vlm model so mlx-lm's text generation, prompt cache, and
    llguidance bitmasking work identically to an mlx-lm model."""

    def __init__(self, root: Any) -> None:
        self._root = root
        self._lm = getattr(root, "language_model", root)

    def __call__(self, inputs: Any, cache: Any = None, **kwargs: Any) -> Any:
        out = self._lm(inputs, cache=cache, **kwargs)
        return out.logits if hasattr(out, "logits") else out

    def make_cache(self) -> Any:
        if hasattr(self._lm, "make_cache"):
            return self._lm.make_cache()
        if hasattr(self._root, "make_cache"):
            return self._root.make_cache()
        from mlx_lm.models.cache import KVCache

        return [KVCache() for _ in range(len(self._lm.layers))]

    def __getattr__(self, name: str) -> Any:
        if hasattr(self._lm, name):
            return getattr(self._lm, name)
        return getattr(self._root, name)


class _ProcessorTokenizerProxy:
    """Delegate apply_chat_template to an mlx-vlm processor when its inner
    tokenizer (e.g. _Inkling2Tokenizer) omits apply_chat_template."""

    def __init__(self, tok: Any, processor: Any) -> None:
        self._inner = tok
        self._processor = processor

    def apply_chat_template(self, *args: Any, **kwargs: Any) -> Any:
        return self._processor.apply_chat_template(*args, **kwargs)

    def __getattr__(self, name: str) -> Any:
        return getattr(self._inner, name)

    def __len__(self) -> int:
        return len(self._inner)


def _drop_unused_vision_weights(model: Any) -> int:
    """Release vision encoder / projector weights on text-only VLM loads.

    _VlmTextAdapter only calls model.language_model, so keeping vision_tower in
    unified memory wastes ~400-800 MB on models like SenseNova-Loop-9B and Qwen3.5.
    """
    dropped = 0
    for attr in ("vision_tower", "vision_model", "visual", "multi_modal_projector", "mm_projector"):
        if getattr(model, attr, None) is not None:
            try:
                setattr(model, attr, None)
                dropped += 1
            except Exception:
                pass
    if dropped:
        import gc
        import mlx.core as mx

        gc.collect()
        mx.clear_cache()
    return dropped


def _optimize_sensenova_loop(model: Any) -> bool:
    """Apply exact analytical 2x2 Sinkhorn + @mx.compile to SenseNova-Loop MHCRouter.

    For a 2x2 logit matrix L = [[a, b], [c, d]], Sinkhorn-Knopp converges to the
    exact doubly-stochastic matrix [[p, 1-p], [1-p, p]] with:
        p = sigmoid(0.5 * (a + d - b - c))
    This replaces 20 iterations (40 logsumexp ops x 96 router calls = 3,840
    logsumexp ops/token) with one fused compiled Metal kernel per router call,
    with mathematical equivalence (< 1e-6 max error vs 20-iter float32 Sinkhorn).
    """
    if os.environ.get(_SINKHORN_OPT_ENV, "").strip().lower() == "off":
        return False

    lm = getattr(model, "_lm", getattr(model, "language_model", model))
    inner = getattr(lm, "model", lm)
    layers = getattr(inner, "layers", None)
    if not layers:
        return False

    router_cls = None
    for layer in layers:
        r = getattr(layer, "mhc_attn", None)
        if r is not None and type(r).__name__ == "MHCRouter":
            router_cls = type(r)
            break
    if router_cls is None:
        return False
    if getattr(router_cls, "_openstyle_sinkhorn2_patched", False):
        return True

    import mlx.core as mx

    @mx.compile
    def _mhc_route_2stream(
        residual: Any, weight: Any, bias: Any, pre_scale: float
    ) -> tuple[Any, Any, Any]:
        flat = residual.reshape(*residual.shape[:-2], -1).astype(mx.float32)
        normalized = mx.fast.rms_norm(flat, None, 1e-6)
        logits = normalized @ weight.T + bias
        pre = mx.sigmoid(logits[..., :2]).astype(residual.dtype)
        post = 2.0 * mx.sigmoid(logits[..., 2:4])
        delta = 0.5 * (logits[..., 4] + logits[..., 7] - logits[..., 5] - logits[..., 6])
        p = mx.sigmoid(delta)
        q = mx.sigmoid(-delta)
        row0 = mx.stack([p, q], axis=-1)
        row1 = mx.stack([q, p], axis=-1)
        mix = mx.stack([row0, row1], axis=-2)
        branch = (
            pre[..., 0:1] * residual[..., 0, :] + pre[..., 1:2] * residual[..., 1, :]
        ) * pre_scale
        return branch, post, mix

    @mx.compile
    def _mhc_merge_2stream(residual: Any, branch: Any, post: Any, mix: Any) -> Any:
        m = mix.astype(residual.dtype)
        p = m[..., 0, 0][..., None]
        q = m[..., 0, 1][..., None]
        r0 = residual[..., 0, :]
        r1 = residual[..., 1, :]
        post_t = post.astype(branch.dtype)
        out0 = p * r0 + q * r1 + post_t[..., 0:1] * branch
        out1 = q * r0 + p * r1 + post_t[..., 1:2] * branch
        return mx.stack([out0, out1], axis=-2)

    orig_call = router_cls.__call__
    orig_merge = router_cls.merge

    def _fast_call(self: Any, residual: Any) -> tuple[Any, Any, Any]:
        if self.streams == 2 and not self.fixed_identity:
            return _mhc_route_2stream(residual, self.weight, self.bias, self.pre_scale)
        return orig_call(self, residual)

    @staticmethod  # type: ignore[misc]
    def _fast_merge(residual: Any, branch: Any, post: Any, mix: Any) -> Any:
        if residual.shape[-2] == 2:
            return _mhc_merge_2stream(residual, branch, post, mix)
        return orig_merge(residual, branch, post, mix)

    router_cls.__call__ = _fast_call
    router_cls.merge = _fast_merge
    router_cls._openstyle_sinkhorn2_patched = True
    _log("sensenova_loop: enabled exact 2x2 analytical Sinkhorn + @mx.compile MHCRouter")
    return True


def _is_unsupported_model_type_error(exc: Exception) -> bool:
    msg = str(exc).lower()
    return ("model type" in msg and "not supported" in msg) or (
        "requires importing and running a custom module" in msg
    )


def _load_mlx_llm_model(model_id: str) -> tuple[Any, Any]:
    """Load an MLX LLM with mlx-lm, falling back to mlx-vlm when mlx-lm does
    not yet implement the checkpoint's model_type (e.g. qwen4_moe,
    inkling2_loop, sensenova_loop, lfm3)."""
    from mlx_lm import load as lm_load

    # Gemma4Assistant requires mlx-vlm's gemma4 language model (exposes shared_kv_states).
    prefer_vlm = _requested_draft_type() == "gemma4_assistant"
    if not prefer_vlm:
        try:
            return lm_load(model_id)
        except ValueError as exc:
            if not _is_unsupported_model_type_error(exc):
                raise
            _log(f"mlx-lm does not support {model_id} ({exc}); falling back to mlx-vlm")
    else:
        _log(f"loading {model_id} via mlx-vlm for gemma4_assistant speculative decoding")

    from mlx_lm.tokenizer_utils import TokenizerWrapper
    from mlx_vlm import load as vlm_load
    from mlx_vlm.utils import MODEL_REMAPPING, get_model_path

    # Openstyle downloads MLX LLMs with MLX_LLM_ALLOW_PATTERNS (skipping optional
    # vision.safetensors / mtp.safetensors). Under HF_HUB_OFFLINE=1, mlx-vlm's
    # bare snapshot_download() raises IncompleteSnapshotError unless we hand it
    # the local snapshot directory directly.
    vlm_target = model_id
    if not Path(model_id).is_dir() and os.environ.get("HF_HUB_OFFLINE", "").strip().lower() in (
        "1",
        "true",
        "yes",
    ):
        try:
            from huggingface_hub import snapshot_download

            vlm_target = snapshot_download(
                repo_id=model_id,
                local_files_only=True,
                allow_patterns=[
                    "*.json",
                    "model*.safetensors",
                    "*.py",
                    "tokenizer.model",
                    "*.tiktoken",
                    "tiktoken.model",
                    "*.txt",
                    "*.jsonl",
                    "*.jinja",
                ],
            )
        except Exception:
            vlm_target = model_id

    try:
        model, processor = vlm_load(vlm_target)
    except ValueError as exc:
        if "requires importing and running a custom module" not in str(exc).lower():
            raise
        # Some community MLX repos ship a legacy `model_file` in config.json
        # even though mlx-vlm now implements that `model_type` natively. When a
        # built-in mlx_vlm.models.<type> module exists, load via a clean
        # symlinked view without `model_file` so we never execute remote code.
        import importlib.util
        import tempfile

        model_path = Path(vlm_target) if Path(vlm_target).is_dir() else Path(get_model_path(vlm_target))
        cfg = json.loads((model_path / "config.json").read_text(encoding="utf-8"))
        mtype = MODEL_REMAPPING.get(cfg.get("model_type", ""), cfg.get("model_type", ""))
        if not mtype or importlib.util.find_spec(f"mlx_vlm.models.{mtype}") is None:
            raise
        _log(
            f"ignoring repo model_file={cfg.get('model_file')!r} for {model_id}; "
            f"using built-in mlx_vlm.models.{mtype}"
        )
        cfg.pop("model_file", None)
        with tempfile.TemporaryDirectory(prefix="openstyle-vlm-") as tmp:
            tmp_path = Path(tmp)
            for item in model_path.iterdir():
                if item.name == "config.json" or item.suffix == ".py":
                    continue
                (tmp_path / item.name).symlink_to(item)
            (tmp_path / "config.json").write_text(
                json.dumps(cfg, indent=2), encoding="utf-8"
            )
            model, processor = vlm_load(str(tmp_path))
    hf_tok = getattr(processor, "tokenizer", processor)
    while (
        not isinstance(hf_tok, TokenizerWrapper)
        and not hasattr(type(hf_tok), "apply_chat_template")
        and hasattr(hf_tok, "_tokenizer")
    ):
        hf_tok = hf_tok._tokenizer
    if isinstance(hf_tok, TokenizerWrapper):
        tok = hf_tok
    else:
        eos_ids: set[int] = set()
        for src in (
            getattr(model, "config", None),
            getattr(getattr(model, "config", None), "text_config", None),
        ):
            raw_eos = getattr(src, "eos_token_id", None)
            if isinstance(raw_eos, int):
                eos_ids.add(raw_eos)
            elif isinstance(raw_eos, (list, tuple)):
                eos_ids.update(x for x in raw_eos if isinstance(x, int))
        if not getattr(hf_tok, "chat_template", None):
            proc_tpl = getattr(processor, "chat_template", None)
            if isinstance(proc_tpl, str) and proc_tpl:
                hf_tok.chat_template = proc_tpl
        wrapped_tok = (
            _ProcessorTokenizerProxy(hf_tok, processor)
            if not hasattr(type(hf_tok), "apply_chat_template")
            and hasattr(processor, "apply_chat_template")
            else hf_tok
        )
        tok = TokenizerWrapper(
            wrapped_tok,
            eos_token_ids=eos_ids or None,
        )
    dropped = _drop_unused_vision_weights(model)
    if dropped:
        _log(f"vlm text-only load: dropped {dropped} unused vision submodule(s) for {model_id}")
    adapter = _VlmTextAdapter(model)
    _optimize_sensenova_loop(adapter)
    return adapter, tok


def _load_llm_engine(model_id: str, context_tokens: int | None = None) -> _LlmEngine:
    import llguidance.hf
    import mlx.core as mx
    from llguidance import LLMatcher
    from llguidance.mlx import apply_token_bitmask
    from llguidance.numpy import allocate_token_bitmask, fill_next_token_bitmask
    from mlx_lm import stream_generate
    from mlx_lm.models.cache import make_prompt_cache
    from mlx_lm.sample_utils import make_logits_processors, make_sampler

    _log(f"loading llm {model_id} ...")
    model, tok = _load_mlx_llm_model(model_id)
    hf_tok = tok._tokenizer
    stop_ids = _stop_token_ids(tok, hf_tok, model_id)
    n_vocab = _vocab_size(model, hf_tok)
    eos = hf_tok.eos_token_id if isinstance(hf_tok.eos_token_id, int) else min(stop_ids)
    raw_hf_tok = getattr(hf_tok, "_inner", hf_tok)
    ll_tok = llguidance.hf.from_tokenizer(raw_hf_tok, n_vocab=n_vocab, eos_token=eos)
    _log(f"llm ready: n_vocab={n_vocab} stop_ids={sorted(stop_ids)}")

    def grammar_factory(schema_json: str, think: tuple[int, int] | None) -> _JsonGrammar:
        grammar = LLMatcher.grammar_from_json_schema(schema_json, defaults=_JSON_GRAMMAR_OPTIONS)
        matcher = LLMatcher(ll_tok, grammar)
        if matcher.is_error():
            raise _BadRequest(f"invalid json schema: {matcher.get_error()}")
        return _JsonGrammar(
            matcher,
            n_vocab,
            think=think,
            allocate=allocate_token_bitmask,
            fill=fill_next_token_bitmask,
            apply=apply_token_bitmask,
        )

    def forward(cache: list[Any], ids: list[int]) -> None:
        # The same model call and eval as the mlx-lm prefill loop (generate_step).
        model(mx.array(ids)[None], cache=cache)
        mx.eval([c.state for c in cache])
        mx.clear_cache()

    draft_info = _maybe_load_draft_model(model)
    effective_stream_generate = stream_generate
    if draft_info is not None and draft_info[0] == "dflash2":
        import mlx_dflash2

        draft_model = draft_info[1]

        def _speculative_stream_generate(
            m: Any,
            t: Any,
            prompt: Any,
            *,
            max_tokens: int = 256,
            sampler: Any = None,
            logits_processors: Any = None,
            prompt_cache: Any = None,
            **kwargs: Any,
        ) -> Any:
            return mlx_dflash2.dflash2_stream_generate(
                m,
                draft_model,
                t,
                prompt,
                max_tokens=max_tokens,
                sampler=sampler,
                logits_processors=logits_processors,
                prompt_cache=prompt_cache,
            )

        effective_stream_generate = _speculative_stream_generate
    elif draft_info is not None and draft_info[0] == "gemma4_assistant":
        import mlx_gemma4_assistant

        draft_model = draft_info[1]

        def _assistant_stream_generate(
            m: Any,
            t: Any,
            prompt: Any,
            *,
            max_tokens: int = 256,
            sampler: Any = None,
            logits_processors: Any = None,
            prompt_cache: Any = None,
            **kwargs: Any,
        ) -> Any:
            return mlx_gemma4_assistant.gemma4_assistant_stream_generate(
                m,
                draft_model,
                t,
                prompt,
                max_tokens=max_tokens,
                sampler=sampler,
                logits_processors=logits_processors,
                prompt_cache=prompt_cache,
            )

        effective_stream_generate = _assistant_stream_generate
    elif os.environ.get(_PLD_ENV, "").strip().lower() != "off":
        try:
            import mlx_pld

            effective_stream_generate = mlx_pld.pld_stream_generate
            _log("pld: enabled universal prompt-lookup speculative decoding (0 MB extra)")
        except Exception as exc:
            _log(f"pld: unavailable ({exc}); using standard stream_generate")

    return _LlmEngine(
        model_id,
        model,
        tok,
        stop_ids=stop_ids,
        n_vocab=n_vocab,
        stream_generate=effective_stream_generate,
        make_sampler=make_sampler,
        make_logits_processors=make_logits_processors,
        grammar_factory=grammar_factory,
        reset_peak_memory=mx.reset_peak_memory,
        make_prompt_cache=lambda: make_prompt_cache(model),
        forward=forward,
        context_tokens=context_tokens,
    )


def _http_handler_base(model_id: str) -> Any:
    """The shared base of the LLM and embed HTTP handlers: JSON replies,
    OpenAI-style errors and ``GET /v1/models``."""
    from http.server import BaseHTTPRequestHandler

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        route = ""

        def log_message(self, fmt: str, *args: Any) -> None:
            _log(f"http {fmt % args}")

        def _json(self, status: int, payload: dict[str, Any]) -> None:
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            # One connection at a time (HTTPServer is not threaded, so a
            # generation stays serial). Close each connection after its reply:
            # an idle keep-alive socket would hold the server, and Node's fetch
            # opens a new connection that waits about 4 s for that socket to
            # time out. send_header also sets close_connection.
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(data)

        def _error(self, status: int, message: str, kind: str) -> None:
            self._json(status, {"error": {"message": message, "type": kind}})

        def _sse_stream(self, chunks: Any) -> None:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            self.end_headers()
            try:
                for chunk in chunks:
                    line = f"data: {json.dumps(chunk, ensure_ascii=False)}\n\n".encode("utf-8")
                    self.wfile.write(line)
                    self.wfile.flush()
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                _log("sse client disconnected")

        def handle_body(self, body: Any) -> Any:
            raise NotImplementedError

        def do_GET(self) -> None:  # noqa: N802
            if self.path.split("?")[0] == "/v1/models":
                self._json(200, {"object": "list", "data": [{"id": model_id, "object": "model"}]})
            else:
                self._error(404, f"not found: {self.path}", "invalid_request_error")

        def do_POST(self) -> None:  # noqa: N802
            length = int(self.headers.get("Content-Length") or 0)
            raw = self.rfile.read(length) if length > 0 else b""
            if self.path.split("?")[0] != self.route:
                self._error(404, f"not found: {self.path}", "invalid_request_error")
                return
            try:
                result = self.handle_body(json.loads(raw or b"null"))
            except json.JSONDecodeError as exc:
                self._error(400, f"invalid json: {exc}", "invalid_request_error")
            except _BadRequest as exc:
                self._error(400, str(exc), "invalid_request_error")
            except _ContextExceeded as exc:
                self._json(400, exc.body())
            except Exception as exc:
                _log(f"request error: {exc}")
                self._error(500, str(exc), "server_error")
            else:
                if isinstance(result, dict):
                    self._json(200, result)
                else:
                    self._sse_stream(result)

    return Handler


def _make_llm_handler(engine: _LlmEngine) -> Any:
    class Handler(_http_handler_base(engine.model_id)):
        route = "/v1/chat/completions"

        def handle_body(self, body: Any) -> Any:
            req = _parse_chat_request(body)
            req["prefix_cache"] = _prefix_cache_mode(self.headers.get(_PREFIX_CACHE_HEADER))
            if req.get("stream"):
                return engine.start_stream(req)
            return engine.complete(req)

    return Handler


# ---------------------------------------------------------------------------
# Embed mode (specs/local-semantic-search.md 5.2)
#
# ``--embed --model <hfId> [--revision <sha>] --port <port>`` loads an
# EmbeddingGemma 2 checkpoint with mlx_vlm.embedding_loader and serves an
# OpenAI-style ``POST /v1/embeddings``. The server adds the document and
# query prompts (spec S10); this mode embeds the text it gets. Keep bf16:
# Gemma gives bad output in float16 (#233 research comment).
# ---------------------------------------------------------------------------

_EMBED_MAX_INPUTS = 32
_EMBED_MAX_TOKENS = 512
_EMBED_NORM_TOLERANCE = 1e-3


def _parse_embed_request(body: Any, dims: int) -> list[str]:
    """Validate a /v1/embeddings body and return the inputs. ``model`` is ignored."""
    if not isinstance(body, dict):
        raise _BadRequest("request body must be a JSON object")
    inputs = body.get("input")
    if isinstance(inputs, str):
        inputs = [inputs]
    if not (isinstance(inputs, list) and inputs and all(isinstance(t, str) for t in inputs)):
        raise _BadRequest("input must be a string or a non-empty list of strings")
    if len(inputs) > _EMBED_MAX_INPUTS:
        raise _BadRequest(f"input has more than {_EMBED_MAX_INPUTS} items")
    encoding = body.get("encoding_format")
    if encoding not in (None, "float"):
        raise _BadRequest('encoding_format must be "float"')
    dimensions = body.get("dimensions")
    if dimensions is not None and (isinstance(dimensions, bool) or dimensions != dims):
        raise _BadRequest(f"dimensions must be {dims}")
    return inputs


class _EmbedEngine:
    """One loaded embedding model. ``tokenizer`` is a Hugging Face tokenizer;
    ``forward(input_ids, attention_mask)`` returns float32 vectors (n, dims).
    Both are injected for unit tests."""

    def __init__(self, model_id: str, tokenizer: Any, forward: Any) -> None:
        self.model_id = model_id
        self.tok = tokenizer
        self._forward = forward
        self.dims = int(self._vectors(["dims probe"]).shape[1])

    def _vectors(self, texts: list[str]) -> np.ndarray:
        enc = self.tok(
            texts,
            padding=True,
            truncation=True,
            max_length=_EMBED_MAX_TOKENS,
            return_tensors="np",
        )
        return np.asarray(self._forward(enc["input_ids"], enc["attention_mask"]), dtype=np.float32)

    def embed(self, texts: list[str]) -> dict[str, Any]:
        tokens = [len(ids) for ids in self.tok(texts)["input_ids"]]
        vectors = self._vectors(texts)
        if vectors.shape != (len(texts), self.dims):
            raise RuntimeError(f"embedding output has shape {vectors.shape}")
        if not np.isfinite(vectors).all():
            raise RuntimeError("embedding output is not finite")
        norms = np.linalg.norm(vectors, axis=1, keepdims=True)
        if np.any(np.abs(norms - 1.0) > _EMBED_NORM_TOLERANCE):
            vectors = vectors / np.maximum(norms, 1e-9)
        used = sum(min(t, _EMBED_MAX_TOKENS) for t in tokens)
        return {
            "object": "list",
            "model": self.model_id,
            "data": [
                {"object": "embedding", "index": i, "embedding": [float(x) for x in row]}
                for i, row in enumerate(vectors)
            ],
            "usage": {"prompt_tokens": used, "total_tokens": used},
            "openstyle": {
                "tokens": tokens,
                "truncated": [t > _EMBED_MAX_TOKENS for t in tokens],
            },
        }


def _resolve_model_dir(model_id: str, revision: str | None) -> Path:
    """The local snapshot folder of ``model_id`` at ``revision`` (else refs/main).

    The server downloads only the files the model needs, so this reads the
    cache layout directly. ``snapshot_download(local_files_only=True)`` would
    refuse the snapshot because the README and license files are absent.
    """
    if Path(model_id).is_dir():
        return Path(model_id)
    from huggingface_hub.constants import HF_HUB_CACHE

    repo = Path(HF_HUB_CACHE) / ("models--" + model_id.replace("/", "--"))
    if revision is None:
        ref = repo / "refs" / "main"
        if not ref.is_file():
            raise FileNotFoundError(f"{model_id} is not downloaded")
        revision = ref.read_text().strip()
    path = repo / "snapshots" / revision
    if not (path / "config.json").is_file():
        raise FileNotFoundError(f"{model_id} at {revision} is not downloaded")
    return path


def _load_embed_engine(model_id: str, revision: str | None = None) -> _EmbedEngine:
    import gc

    import mlx.core as mx
    from mlx_vlm.embedding_loader import load_embedding_model
    from transformers import AutoTokenizer

    _log(f"loading embedding model {model_id}@{revision or 'main'} ...")
    path = _resolve_model_dir(model_id, revision)
    model = load_embedding_model(path)
    # Text only: drop the image and audio towers (a no-op for a text-only repo).
    for attr in ("vision_tower", "embed_vision", "audio_tower", "embed_audio"):
        if getattr(model, attr, None) is not None:
            setattr(model, attr, None)
    gc.collect()
    mx.clear_cache()
    tok = AutoTokenizer.from_pretrained(str(path))
    tok.padding_side = "right"

    def forward(input_ids: Any, attention_mask: Any) -> np.ndarray:
        out = model(input_ids=mx.array(input_ids), attention_mask=mx.array(attention_mask))
        vectors = out.text_embeds.astype(mx.float32)
        mx.eval(vectors)
        found = np.array(vectors)
        # As in the reranker: else the cache grows to many gigabytes during an index.
        mx.clear_cache()
        return found

    engine = _EmbedEngine(model_id, tok, forward)
    _log(f"embedding model ready: dims={engine.dims}")
    return engine


def _make_embed_handler(engine: _EmbedEngine) -> Any:
    class Handler(_http_handler_base(engine.model_id)):
        route = "/v1/embeddings"

        def handle_body(self, body: Any) -> dict[str, Any]:
            return engine.embed(_parse_embed_request(body, engine.dims))

    return Handler


# ---------------------------------------------------------------------------
# Rerank mode (specs/meeting-chat-agent.md 7.4.3)
#
# ``--rerank --model <hfId> [--revision <sha>] --port <port>`` loads a
# Qwen3-Reranker checkpoint with mlx_lm and serves ``POST /v1/rerank``. The
# model is a causal LM. The score of a (query, document) pair is the
# probability of the token "yes" against "no" at the last position of the
# prompt (https://huggingface.co/Qwen/Qwen3-Reranker-0.6B). Several pairs go
# through one forward pass: the rows are right-padded, the model is causal,
# and the score is read at the last REAL position of each row, so a padded
# row scores the same as the same row alone.
# ---------------------------------------------------------------------------

_RERANK_MAX_DOCS = 64
_RERANK_MAX_DOC_TOKENS = 700
_RERANK_MAX_QUERY_TOKENS = 256
# Pairs per forward pass when the request has no ``batch``.
_RERANK_DEFAULT_BATCH = 8
_RERANK_MAX_BATCH = 32
_RERANK_PREFIX = (
    "<|im_start|>system\nJudge whether the Document meets the requirements based on the Query "
    'and the Instruct provided. Note that the answer can only be "yes" or "no".<|im_end|>\n'
    "<|im_start|>user\n"
)
_RERANK_SUFFIX = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
_RERANK_INSTRUCT = "Given a question about a meeting, retrieve the passages of meetings that answer it"


def _parse_rerank_request(body: Any) -> tuple[str, list[str], int]:
    """Validate a /v1/rerank body. Returns (query, documents, batch)."""
    if not isinstance(body, dict):
        raise _BadRequest("request body must be a JSON object")
    query = body.get("query")
    if not isinstance(query, str) or not query.strip():
        raise _BadRequest("query must be a non-empty string")
    docs = body.get("documents")
    if not (isinstance(docs, list) and docs and all(isinstance(d, str) for d in docs)):
        raise _BadRequest("documents must be a non-empty list of strings")
    if len(docs) > _RERANK_MAX_DOCS:
        raise _BadRequest(f"documents has more than {_RERANK_MAX_DOCS} items")
    batch = body.get("batch", _RERANK_DEFAULT_BATCH)
    if isinstance(batch, bool) or not isinstance(batch, int) or not 1 <= batch <= _RERANK_MAX_BATCH:
        raise _BadRequest(f"batch must be an integer from 1 to {_RERANK_MAX_BATCH}")
    return query, docs, batch


class _RerankEngine:
    """One loaded reranker. ``tokenizer`` has ``encode(text) -> list[int]`` and
    ``decode(ids) -> str``. ``forward(rows, lengths)`` gets ``rows`` (a list of
    equal-length token lists, right-padded) and ``lengths`` (the real token
    count of each row) and returns the "yes" probability of each row. Both are
    injected for unit tests."""

    def __init__(self, model_id: str, tokenizer: Any, forward: Any, pad_id: int = 0) -> None:
        self.model_id = model_id
        self.tok = tokenizer
        self._forward = forward
        self._pad_id = pad_id

    def _cut(self, text: str, max_tokens: int) -> str:
        ids = self.tok.encode(text)
        return text if len(ids) <= max_tokens else self.tok.decode(ids[:max_tokens])

    def _pair_ids(self, query: str, doc: str) -> list[int]:
        text = (
            f"{_RERANK_PREFIX}<Instruct>: {_RERANK_INSTRUCT}\n<Query>: {query}\n"
            f"<Document>: {doc}{_RERANK_SUFFIX}"
        )
        return list(self.tok.encode(text))

    def score(self, query: str, docs: list[str], batch: int = _RERANK_DEFAULT_BATCH) -> list[float]:
        query = self._cut(query, _RERANK_MAX_QUERY_TOKENS)
        ids = [self._pair_ids(query, self._cut(d, _RERANK_MAX_DOC_TOKENS)) for d in docs]
        # Sort by length, so a batch has little padding. Put the scores back in
        # the order of ``docs``.
        order = sorted(range(len(ids)), key=lambda i: len(ids[i]))
        scores = [0.0] * len(ids)
        for start in range(0, len(order), batch):
            chunk = order[start : start + batch]
            lengths = [len(ids[i]) for i in chunk]
            width = max(lengths)
            rows = [ids[i] + [self._pad_id] * (width - len(ids[i])) for i in chunk]
            probs = [float(p) for p in self._forward(rows, lengths)]
            if len(probs) != len(chunk) or not all(math.isfinite(p) for p in probs):
                raise RuntimeError("rerank output is not finite or has a wrong size")
            for i, p in zip(chunk, probs):
                scores[i] = p
        return scores


def _load_rerank_engine(model_id: str, revision: str | None = None) -> _RerankEngine:
    import mlx.core as mx
    from mlx_lm import load

    _log(f"loading reranker {model_id}@{revision or 'main'} ...")
    path = _resolve_model_dir(model_id, revision)
    model, tok = load(str(path))
    hf = getattr(tok, "_tokenizer", tok)
    yes_id = hf.convert_tokens_to_ids("yes")
    no_id = hf.convert_tokens_to_ids("no")
    pad_id = getattr(hf, "pad_token_id", None) or 0

    # The "no" and "yes" rows of the output head, in float32. The head is tied
    # to the embedding in Qwen3, so these are two rows of the embedding. A
    # bf16 head rounds a logit near 20 to a step of 0.125, which moves a
    # probability by a few percent.
    head = getattr(model, "lm_head", None)
    head_weight = head.weight if head is not None else model.model.embed_tokens.weight
    pair_weight = head_weight[mx.array([no_id, yes_id])].astype(mx.float32)

    def forward(rows: list[list[int]], lengths: list[int]) -> list[float]:
        # The decoder only (``model.model``), then the two head rows on the last
        # real position of each row. The full logits (rows x width x
        # vocabulary) would need gigabytes.
        hidden = model.model(mx.array(rows))
        last = hidden[mx.arange(len(rows)), mx.array([n - 1 for n in lengths])]
        pair = last.astype(mx.float32) @ pair_weight.T
        p_yes = mx.softmax(pair, axis=1)[:, 1]
        mx.eval(p_yes)
        mx.clear_cache()
        return np.array(p_yes).tolist()

    engine = _RerankEngine(model_id, tok, forward, pad_id=int(pad_id))
    engine.score("warm up", ["warm up"])
    _log("reranker ready")
    return engine


def _make_rerank_handler(engine: _RerankEngine) -> Any:
    class Handler(_http_handler_base(engine.model_id)):
        route = "/v1/rerank"

        def handle_body(self, body: Any) -> dict[str, Any]:
            query, docs, batch = _parse_rerank_request(body)
            started = time.perf_counter()
            scores = engine.score(query, docs, batch)
            return {
                "model": engine.model_id,
                "scores": scores,
                "ms": (time.perf_counter() - started) * 1000.0,
            }

    return Handler


def _exit_now(reason: str) -> None:
    """End the HTTP worker at once, also when stderr is gone.

    The log line goes straight to fd 2 with os.write. A print() can raise
    here: when the parent died, stderr is a broken pipe (BrokenPipeError),
    and in the SIGTERM handler a print() can interrupt another print() on
    stderr (RuntimeError: reentrant call). Before, that error skipped
    os._exit(0): a worker whose parent died stayed alive with its model in
    memory. os._exit(0) now always runs.
    """
    try:
        os.write(2, f"[mlx-asr] {reason}\n".encode())
    except OSError:
        pass
    finally:
        os._exit(0)


def _watch_stdin() -> None:
    """Exit when stdin closes: the parent process died or stopped the worker."""
    for _ in sys.stdin:
        pass
    _exit_now("stdin closed; shutting down")


def _serve_http(mode: str, port: int | None, load: Any, make_handler: Any, ready: Any) -> None:
    """Load the engine, bind 127.0.0.1:<port>, print one ready line, serve.
    Errors before ready print one error line and exit 1."""
    import signal
    from http.server import HTTPServer

    if port is None:
        _send({"type": "error", "error": f"--{mode} needs --port"})
        sys.exit(1)
    try:
        engine = load()
        httpd = HTTPServer(("127.0.0.1", port), make_handler(engine))
    except Exception as exc:
        _log(f"{mode} start error: {exc}")
        _send({"type": "error", "error": str(exc)})
        sys.exit(1)

    def _on_term(*_args: Any) -> None:
        _exit_now("SIGTERM; shutting down")

    signal.signal(signal.SIGTERM, _on_term)
    threading.Thread(target=_watch_stdin, daemon=True).start()
    _send({"type": "ready", "port": httpd.server_address[1], **ready(engine)})
    try:
        httpd.serve_forever()
    finally:
        httpd.server_close()


def _run_llm(model_id: str, port: int | None, context_tokens: int | None = None) -> None:
    _serve_http(
        "llm",
        port,
        lambda: _load_llm_engine(model_id, context_tokens),
        _make_llm_handler,
        lambda _engine: {"model": model_id, **_metal_info()},
    )


def _run_embed(model_id: str, revision: str | None, port: int | None) -> None:
    _serve_http(
        "embed",
        port,
        lambda: _load_embed_engine(model_id, revision),
        _make_embed_handler,
        lambda engine: {"model": model_id, "dims": engine.dims},
    )


def _run_rerank(model_id: str, revision: str | None, port: int | None) -> None:
    _serve_http(
        "rerank",
        port,
        lambda: _load_rerank_engine(model_id, revision),
        _make_rerank_handler,
        lambda _engine: {"model": model_id},
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--model",
        default="mlx-community/Qwen3-ASR-0.6B-5bit",
        help="Hugging Face model id for mlx_audio.stt.load()",
    )
    parser.add_argument("--host", default=None)
    parser.add_argument("--port", type=int, default=None)
    parser.add_argument("--preload", action="store_true")
    parser.add_argument("--download-model", action="store_true")
    parser.add_argument("--model-status", action="store_true")
    parser.add_argument(
        "--llm",
        action="store_true",
        help="serve an mlx-lm model over an OpenAI-style HTTP API on 127.0.0.1:--port",
    )
    parser.add_argument(
        "--embed",
        action="store_true",
        help="serve an embedding model over an OpenAI-style /v1/embeddings on 127.0.0.1:--port",
    )
    parser.add_argument(
        "--rerank",
        action="store_true",
        help="serve a reranker over /v1/rerank on 127.0.0.1:--port",
    )
    parser.add_argument("--revision", default=None, help="Hugging Face commit of --model (embed and rerank mode)")
    parser.add_argument(
        "--context-tokens",
        type=int,
        default=None,
        help="context window of --model (llm mode): refuse a request when prompt + max_tokens is more",
    )
    args = parser.parse_args()
    if args.context_tokens is not None and args.context_tokens < 1:
        parser.error("--context-tokens must be a positive integer")

    if args.llm:
        _run_llm(args.model, args.port, args.context_tokens)
        return

    if args.embed:
        _run_embed(args.model, args.revision, args.port)
        return

    if args.rerank:
        _run_rerank(args.model, args.revision, args.port)
        return

    if args.model_status:
        _model_status(args.model)
        return

    if args.download_model:
        _download_model(args.model)
        return

    try:
        import mlx_audio  # noqa: F401
    except ImportError:
        _log("mlx_audio is not installed - run: pip install mlx-audio")
        sys.exit(1)

    _load_model(args.model)
    _send({"type": "ready", "model": args.model})
    _serve()


if __name__ == "__main__":
    # The frozen worker starts multiprocessing helpers (for example the
    # resource tracker) by running its own binary with extra arguments.
    # freeze_support() must run before argparse so these helper processes
    # do their job and do not run main() again.
    multiprocessing.freeze_support()
    main()
