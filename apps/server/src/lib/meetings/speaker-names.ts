/**
 * Meeting speaker naming — resolution pass (specs/meeting-speaker-naming.md
 * §4). Turns the `meeting_speakers` name/merge mapping into effective
 * `speakerLabel`/`speakerName` values on an already-built `MergedSegment[]`.
 *
 * Runs strictly *after* `mergeTranscript` (merge.ts) returns, as a
 * post-process pass — `mergeTranscript` itself stays pure, so every existing
 * `meeting-merge.test.ts` assertion about its own contract (drift,
 * hallucination filter, repeat collapse, dedup) is untouched by this
 * feature.
 */

import type { DatabaseSync } from "node:sqlite";
import { withTransaction } from "../db.js";
import type { MergedSegment } from "./merge.js";
import { enrollSpeakerVoiceprint } from "./speaker-auto-id.js";

export interface SpeakerMapRow {
  speakerLabel: string;
  displayName: string | null;
  mergedInto: string | null;
}

/**
 * Mutates `segments` in place: for each system-channel segment with a
 * speaker_label, resolves any merge (one hop — merged_into targets are
 * never themselves merged, §3.2) to an effective label, and — only when
 * that effective label has a confirmed display_name — attaches it as
 * `speakerName`. `suggested_name` is never read here: suggestions are
 * dialog-only data (ground rule #1), never fed into rendering.
 *
 * The merge target does NOT need its own `meeting_speakers` row to be a
 * valid target — §3.1's rows are lazy, and the common real case is exactly
 * "merge a singleton into a speaker nobody has named or suggested yet."
 * Resolving against `row.mergedInto` (a label string) rather than against
 * `byLabel.get(row.mergedInto)` (a row that may not exist) is what makes
 * that case work: a missing row means "this label exists, unnamed," never
 * "this merge doesn't apply."
 */
export function resolveSpeakerNames(
  segments: MergedSegment[],
  rows: SpeakerMapRow[],
): void {
  const byLabel = new Map(rows.map((r) => [r.speakerLabel, r]));
  for (const seg of segments) {
    if (seg.speaker !== "Them" || !seg.speakerLabel) continue;
    const row = byLabel.get(seg.speakerLabel);
    const effectiveLabel = row?.mergedInto ?? seg.speakerLabel;
    seg.speakerLabel = effectiveLabel; // collapses merged clusters to one
    // visible label, even when neither side has ever been named
    const name = byLabel.get(effectiveLabel)?.displayName;
    if (name) seg.speakerName = name;
  }
}

export type SpeakerPatchResult =
  | { ok: true }
  | { ok: false; status: 400 | 404; error: string };

/**
 * Partially update one speaker's confirmed display name and/or merge target
 * within a meeting, enforcing 1-hop merge depth and cascading existing merges.
 */
