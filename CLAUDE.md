# CLAUDE.md

This project keeps its agent instructions in [`AGENTS.md`](AGENTS.md).

Please read [`AGENTS.md`](AGENTS.md) for project context, including long-term
knowledge ([`.lore.md`](.lore.md)) and the internal engineering specs & audits
in [`specs/`](specs/).

## New gold data set: PT-BR voice commands (added 2026-11-24, from homelab-management)

Marcos made this set himself. He listened to each clip and wrote the correct text. It is human-validated gold, not machine text. Choose a better name and a place in the eval tooling when you use it.

- Path: `~/.openstyle-eval/gold-ha-voice/v1/` (private, mode 700, outside the repo like the other gold sets).
- `refs.jsonl`: one record per clip: `id`, `file`, `set` (`ha` or `neg`), `duration_s`, `sha256`, `text` (the human text), `status` (`ok` or `nospeech`), `corrected_at`, plus the HA live text and an M3 Max Qwen3-ASR draft for comparison.
- `audio/`: 150 WAV files, 16 kHz mono. 138 are Home Assistant voice commands (1.7–15 s, mostly PT-BR; some clips hold English speech). 12 are no-speech checks: 8 quiet 3 s windows cut from HA clips and PT-BR meeting audio, plus digital silence, pink noise, brown noise and a 60 Hz hum.
- Counts: 125 HA clips with text; 11 HA clips marked "no speech" and 2 saved as "ok" with empty text (so 13 HA clips have no speech); all 12 checks marked "no speech".
- `source/`: the raw HA audio (`raw_keep/*.wav`, `audio/*.opus`), the HA run log `assist-2026-11.jsonl`, and the export of the correction store.
- `SHA256SUMS`: check with `cd ~/.openstyle-eval/gold-ha-voice/v1 && shasum -a 256 -c SHA256SUMS` (492 lines OK).
- Copies (all checked 2026-11-24): server2 `/mnt/sda1/dados/datasets/gold-ha-voice/v1` (nas), server2 `/mnt/sdb1/backups/datasets/gold-ha-voice/v1` (das), Nextcloud `Documents/Datasets/gold-ha-voice/v1`.
- Scorer that already uses it: `~/Documents/dev/management/homelab-management/scripts/stt-lab.py score --set ha`.