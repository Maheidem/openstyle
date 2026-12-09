import {
  parseMeetingSummaryContextBudget,
  parseMeetingSummaryInstructions,
  SETTINGS_KEYS,
} from "@openstyle/validations";
import {
  type ResolvedModels,
  resolveModels,
} from "../../../llm/model-profiles.js";
import { loadVocabularyTerms } from "../../../vocabulary.js";
import { hashVariantOf, inputHash, loadHashRows } from "../../input-hash.js";
import { speakerDisplayLabel } from "../../merge.js";
import { type MeetingRow, parseAttendees } from "../../store.js";
import { chunkForEnhance, estimateTokens } from "../chunking.js";
import type { WorkflowDeps } from "../context.js";
import { loadFolderMemory, mergeTerms } from "../folder-memory.js";
import {
  buildCorrectSystemPrompt,
  buildPromptContext,
  type FolderContextInput,
} from "../prompts.js";
import type { WorkflowStateType } from "../state.js";
import {
  CHUNK_TOKENS_MAX,
  CORRECT_ANSWER_FACTOR,
  CORRECT_ANSWER_FIXED,
  IDENTIFY_REASONING_MAX,
  type NodeStatus,
  type PreparedMeeting,
  type PreparedSegment,
  PrepareFailure,
  SAFETY_TOKENS,
} from "../types.js";
import { guardNode } from "../unit.js";

// Node `prepare` (specs/meeting-enhance-agentic.md 4.1). Code only, no LLM
// call. It loads the meeting once, builds every later input, and fixes the
// model of each LLM node for the run.

function readSettingFrom(deps: WorkflowDeps, key: string): string | undefined {
  try {
    const row = deps.db
      .prepare("SELECT value FROM settings WHERE key = ?")
      .get(key) as { value: string } | undefined;
    return row?.value;
  } catch {
    return undefined;
  }
}

/** P6: the chunk size from the correctChunk profile. */
function chunkSizeFor(
  contextWindow: number | null,
  systemTokens: number,
): number {
  if (contextWindow === null) return CHUNK_TOKENS_MAX;
  const fit = Math.floor(
    (contextWindow - systemTokens - SAFETY_TOKENS - CORRECT_ANSWER_FIXED) /
      (1 + CORRECT_ANSWER_FACTOR),
  );
  return Math.max(1, Math.min(CHUNK_TOKENS_MAX, fit));
}