export function patchMeetingSpeaker(
  db: DatabaseSync,
  meetingId: string,
  label: string,
  patch: { displayName?: string | null; mergedInto?: string | null },
  now = Date.now(),
): SpeakerPatchResult {
  const { displayName, mergedInto } = patch;
  const meeting = db
    .prepare("SELECT id FROM meetings WHERE id = ?")
    .get(meetingId);
  if (!meeting) return { ok: false, status: 404, error: "Not found" };

  const realLabels = new Set(
    (
      db
        .prepare(
          `SELECT DISTINCT speaker_label FROM meeting_segments
           WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL`,
        )
        .all(meetingId) as unknown as { speaker_label: string }[]
    ).map((r) => r.speaker_label),
  );
  if (!realLabels.has(label)) {
    return { ok: false, status: 404, error: "Unknown speaker label" };
  }

  const existing = db
    .prepare(
      "SELECT display_name, merged_into FROM meeting_speakers WHERE meeting_id = ? AND speaker_label = ?",
    )
    .get(meetingId, label) as
    | { display_name: string | null; merged_into: string | null }
    | undefined;

  let newDisplayName = existing?.display_name ?? null;
  if (displayName !== undefined) newDisplayName = displayName;

  let newMergedInto = existing?.merged_into ?? null;
  let cascadeTarget: string | null = null;
  if (mergedInto !== undefined) {
    if (mergedInto === null) {
      // Explicit unmerge: clear this row's own outgoing edge. No
      // cascade needed — nothing pointed at this row changes.
      newMergedInto = null;
    } else {
      if (mergedInto === label) {
        return {
          ok: false,
          status: 400,
          error: "A speaker cannot merge into itself",
        };
      }
      if (!realLabels.has(mergedInto)) {
        return { ok: false, status: 404, error: "Unknown merge target" };
      }
      // Merge depth is always <= 1 hop (§3.2): resolve through the
      // target's own root when it's already merged, rather than
      // rejecting a deeper request — the end state ("this label's
      // segments render under the root's identity") is what the user
      // meant either way.
      const targetRow = db
        .prepare(
          "SELECT merged_into FROM meeting_speakers WHERE meeting_id = ? AND speaker_label = ?",
        )
        .get(meetingId, mergedInto) as
        | { merged_into: string | null }
        | undefined;
      const resolved = targetRow?.merged_into ?? mergedInto;
      // The target can already point back at this label (2 into 1, then
      // 1 into 2). That resolves to a self-merge, so reject it.
      if (resolved === label) {
        return {
          ok: false,
          status: 400,
          error: "A speaker cannot merge into itself",
        };
      }
      newMergedInto = resolved;
      cascadeTarget = resolved;
    }
  }

  withTransaction(db, () => {
    if (cascadeTarget) {
      // Any row currently pointing merged_into = label (this label had
      // other labels already merged into it) cascades to point at the
      // new resolved target directly, in the same transaction — keeps
      // "no chain longer than one hop" true for the whole table. This
      // is a user-driven state change (the cascaded rows' effective
      // identity just moved), so it counts toward `confirmed_at` too.
      db.prepare(
        "UPDATE meeting_speakers SET merged_into = ?, updated_at = ?, confirmed_at = ? WHERE meeting_id = ? AND merged_into = ?",
      ).run(cascadeTarget, now, now, meetingId, label);
    }
    // `confirmed_at` is set unconditionally here: reaching this line
    // means the request supplied `displayName` and/or `mergedInto` (the
    // 400-on-empty-body check above already rejected a body with
    // neither), i.e. a human explicitly confirmed a name or a merge —
    // exactly the "confirmed change" `latestSpeakerUpdate` (§9.2) must
    // track, as opposed to Enhance's suggestion-only upsert
    // (the Enhance workflow), which never touches this column.
    db.prepare(
      `INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, merged_into, auto_assigned, auto_source, auto_confidence, updated_at, confirmed_at)
       VALUES (?, ?, ?, ?, 0, NULL, NULL, ?, ?)
       ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET
         display_name = excluded.display_name,
         merged_into = excluded.merged_into,
         auto_assigned = 0,
         auto_source = NULL,
         auto_confidence = NULL,
         updated_at = excluded.updated_at,
         confirmed_at = excluded.confirmed_at`,
    ).run(meetingId, label, newDisplayName, newMergedInto, now, now);
    // The user names the speakers again: the "names not kept" note of
    // the last re-transcribe has done its job.
    db.prepare(
      "UPDATE meetings SET speaker_names_lost = NULL WHERE id = ?",
    ).run(meetingId);
  });

  // Enroll or update the person's cross-meeting voiceprint when the user
  // confirms a display name on an unmerged speaker. Fail-closed: never fail
  // the user's rename if voiceprint enrollment hits an error.
  if (newDisplayName && !newMergedInto) {
    try {
      enrollSpeakerVoiceprint(db, meetingId, label, newDisplayName, now);
    } catch {
      // Ignore enrollment errors; the confirmed name is already saved.
    }
  }

  return { ok: true };
}