export function makePrepareNode(deps: WorkflowDeps) {
  const guarded = guardNode<
    WorkflowStateType,
    { prepared: PreparedMeeting; models: ResolvedModels }
  >(
    deps,
    {
      id: "prepare",
      stepKey: () => "prepare",
      failed: null,
      outcome: () => ({ status: "ok" as NodeStatus, failure: null }),
    },
    async (state, ctx) => {
      const row = deps.db
        .prepare("SELECT * FROM meetings WHERE id = ?")
        .get(state.meetingId) as MeetingRow | undefined;
      if (!row) {
        throw new PrepareFailure("internal", "The meeting row is gone.");
      }

      // P1, P2: the loader and the hash read one database state, in one
      // synchronous block (P11).
      const merged = deps
        .loadTranscript(state.meetingId, row.audio_dir, deps.db)
        .filter((s) => Boolean(s.id) && s.text.trim().length > 0);
      const hash = inputHash(
        loadHashRows(deps.db, state.meetingId),
        hashVariantOf(state.stages),
      );
      ctx.setInputHash(hash);

      // P10: no segment left.
      if (merged.length === 0) {
        throw new PrepareFailure(
          "empty_input",
          "The transcript has no segments to process.",
        );
      }

      // P9: the model and profile of each LLM node, once.
      const models = await resolveModels({
        maxReasoningTokens: {
          correctChunk: 0,
          identifySpeakers: IDENTIFY_REASONING_MAX,
          summarize: 0,
          suggestTags: 0,
          suggestTitle: 0,
        },
        ...(deps.reasoningSteps ? { reasoningSteps: deps.reasoningSteps } : {}),
      });

      // The folder of a filed meeting adds a labeled block after the
      // meeting's own context (issue #230). Read on each run, so a renamed
      // folder reaches the next run. A meeting in a child folder also gets
      // the name and description of the parent folder (sub-folders).
      const folderRow = row.folder_id
        ? (deps.db
            .prepare(
              `SELECT f.name, f.description, p.name AS parent_name,
                      p.description AS parent_description
                 FROM meeting_folders f
                 LEFT JOIN meeting_folders p ON p.id = f.parent_id
                WHERE f.id = ?`,
            )
            .get(row.folder_id) as
            | {
                name: string;
                description: string | null;
                parent_name: string | null;
                parent_description: string | null;
              }
            | undefined)
        : undefined;
      const folder: FolderContextInput | null = folderRow
        ? {
            name: folderRow.name,
            description: folderRow.description,
            parent:
              folderRow.parent_name === null
                ? null
                : {
                    name: folderRow.parent_name,
                    description: folderRow.parent_description,
                  },
          }
        : null;

      // Project memory (issue #234): once, for a filed meeting, when the
      // setting is on (on by default; only "false" turns it off) and search
      // is on. Null means no memory, and the prompts are the same as before.
      const memoryOn =
        readSettingFrom(deps, SETTINGS_KEYS.meetingProjectMemory) !== "false";
      const folderMemory =
        memoryOn && row.folder_id
          ? await (deps.loadFolderMemory ?? loadFolderMemory)(deps.db, {
              meetingId: state.meetingId,
              folderId: row.folder_id,
              signal: ctx.signal,
            })
          : null;

      // Enhance gets names and terms of the folder only, never chunk text.
      const vocabTerms = folderMemory
        ? mergeTerms(loadVocabularyTerms(), folderMemory.terms)
        : loadVocabularyTerms();
      const language = row.language ?? null;

      const segments: PreparedSegment[] = merged.map((s) => ({
        id: s.id as string,
        speaker: s.speaker,
        startMs: s.startMs,
        speakerLabel:
          s.speaker === "Them" && s.speakerLabel ? s.speakerLabel : null,
        displayLabel: speakerDisplayLabel(s, "Them"),
        text: s.text,
        enhancedText: s.enhancedText ?? null,
        speakerName: s.speakerName ?? null,
      }));

      // P7: label sets from the structured label, not display text.
      const all: string[] = [];
      const confirmed = new Set<string>();
      for (const s of merged) {
        if (s.speaker !== "Them" || !s.speakerLabel) continue;
        if (!all.includes(s.speakerLabel)) all.push(s.speakerLabel);
        if (s.speakerName) confirmed.add(s.speakerLabel);
      }
      const labels = {
        all,
        confirmed: all.filter((l) => confirmed.has(l)),
        toIdentify: all.filter((l) => !confirmed.has(l)),
      };

      // P5, P6: whole segments, no overlap.
      const systemTokens = estimateTokens(
        buildCorrectSystemPrompt({ language, vocabTerms }),
      );
      const chunkTokens = chunkSizeFor(
        models.correctChunk.contextWindow,
        systemTokens,
      );
      const chunks = chunkForEnhance(
        segments.map((s) => ({
          id: s.id,
          speaker: s.displayLabel,
          text: s.text,
          ...(s.speakerLabel ? { speakerLabel: s.speakerLabel } : {}),
        })),
        chunkTokens,
      ).map((chunk) => chunk.map((s) => s.id));
      ctx.progress.setPlan(chunks.length, state.stages);

      const ownerName =
        readSettingFrom(deps, SETTINGS_KEYS.ownerName)?.trim() || null;
      const folderRegularNames: string[] = row.folder_id
        ? (
            deps.db
              .prepare(
                `SELECT ms.display_name, COUNT(*) AS freq
                 FROM meeting_speakers ms
                 JOIN meetings m ON m.id = ms.meeting_id
                 WHERE m.folder_id = ? AND m.id != ?
                   AND ms.display_name IS NOT NULL AND trim(ms.display_name) != ''
                   AND ms.confirmed_at IS NOT NULL
                 GROUP BY lower(trim(ms.display_name))
                 ORDER BY freq DESC
                 LIMIT 15`,
              )
              .all(row.folder_id, state.meetingId) as unknown as {
              display_name: string;
            }[]
          ).map((r) => r.display_name)
        : [];

      const prepared: PreparedMeeting = {
        meetingId: state.meetingId,
        language,
        title: row.title,
        context: row.context,
        contextWithFolder: buildPromptContext(row.context, folder),
        vocabTerms,
        // P8: names only, never emails.
        attendeeNames: parseAttendees(row)
          .map((a) => a.name)
          .filter((n) => n.trim().length > 0),
        ownerName,
        folderRegularNames,
        segments,
        chunks,
        labels,
        chunkTokens,
        summary: {
          instructions: parseMeetingSummaryInstructions(
            readSettingFrom(deps, "meeting_summary_instructions"),
          ),
          contextBudget: parseMeetingSummaryContextBudget(
            readSettingFrom(deps, "meeting_summary_context_budget"),
          ),
        },
        inputHash: hash,
        ...(folderMemory ? { folderMemory } : {}),
      };
      return { prepared, models };
    },
  );
  return guarded;
}
