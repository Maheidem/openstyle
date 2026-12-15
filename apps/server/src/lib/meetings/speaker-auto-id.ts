/**
 * Automatic speaker identification — Layers 1 & 2
 * (specs/auto-speaker-identification.md):
 *
 * - Layer 1 (Voiceprints): matches 256-dim FluidAudio speaker embeddings
 *   against cross-meeting voiceprints enrolled on user confirmation, using
 *   cosine similarity + bounded calendar/folder boosts + optimal 1-to-1
 *   Hungarian assignment.
 * - Layer 2 (Calendar 1-on-1): deterministically names the sole `Them` label
 *   when a linked calendar event has exactly one non-owner attendee.
 *
 * Human-confirmed rows (`confirmed_at IS NOT NULL`) are never overwritten.
 */

import { randomUUID } from "node:crypto";
import { existsSync } from "node:fs";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { createAppLogger } from "@openstyle/utils";
import { SETTINGS_KEYS } from "@openstyle/validations";
import { withTransaction } from "../db.js";
import { isGenericRoleLabel, normalizeName } from "./speaker-labels.js";
import { parseAttendees } from "./store.js";

export { isGenericRoleLabel, normalizeName };

const log = createAppLogger("speaker-auto-id");

/** Minimum speech duration (ms) for a cluster to enroll or update a voiceprint. */
export const MIN_ENROLL_SPEECH_MS = 10_000;

/** Minimum speech duration (ms) for a cluster to be matched (suggest) against voiceprints. */
export const MIN_MATCH_SPEECH_MS = 8_000;

/** Minimum speech duration (ms) for a cluster to be auto-applied without human review. */
export const MIN_AUTO_SPEECH_MS = 15_000;

/** Raw cosine similarity threshold for auto-applying a voiceprint match. */
export const VOICEPRINT_AUTO_RAW_THRESHOLD = 0.74;

/** Boosted score threshold for auto-applying a voiceprint match. */
export const VOICEPRINT_AUTO_BOOSTED_THRESHOLD = 0.76;

/** Minimum margin over the 2nd-best candidate for auto-applying. */
export const VOICEPRINT_AUTO_MARGIN = 0.08;

/** Raw cosine similarity threshold for saving a voiceprint suggestion. */
export const VOICEPRINT_SUGGEST_THRESHOLD = 0.58;

/**
 * Anti-contamination guard: when updating an already-established voiceprint
 * (>= OUTLIER_GUARD_MIN_SPEECH_MS), skip blending a newly confirmed sample
 * whose cosine similarity falls below this threshold so two different voices
 * (e.g. accidental mis-confirmation) cannot poison a clean voiceprint.
 */
export const MIN_ENROLL_COHERENCE_COSINE = 0.5;
const OUTLIER_GUARD_MIN_SPEECH_MS = 30_000;

/** Bounded contextual boosts added on top of raw cosine similarity. */
export const CALENDAR_ATTENDEE_BOOST = 0.05;
export const FOLDER_REGULAR_BOOST = 0.03;

/** Maximum weight given to one meeting's sample when updating a voiceprint. */
const MAX_SAMPLE_WEIGHT_MS = 120_000;

/**
 * Layer 2 (calendar 1-on-1) guards:
 * - Refuse to auto-assign the sole attendee if their enrolled voiceprint
 *   strongly disagrees with the cluster audio (< 0.45 cosine).
 * - Allow a dominant-cluster 1-on-1 when one cluster carries >= 90% of system
 *   speech and every other cluster is tiny (< 30 s and < 5% share).
 */
export const CALENDAR_1ON1_VOICE_CONTRADICTION_COSINE = 0.45;
export const CALENDAR_1ON1_DOMINANT_MIN_SHARE = 0.9;
export const CALENDAR_1ON1_SECONDARY_MAX_MS = 30_000;
export const CALENDAR_1ON1_SECONDARY_MAX_SHARE = 0.05;

const INTERVIEW_TITLE_RE =
  /\b(interview|entrevista|screening|candidate|candidato|candidata|technical\s+test|live\s+coding|coding\s+challenge)\b/i;

export type AutoSpeakerSource = "voiceprint" | "calendar_1on1";

// ---------------------------------------------------------------------------
// Pure vector math & encoding
// ---------------------------------------------------------------------------

export function parseAliases(raw: string | null | undefined): string[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const seen = new Set<string>();
    const out: string[] = [];
    for (const item of parsed) {
      if (typeof item !== "string") continue;
      const trimmed = item.trim();
      const norm = normalizeName(trimmed);
      if (!norm || seen.has(norm)) continue;
      seen.add(norm);
      out.push(trimmed);
    }
    return out;
  } catch {
    return [];
  }
}

export function cleanAliases(
  aliases: readonly string[],
  excludeDisplayName?: string,
): string[] {
  const excludeNorm = excludeDisplayName
    ? normalizeName(excludeDisplayName)
    : "";
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of aliases) {
    const trimmed = item.trim();
    const norm = normalizeName(trimmed);
    if (!norm || norm === excludeNorm || seen.has(norm)) continue;
    seen.add(norm);
    out.push(trimmed);
  }
  return out;
}

export function normalizeEmbedding(
  vec: readonly number[],
): Float32Array | null {
  if (vec.length === 0) return null;
  let normSq = 0;
  const out = new Float32Array(vec.length);
  for (let i = 0; i < vec.length; i += 1) {
    const v = vec[i];
    if (!Number.isFinite(v)) return null;
    out[i] = v;
    normSq += v * v;
  }
  const norm = Math.sqrt(normSq);
  if (norm <= 1e-8) return null;
  const inv = 1 / norm;
  for (let i = 0; i < out.length; i += 1) out[i] *= inv;
  return out;
}

export function encodeEmbedding(vec: Float32Array): Uint8Array {
  return new Uint8Array(vec.buffer, vec.byteOffset, vec.byteLength);
}

export function decodeEmbedding(blob: Uint8Array): Float32Array | null {
  if (blob.byteLength === 0 || blob.byteLength % 4 !== 0) return null;
  const copy = new Uint8Array(blob.byteLength);
  copy.set(blob);
  const floats = new Float32Array(copy.buffer);
  for (let i = 0; i < floats.length; i += 1) {
    if (!Number.isFinite(floats[i])) return null;
  }
  return floats;
}

export function cosineSimilarity(a: Float32Array, b: Float32Array): number {
  if (a.length === 0 || a.length !== b.length) return -1;
  let dot = 0;
  let na = 0;
  let nb = 0;
  for (let i = 0; i < a.length; i += 1) {
    dot += a[i] * b[i];
    na += a[i] * a[i];
    nb += b[i] * b[i];
  }
  const denom = Math.sqrt(na) * Math.sqrt(nb);
  if (denom <= 1e-8) return -1;
  return Math.max(-1, Math.min(1, dot / denom));
}

/**
 * Merge an incoming L2-normalized embedding into an existing centroid using
 * bounded speech-duration weights, then L2-renormalize.
 */
export function mergeEmbeddings(
  existing: Float32Array,
  existingWeight: number,
  incoming: Float32Array,
  incomingWeight: number,
): Float32Array | null {
  if (existing.length !== incoming.length || existing.length === 0) return null;
  const w1 = Math.max(1, existingWeight);
  const w2 = Math.max(1, Math.min(MAX_SAMPLE_WEIGHT_MS, incomingWeight));
  const combined = new Array<number>(existing.length);
  for (let i = 0; i < existing.length; i += 1) {
    combined[i] = existing[i] * w1 + incoming[i] * w2;
  }
  return normalizeEmbedding(combined);
}

// ---------------------------------------------------------------------------
// Optimal 1-to-1 rectangular max-score assignment (Hungarian algorithm)
// ---------------------------------------------------------------------------

/**
 * Given a `rows × cols` matrix of scores, returns an array of length `rows`
 * where `result[r]` is the assigned column index (0..cols-1) or `-1` if
 * unassigned. Maximizes the total score across a 1-to-1 matching.
 */
export function hungarianMaxAssignment(
  scores: readonly (readonly number[])[],
): number[] {
  const rows = scores.length;
  if (rows === 0) return [];
  const cols = scores[0]?.length ?? 0;
  if (cols === 0) return new Array(rows).fill(-1);

  const n = Math.max(rows, cols);
  let maxScore = 0;
  for (let r = 0; r < rows; r += 1) {
    for (let c = 0; c < cols; c += 1) {
      const s = scores[r][c];
      if (Number.isFinite(s) && s > maxScore) maxScore = s;
    }
  }
  // Convert maximization to non-negative minimization on an n×n square matrix.
  // Dummy rows/cols get cost = maxScore (equivalent to score 0).
  const cost: number[][] = Array.from({ length: n }, (_, r) =>
    Array.from({ length: n }, (_, c) => {
      if (r >= rows || c >= cols) return maxScore;
      const s = scores[r][c];
      return Number.isFinite(s) ? maxScore - s : maxScore + 1e6;
    }),
  );

  // Classic O(n^3) Kuhn-Munkres (1-indexed potentials u, v, matching p, way).
  const u = new Float64Array(n + 1);
  const v = new Float64Array(n + 1);
  const p = new Int32Array(n + 1);
  const way = new Int32Array(n + 1);

  for (let i = 1; i <= n; i += 1) {
    p[0] = i;
    let j0 = 0;
    const minv = new Float64Array(n + 1).fill(Number.POSITIVE_INFINITY);
    const used = new Uint8Array(n + 1);
    do {
      used[j0] = 1;
      const i0 = p[j0];
      let delta = Number.POSITIVE_INFINITY;
      let j1 = 0;
      for (let j = 1; j <= n; j += 1) {
        if (used[j]) continue;
        const cur = cost[i0 - 1][j - 1] - u[i0] - v[j];
        if (cur < minv[j]) {
          minv[j] = cur;
          way[j] = j0;
        }
        if (minv[j] < delta) {
          delta = minv[j];
          j1 = j;
        }
      }
      for (let j = 0; j <= n; j += 1) {
        if (used[j]) {
          u[p[j]] += delta;
          v[j] -= delta;
        } else {
          minv[j] -= delta;
        }
      }
      j0 = j1;
    } while (p[j0] !== 0);
    do {
      const j1 = way[j0];
      p[j0] = p[j1];
      j0 = j1;
    } while (j0 !== 0);
  }

  const assign = new Array<number>(rows).fill(-1);
  for (let j = 1; j <= n; j += 1) {
    const r = p[j] - 1;
    const c = j - 1;
    if (r >= 0 && r < rows && c < cols) {
      assign[r] = c;
    }
  }
  return assign;
}

// ---------------------------------------------------------------------------
// Pure Layer 1 (Voiceprints) & Layer 2 (Calendar 1-on-1) matching
// ---------------------------------------------------------------------------

export interface ClusterEmbeddingInput {
  label: string;
  embedding: Float32Array;
  speechMs: number;
}

export interface VoiceprintEntry {
  id: string;
  displayName: string;
  nameNorm: string;
  aliases?: string[];
  isOwner?: boolean;
  embedding: Float32Array;
  sampleCount: number;
  totalSpeechMs: number;
}

export interface VoiceprintMatchDecision {
  label: string;
  displayName: string;
  rawCosine: number;
  boostedScore: number;
  margin: number;
  decision: "auto" | "suggest";
}

function namesMatchPerson(a: string, b: string): boolean {
  const na = normalizeName(a);
  const nb = normalizeName(b);
  if (!na || !nb) return false;
  if (na === nb) return true;
  // Match first-name-only voiceprint against full calendar name (or vice versa)
  // only when the single-word name has >= 3 characters.
  const aParts = na.split(" ");
  const bParts = nb.split(" ");
  if (aParts.length === 1 && aParts[0].length >= 3 && bParts[0] === aParts[0]) {
    return true;
  }
  if (bParts.length === 1 && bParts[0].length >= 3 && aParts[0] === bParts[0]) {
    return true;
  }
  return false;
}

function voiceprintMatchesName(
  vp: Pick<VoiceprintEntry, "displayName" | "aliases">,
  candidate: string,
): boolean {
  if (namesMatchPerson(vp.displayName, candidate)) return true;
  if (vp.aliases) {
    for (const alias of vp.aliases) {
      if (namesMatchPerson(alias, candidate)) return true;
    }
  }
  return false;
}

export interface OwnerIdentity {
  voiceprintId: string | null;
  displayName: string | null;
  aliases: string[];
  allNames: string[];
}

export function getOwnerIdentity(db: DatabaseSync): OwnerIdentity {
  const ownerVp = db
    .prepare(
      `SELECT id, display_name, aliases_json
       FROM speaker_voiceprints
       WHERE is_owner = 1
       LIMIT 1`,
    )
    .get() as
    | { id: string; display_name: string; aliases_json: string }
    | undefined;

  const settingRow = db
    .prepare("SELECT value FROM settings WHERE key = ?")
    .get(SETTINGS_KEYS.ownerName) as { value: string } | undefined;
  const settingName = settingRow?.value?.trim() || null;

  if (ownerVp) {
    const aliases = parseAliases(ownerVp.aliases_json);
    const allNames = cleanAliases([
      ownerVp.display_name,
      ...aliases,
      ...(settingName ? [settingName] : []),
    ]);
    return {
      voiceprintId: ownerVp.id,
      displayName: ownerVp.display_name,
      aliases,
      allNames,
    };
  }

  // Fallback: match owner_name setting against existing voiceprint if any.
  if (settingName) {
    const norm = normalizeName(settingName);
    const matched = db
      .prepare(
        `SELECT id, display_name, aliases_json FROM speaker_voiceprints WHERE name_norm = ?`,
      )
      .get(norm) as
      | { id: string; display_name: string; aliases_json: string }
      | undefined;
    if (matched) {
      const aliases = parseAliases(matched.aliases_json);
      return {
        voiceprintId: matched.id,
        displayName: matched.display_name,
        aliases,
        allNames: cleanAliases([matched.display_name, ...aliases, settingName]),
      };
    }
    return {
      voiceprintId: null,
      displayName: settingName,
      aliases: [],
      allNames: [settingName],
    };
  }

  return { voiceprintId: null, displayName: null, aliases: [], allNames: [] };
}

export function setOwnerVoiceprint(
  db: DatabaseSync,
  id: string,
  isOwner = true,
): boolean {
  const vp = db
    .prepare(`SELECT id, display_name FROM speaker_voiceprints WHERE id = ?`)
    .get(id) as { id: string; display_name: string } | undefined;
  if (!vp) return false;

  withTransaction(db, () => {
    if (isOwner) {
      db.prepare(
        `UPDATE speaker_voiceprints SET is_owner = 0 WHERE is_owner != 0`,
      ).run();
      db.prepare(
        `UPDATE speaker_voiceprints SET is_owner = 1 WHERE id = ?`,
      ).run(id);
      const cur = db
        .prepare("SELECT value FROM settings WHERE key = ?")
        .get(SETTINGS_KEYS.ownerName) as { value: string } | undefined;
      if (!cur?.value?.trim()) {
        db.prepare(
          `INSERT INTO settings (key, value) VALUES (?, ?)
           ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
        ).run(SETTINGS_KEYS.ownerName, vp.display_name);
      }
    } else {
      db.prepare(
        `UPDATE speaker_voiceprints SET is_owner = 0 WHERE id = ?`,
      ).run(id);
    }
  });
  return true;
}

export function matchVoiceprints(input: {
  clusters: readonly ClusterEmbeddingInput[];
  voiceprints: readonly VoiceprintEntry[];
  attendeeNames: readonly string[];
  folderRegularNames: readonly string[];
  ownerName?: string | null;
  ownerNames?: readonly string[];
  includeOwner?: boolean;
  /** Rejected `${speakerLabel}\0${voiceprintId}` tuples that must never match. */
  rejectedPairs?: ReadonlySet<string>;
}): VoiceprintMatchDecision[] {
  const eligibleClusters = input.clusters.filter(
    (c) => c.speechMs >= MIN_MATCH_SPEECH_MS && c.embedding.length > 0,
  );
  const allOwnerNames = [
    ...(input.ownerName ? [input.ownerName] : []),
    ...(input.ownerNames ?? []),
  ]
    .map((n) => n.trim())
    .filter(Boolean);
  const eligibleVoiceprints = input.voiceprints.filter((vp) => {
    if (vp.embedding.length === 0 || vp.sampleCount <= 0) return false;
    if (isGenericRoleLabel(vp.displayName)) return false;
    if (
      !input.includeOwner &&
      (vp.isOwner || allOwnerNames.some((on) => voiceprintMatchesName(vp, on)))
    ) {
      return false;
    }
    return true;
  });
  if (eligibleClusters.length === 0 || eligibleVoiceprints.length === 0) {
    return [];
  }

  const rawMatrix: number[][] = [];
  const boostedMatrix: number[][] = [];
  for (const cluster of eligibleClusters) {
    const rawRow: number[] = [];
    const boostRow: number[] = [];
    for (const vp of eligibleVoiceprints) {
      if (input.rejectedPairs?.has(`${cluster.label}\0${vp.id}`)) {
        rawRow.push(-1);
        boostRow.push(-1);
        continue;
      }
      const raw = cosineSimilarity(cluster.embedding, vp.embedding);
      let boost = 0;
      if (input.attendeeNames.some((n) => voiceprintMatchesName(vp, n))) {
        boost += CALENDAR_ATTENDEE_BOOST;
      }
      if (input.folderRegularNames.some((n) => voiceprintMatchesName(vp, n))) {
        boost += FOLDER_REGULAR_BOOST;
      }
      rawRow.push(raw);
      // Only let positive scores compete in Hungarian assignment.
      boostRow.push(raw >= VOICEPRINT_SUGGEST_THRESHOLD ? raw + boost : -1);
    }
    rawMatrix.push(rawRow);
    boostedMatrix.push(boostRow);
  }

  const assignedCols = hungarianMaxAssignment(boostedMatrix);
  const decisions: VoiceprintMatchDecision[] = [];

  for (let r = 0; r < eligibleClusters.length; r += 1) {
    const col = assignedCols[r];
    if (col < 0) continue;
    const raw = rawMatrix[r][col];
    const boosted = boostedMatrix[r][col];
    if (raw < VOICEPRINT_SUGGEST_THRESHOLD) continue;

    // Margin against the strongest alternative voiceprint for this cluster.
    let secondBest = -1;
    for (let c = 0; c < eligibleVoiceprints.length; c += 1) {
      if (c === col) continue;
      const alt =
        boostedMatrix[r][c] > -1 ? boostedMatrix[r][c] : rawMatrix[r][c];
      if (alt > secondBest) secondBest = alt;
    }
    const margin = secondBest <= -1 ? 1 : boosted - secondBest;
    const isAuto =
      eligibleClusters[r].speechMs >= MIN_AUTO_SPEECH_MS &&
      raw >= VOICEPRINT_AUTO_RAW_THRESHOLD &&
      boosted >= VOICEPRINT_AUTO_BOOSTED_THRESHOLD &&
      margin >= VOICEPRINT_AUTO_MARGIN;

    decisions.push({
      label: eligibleClusters[r].label,
      displayName: eligibleVoiceprints[col].displayName,
      rawCosine: raw,
      boostedScore: boosted,
      margin,
      decision: isAuto ? "auto" : "suggest",
    });
  }

  return decisions;
}

function stripDiacritics(s: string): string {
  return s.normalize("NFD").replace(/\p{Diacritic}/gu, "");
}

function personNameTokens(raw: string): string[] {
  const trimmed = raw.trim();
  const base = trimmed.includes("@") ? trimmed.split("@")[0] : trimmed;
  return stripDiacritics(normalizeName(base))
    .split(/[^a-z0-9]+/)
    .filter((tok) => tok.length >= 3);
}

function titleMentionsPerson(title: string, person: string): boolean {
  const titleWords = new Set(
    stripDiacritics(normalizeName(title))
      .split(/[^a-z0-9]+/)
      .filter((tok) => tok.length >= 3),
  );
  if (titleWords.size === 0) return false;
  return personNameTokens(person).some((tok) => titleWords.has(tok));
}

function selectCalendarOneOnOneLabel(
  allThemLabels: readonly string[],
  clusterSpeechMs?: ReadonlyMap<string, number>,
): string | null {
  if (allThemLabels.length === 1) return allThemLabels[0];
  if (allThemLabels.length < 2 || !clusterSpeechMs) return null;

  let totalMs = 0;
  let dominantLabel: string | null = null;
  let dominantMs = -1;
  const durations: number[] = [];

  for (const label of allThemLabels) {
    const ms = clusterSpeechMs.get(label);
    if (ms === undefined || !Number.isFinite(ms) || ms < 0) return null;
    totalMs += ms;
    durations.push(ms);
    if (ms > dominantMs) {
      dominantMs = ms;
      dominantLabel = label;
    }
  }
  if (!dominantLabel || totalMs <= 0 || dominantMs < MIN_MATCH_SPEECH_MS) {
    return null;
  }
  if (dominantMs / totalMs < CALENDAR_1ON1_DOMINANT_MIN_SHARE) return null;

  let skippedDominant = false;
  for (const ms of durations) {
    if (!skippedDominant && ms === dominantMs) {
      skippedDominant = true;
      continue;
    }
    if (
      ms >= CALENDAR_1ON1_SECONDARY_MAX_MS ||
      ms / totalMs >= CALENDAR_1ON1_SECONDARY_MAX_SHARE
    ) {
      return null;
    }
  }
  return dominantLabel;
}

/**
 * Layer 2: deterministic 1-on-1 calendar match.
 * Returns the single non-owner attendee name when there is 1 distinct `Them`
 * cluster (or 1 dominant >=90% cluster with tiny <30s/<5% residual bleed) and
 * exactly 1 non-owner calendar attendee — guarded against interview invites
 * where the sole calendar attendee is often the recruiter, and against strong
 * voiceprint contradictions.
 */
export function matchCalendarOneOnOne(input: {
  allThemLabels: readonly string[];
  attendeeNames: readonly string[];
  ownerName?: string | null;
  ownerNames?: readonly string[];
  meetingTitle?: string | null;
  clusterSpeechMs?: ReadonlyMap<string, number>;
  clusterEmbeddings?: ReadonlyMap<string, Float32Array>;
  voiceprints?: readonly VoiceprintEntry[];
}): { label: string; displayName: string } | null {
  const targetLabel = selectCalendarOneOnOneLabel(
    input.allThemLabels,
    input.clusterSpeechMs,
  );
  if (!targetLabel) return null;

  const allOwnerNames = [
    ...(input.ownerName ? [input.ownerName] : []),
    ...(input.ownerNames ?? []),
  ]
    .map((n) => n.trim())
    .filter(Boolean);

  const seen = new Set<string>();
  const others: string[] = [];
  for (const raw of input.attendeeNames) {
    const trimmed = raw.trim();
    const norm = normalizeName(trimmed);
    if (!norm || seen.has(norm)) continue;
    if (allOwnerNames.some((on) => namesMatchPerson(trimmed, on))) continue;
    seen.add(norm);
    others.push(trimmed);
  }
  if (others.length !== 1) return null;
  const candidate = others[0];

  // Interview/screening invites frequently list only the internal recruiter as
  // organizer/attendee while the external interviewee speaks on the system track.
  if (
    input.meetingTitle &&
    INTERVIEW_TITLE_RE.test(input.meetingTitle) &&
    !titleMentionsPerson(input.meetingTitle, candidate)
  ) {
    return null;
  }

  // If the sole attendee already has an enrolled voiceprint and the cluster
  // audio strongly contradicts it, do not stamp the wrong person.
  const clusterVec = input.clusterEmbeddings?.get(targetLabel);
  if (clusterVec && clusterVec.length > 0 && input.voiceprints?.length) {
    const matchingVps = input.voiceprints.filter(
      (vp) =>
        vp.sampleCount > 0 &&
        vp.embedding.length > 0 &&
        !isGenericRoleLabel(vp.displayName) &&
        voiceprintMatchesName(vp, candidate),
    );
    if (matchingVps.length > 0) {
      const bestSim = Math.max(
        ...matchingVps.map((vp) => cosineSimilarity(clusterVec, vp.embedding)),
      );
      if (bestSim < CALENDAR_1ON1_VOICE_CONTRADICTION_COSINE) {
        return null;
      }
    }
  }

  return { label: targetLabel, displayName: candidate };
}

// ---------------------------------------------------------------------------
// SQLite persistence & orchestration
// ---------------------------------------------------------------------------

/** Load speaker labels marked as non-speech/noise for `meetingId`. */
export function loadNoiseSpeakerLabels(
  db: DatabaseSync,
  meetingId: string,
): Set<string> {
  try {
    const rows = db
      .prepare(
        `SELECT speaker_label FROM meeting_speaker_noise WHERE meeting_id = ?`,
      )
      .all(meetingId) as unknown as { speaker_label: string }[];
    return new Set(rows.map((r) => r.speaker_label));
  } catch {
    return new Set();
  }
}

export function saveMeetingSpeakerEmbeddings(
  db: DatabaseSync,
  meetingId: string,
  entries: readonly {
    label: string;
    embedding: Float32Array;
    speechMs: number;
  }[],
  now = Date.now(),
): void {
  const noiseLabels = loadNoiseSpeakerLabels(db, meetingId);
  const clear = db.prepare(
    "DELETE FROM meeting_speaker_embeddings WHERE meeting_id = ?",
  );
  const insert = db.prepare(
    `INSERT INTO meeting_speaker_embeddings
       (meeting_id, speaker_label, embedding, speech_ms, created_at)
     VALUES (?, ?, ?, ?, ?)`,
  );
  withTransaction(db, () => {
    clear.run(meetingId);
    for (const e of entries) {
      if (noiseLabels.has(e.label)) continue;
      insert.run(
        meetingId,
        e.label,
        encodeEmbedding(e.embedding),
        Math.max(0, Math.round(e.speechMs)),
        now,
      );
    }
  });
}

export interface EnrollVoiceprintOutcome {
  enrolled: boolean;
  reason?:
    | "empty_name"
    | "generic_role"
    | "no_embedding"
    | "too_short"
    | "outlier"
    | "duplicate";
  voiceprintId?: string;
}

/**
 * Record negative feedback: `(meetingId, speakerLabel)` is NOT `voiceprintId`.
 */
export function recordSpeakerRejection(
  db: DatabaseSync,
  meetingId: string,
  speakerLabel: string,
  voiceprintId: string,
  now = Date.now(),
): void {
  try {
    db.prepare(
      `INSERT OR IGNORE INTO speaker_voiceprint_rejections
         (meeting_id, speaker_label, voiceprint_id, created_at)
       VALUES (?, ?, ?, ?)`,
    ).run(meetingId, speakerLabel, voiceprintId, now);
  } catch {
    // Table may not exist in older unit-test fixtures that build partial schemas.
  }
}

/**
 * Clear negative feedback when the user explicitly confirms `(meetingId, speakerLabel)`
 * as `voiceprintId`.
 */
export function clearSpeakerRejection(
  db: DatabaseSync,
  meetingId: string,
  speakerLabel: string,
  voiceprintId: string,
): void {
  try {
    db.prepare(
      `DELETE FROM speaker_voiceprint_rejections
       WHERE meeting_id = ? AND speaker_label = ? AND voiceprint_id = ?`,
    ).run(meetingId, speakerLabel, voiceprintId);
  } catch {
    // Ignore if table absent in minimal test schemas.
  }
}

/**
 * Detailed variant of `enrollSpeakerVoiceprint` that also reports why an
 * enrollment was skipped (generic role, outlier voice, short speech, etc.).
 */
export function enrollSpeakerVoiceprintDetailed(
  db: DatabaseSync,
  meetingId: string,
  label: string,
  displayName: string,
  now = Date.now(),
): EnrollVoiceprintOutcome {
  const trimmed = displayName.trim();
  const nameNorm = normalizeName(trimmed);
  if (!nameNorm) return { enrolled: false, reason: "empty_name" };
  if (isGenericRoleLabel(trimmed)) {
    return { enrolled: false, reason: "generic_role" };
  }

  // Include `label` itself plus any labels merged into it.
  const mergedRows = db
    .prepare(
      `SELECT speaker_label FROM meeting_speakers
       WHERE meeting_id = ? AND merged_into = ?`,
    )
    .all(meetingId, label) as unknown as { speaker_label: string }[];
  const labels = [label, ...mergedRows.map((r) => r.speaker_label)];
  const placeholders = labels.map(() => "?").join(", ");

  const embRows = db
    .prepare(
      `SELECT embedding, speech_ms FROM meeting_speaker_embeddings
       WHERE meeting_id = ? AND speaker_label IN (${placeholders})`,
    )
    .all(meetingId, ...labels) as unknown as {
    embedding: Uint8Array;
    speech_ms: number;
  }[];
  if (embRows.length === 0) return { enrolled: false, reason: "no_embedding" };

  let combined: Float32Array | null = null;
  let totalSpeechMs = 0;
  for (const row of embRows) {
    const vec = decodeEmbedding(row.embedding);
    if (!vec) continue;
    const ms = Math.max(0, row.speech_ms);
    if (combined === null) {
      combined = vec;
      totalSpeechMs = ms;
    } else {
      const merged = mergeEmbeddings(combined, totalSpeechMs, vec, ms);
      if (merged) {
        combined = merged;
        totalSpeechMs += ms;
      }
    }
  }
  if (!combined || totalSpeechMs < MIN_ENROLL_SPEECH_MS) {
    return { enrolled: false, reason: "too_short" };
  }

  const existing = db
    .prepare(
      `SELECT id, embedding, sample_count, total_speech_ms
       FROM speaker_voiceprints WHERE name_norm = ?`,
    )
    .get(nameNorm) as
    | {
        id: string;
        embedding: Uint8Array;
        sample_count: number;
        total_speech_ms: number;
      }
    | undefined;

  let voiceprintId: string;
  if (existing) {
    voiceprintId = existing.id;
    const prevVec = decodeEmbedding(existing.embedding);
    // Anti-contamination outlier guard: if this person already has an
    // established voiceprint (>= 30s) and the newly confirmed sample sounds
    // acoustically incompatible (< 0.50 cosine), keep the meeting label intact
    // but do not blend the outlier into the cross-meeting centroid.
    if (
      prevVec !== null &&
      existing.sample_count >= 1 &&
      existing.total_speech_ms >= OUTLIER_GUARD_MIN_SPEECH_MS
    ) {
      const sim = cosineSimilarity(prevVec, combined);
      if (sim < MIN_ENROLL_COHERENCE_COSINE) {
        log.warn(
          `skipping outlier voiceprint enroll for "${trimmed}" in meeting ${meetingId} (cos=${sim.toFixed(3)} < ${MIN_ENROLL_COHERENCE_COSINE})`,
        );
        return { enrolled: false, reason: "outlier", voiceprintId };
      }
    }
    // Avoid double-counting a pre-v63 meeting whose exact embedding is already
    // represented in the voiceprint centroid.
    const alreadyRepresented =
      prevVec !== null &&
      existing.sample_count >= 1 &&
      cosineSimilarity(prevVec, combined) >= 0.995;
    if (alreadyRepresented) {
      clearSpeakerRejection(db, meetingId, label, existing.id);
      return { enrolled: true, reason: "duplicate", voiceprintId };
    }
    const updated =
      prevVec && existing.sample_count > 0
        ? mergeEmbeddings(
            prevVec,
            Math.min(existing.total_speech_ms, MAX_SAMPLE_WEIGHT_MS * 4),
            combined,
            totalSpeechMs,
          )
        : combined;
    if (!updated) return { enrolled: false, reason: "no_embedding" };
    db.prepare(
      `UPDATE speaker_voiceprints
       SET display_name = ?, embedding = ?, sample_count = sample_count + 1,
           total_speech_ms = total_speech_ms + ?, updated_at = ?
       WHERE id = ?`,
    ).run(
      trimmed,
      encodeEmbedding(updated),
      Math.round(totalSpeechMs),
      now,
      existing.id,
    );
  } else {
    voiceprintId = randomUUID();
    const hasOwnerAlready = Boolean(
      db
        .prepare("SELECT 1 FROM speaker_voiceprints WHERE is_owner = 1 LIMIT 1")
        .get(),
    );
    const ownerSetting = hasOwnerAlready
      ? null
      : ((
          db
            .prepare("SELECT value FROM settings WHERE key = ?")
            .get(SETTINGS_KEYS.ownerName) as { value: string } | undefined
        )?.value ?? null);
    const isOwner =
      !hasOwnerAlready &&
      ownerSetting !== null &&
      normalizeName(ownerSetting) === nameNorm
        ? 1
        : 0;
    db.prepare(
      `INSERT INTO speaker_voiceprints
         (id, display_name, name_norm, embedding, sample_count, total_speech_ms, is_owner, updated_at, created_at)
       VALUES (?, ?, ?, ?, 1, ?, ?, ?, ?)`,
    ).run(
      voiceprintId,
      trimmed,
      nameNorm,
      encodeEmbedding(combined),
      Math.round(totalSpeechMs),
      isOwner,
      now,
      now,
    );
  }
  clearSpeakerRejection(db, meetingId, label, voiceprintId);
  const markEnrolled = db.prepare(
    `UPDATE meeting_speaker_embeddings
     SET enrolled_at = ?
     WHERE meeting_id = ? AND speaker_label = ?`,
  );
  for (const l of labels) {
    markEnrolled.run(now, meetingId, l);
  }
  return { enrolled: true, voiceprintId };
}

/**
 * Enroll or update a person's cross-meeting voiceprint from a confirmed
 * speaker in `meetingId` (including any clusters merged into `label`).
 * Safe no-op if the meeting has no stored cluster embedding, too little speech,
 * a generic role label, or an acoustically incompatible outlier voice.
 */
export function enrollSpeakerVoiceprint(
  db: DatabaseSync,
  meetingId: string,
  label: string,
  displayName: string,
  now = Date.now(),
): boolean {
  return enrollSpeakerVoiceprintDetailed(db, meetingId, label, displayName, now)
    .enrolled;
}

export interface RebuildVoiceprintResult {
  rebuilt: boolean;
  sampleCount: number;
  totalSpeechMs: number;
}

/**
 * Recompute a voiceprint's exact duration-weighted centroid from scratch using
 * all currently confirmed `meeting_speaker_embeddings` for its name + aliases.
 * If 0 confirmed embeddings remain, zeroes `sample_count` and `total_speech_ms`
 * (keeping the profile row so the UI doesn't vanish, while excluding it from
 * future auto-matching).
 */
export function rebuildVoiceprintFromConfirmedMeetings(
  db: DatabaseSync,
  voiceprintId: string,
  now = Date.now(),
): RebuildVoiceprintResult {
  const vp = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json
       FROM speaker_voiceprints WHERE id = ?`,
    )
    .get(voiceprintId) as
    | {
        id: string;
        display_name: string;
        name_norm: string;
        aliases_json: string;
      }
    | undefined;
  if (!vp) return { rebuilt: false, sampleCount: 0, totalSpeechMs: 0 };

  const matchNorms = new Set<string>([
    vp.name_norm,
    ...parseAliases(vp.aliases_json)
      .map((a) => normalizeName(a))
      .filter(Boolean),
  ]);

  const confirmedSpeakers = db
    .prepare(
      `SELECT meeting_id, speaker_label, display_name
       FROM meeting_speakers
       WHERE confirmed_at IS NOT NULL
         AND display_name IS NOT NULL
         AND TRIM(display_name) != ''`,
    )
    .all() as unknown as {
    meeting_id: string;
    speaker_label: string;
    display_name: string;
  }[];

  const matchingSpeakers = confirmedSpeakers.filter((r) =>
    matchNorms.has(normalizeName(r.display_name)),
  );

  // Group embeddings by meeting so each meeting contributes a single
  // duration-capped sample (avoiding one 60-minute call drowning out five 10m calls).
  const byMeeting = new Map<string, Set<string>>();
  for (const s of matchingSpeakers) {
    let set = byMeeting.get(s.meeting_id);
    if (!set) {
      set = new Set<string>();
      byMeeting.set(s.meeting_id, set);
    }
    set.add(s.speaker_label);
    const merged = db
      .prepare(
        `SELECT speaker_label FROM meeting_speakers
         WHERE meeting_id = ? AND merged_into = ?`,
      )
      .all(s.meeting_id, s.speaker_label) as unknown as {
      speaker_label: string;
    }[];
    for (const m of merged) set.add(m.speaker_label);
  }

  let centroid: Float32Array | null = null;
  let totalWeight = 0;
  let totalSpeechMs = 0;
  let sampleCount = 0;

  for (const [meetingId, labelSet] of byMeeting) {
    const labels = [...labelSet];
    const placeholders = labels.map(() => "?").join(", ");
    const embRows = db
      .prepare(
        `SELECT embedding, speech_ms FROM meeting_speaker_embeddings
         WHERE meeting_id = ? AND speaker_label IN (${placeholders})`,
      )
      .all(meetingId, ...labels) as unknown as {
      embedding: Uint8Array;
      speech_ms: number;
    }[];

    let meetingVec: Float32Array | null = null;
    let meetingSpeechMs = 0;
    for (const row of embRows) {
      const vec = decodeEmbedding(row.embedding);
      if (!vec) continue;
      const ms = Math.max(0, row.speech_ms);
      if (meetingVec === null) {
        meetingVec = vec;
        meetingSpeechMs = ms;
      } else {
        const merged = mergeEmbeddings(meetingVec, meetingSpeechMs, vec, ms);
        if (merged) {
          meetingVec = merged;
          meetingSpeechMs += ms;
        }
      }
    }
    if (!meetingVec || meetingSpeechMs < MIN_ENROLL_SPEECH_MS) continue;

    const weight = Math.min(meetingSpeechMs, MAX_SAMPLE_WEIGHT_MS);
    if (centroid === null) {
      centroid = meetingVec;
      totalWeight = weight;
    } else {
      const merged = mergeEmbeddings(centroid, totalWeight, meetingVec, weight);
      if (merged) {
        centroid = merged;
        totalWeight += weight;
      }
    }
    totalSpeechMs += Math.round(meetingSpeechMs);
    sampleCount += 1;
  }

  if (centroid && sampleCount > 0) {
    db.prepare(
      `UPDATE speaker_voiceprints
       SET embedding = ?, sample_count = ?, total_speech_ms = ?, updated_at = ?
       WHERE id = ?`,
    ).run(
      encodeEmbedding(centroid),
      sampleCount,
      totalSpeechMs,
      now,
      voiceprintId,
    );
    return { rebuilt: true, sampleCount, totalSpeechMs };
  }

  // 0 confirmed embeddings remain: zero sample_count/total_speech_ms so this
  // profile stops matching until new meetings are confirmed.
  db.prepare(
    `UPDATE speaker_voiceprints
     SET sample_count = 0, total_speech_ms = 0, updated_at = ?
     WHERE id = ?`,
  ).run(now, voiceprintId);
  return { rebuilt: false, sampleCount: 0, totalSpeechMs: 0 };
}

export interface AutoSpeakerIdSummary {
  autoApplied: {
    label: string;
    displayName: string;
    source: AutoSpeakerSource;
    confidence: number;
  }[];
  suggested: { label: string; displayName: string; confidence: number }[];
}

/**
 * Run Layers 1 (Voiceprints) and 2 (Calendar 1-on-1) on a meeting right after
 * diarization. Never overwrites human-confirmed speakers (`confirmed_at IS NOT NULL`).
 */
export function runAutoSpeakerId(
  db: DatabaseSync,
  meetingId: string,
  now = Date.now(),
): AutoSpeakerIdSummary {
  const result: AutoSpeakerIdSummary = { autoApplied: [], suggested: [] };
  const meeting = db
    .prepare(
      "SELECT id, title, calendar_title, folder_id, calendar_attendees, audio_dir FROM meetings WHERE id = ?",
    )
    .get(meetingId) as
    | {
        id: string;
        title: string | null;
        calendar_title: string | null;
        folder_id: string | null;
        calendar_attendees: string | null;
        audio_dir: string | null;
      }
    | undefined;
  if (!meeting) return result;

  const owner = getOwnerIdentity(db);
  const ownerName = owner.displayName;
  // Imported meetings have system.wav only (no mic.wav), so the owner can be
  // one of the system-channel speakers. Live recordings have a dedicated mic.wav.
  const isImportedNoMic =
    Boolean(meeting.audio_dir) &&
    existsSync(join(meeting.audio_dir!, "system.wav")) &&
    !existsSync(join(meeting.audio_dir!, "mic.wav"));

  const attendeeNames = parseAttendees({
    calendar_attendees: meeting.calendar_attendees,
  })
    .map((a) => a.name)
    .filter((n) => n.trim().length > 0);

  const noiseLabels = loadNoiseSpeakerLabels(db, meetingId);

  const distinctLabels = (
    db
      .prepare(
        `SELECT DISTINCT speaker_label FROM meeting_segments
         WHERE meeting_id = ? AND source = 'system' AND speaker_label IS NOT NULL`,
      )
      .all(meetingId) as unknown as { speaker_label: string }[]
  )
    .map((r) => r.speaker_label)
    .filter((l) => !noiseLabels.has(l));
  if (distinctLabels.length === 0) return result;

  const confirmedRows = db
    .prepare(
      `SELECT speaker_label FROM meeting_speakers
       WHERE meeting_id = ? AND confirmed_at IS NOT NULL`,
    )
    .all(meetingId) as unknown as { speaker_label: string }[];
  const confirmedSet = new Set(confirmedRows.map((r) => r.speaker_label));

  // Folder regulars: confirmed speaker names from other meetings in the same folder.
  const folderRegularNames: string[] = meeting.folder_id
    ? (
        db
          .prepare(
            `SELECT DISTINCT ms.display_name
             FROM meeting_speakers ms
             JOIN meetings m ON m.id = ms.meeting_id
             WHERE m.folder_id = ? AND m.id != ?
               AND ms.display_name IS NOT NULL AND trim(ms.display_name) != ''
               AND ms.confirmed_at IS NOT NULL`,
          )
          .all(meeting.folder_id, meetingId) as unknown as {
          display_name: string;
        }[]
      ).map((r) => r.display_name)
    : [];

  const autoAppliedLabels = new Set<string>();

  // --- Layer 1: Voiceprints ---
  const clusterRows = db
    .prepare(
      `SELECT speaker_label, embedding, speech_ms
       FROM meeting_speaker_embeddings WHERE meeting_id = ?`,
    )
    .all(meetingId) as unknown as {
    speaker_label: string;
    embedding: Uint8Array;
    speech_ms: number;
  }[];

  const clusters: ClusterEmbeddingInput[] = [];
  const clusterSpeechMs = new Map<string, number>();
  const clusterEmbeddings = new Map<string, Float32Array>();
  for (const row of clusterRows) {
    if (noiseLabels.has(row.speaker_label)) continue;
    clusterSpeechMs.set(row.speaker_label, row.speech_ms);
    const vec = decodeEmbedding(row.embedding);
    if (vec) clusterEmbeddings.set(row.speaker_label, vec);
    if (confirmedSet.has(row.speaker_label)) continue;
    if (!vec) continue;
    clusters.push({
      label: row.speaker_label,
      embedding: vec,
      speechMs: row.speech_ms,
    });
  }

  const vpRows = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json, is_owner, embedding, sample_count, total_speech_ms
       FROM speaker_voiceprints`,
    )
    .all() as unknown as {
    id: string;
    display_name: string;
    name_norm: string;
    aliases_json?: string | null;
    is_owner?: number;
    embedding: Uint8Array;
    sample_count: number;
    total_speech_ms: number;
  }[];
  const voiceprints: VoiceprintEntry[] = [];
  for (const r of vpRows) {
    const vec = decodeEmbedding(r.embedding);
    if (!vec) continue;
    voiceprints.push({
      id: r.id,
      displayName: r.display_name,
      nameNorm: r.name_norm,
      aliases: parseAliases(r.aliases_json),
      isOwner: Boolean(r.is_owner),
      embedding: vec,
      sampleCount: r.sample_count,
      totalSpeechMs: r.total_speech_ms,
    });
  }

  const rejectedPairs = new Set<string>();
  try {
    const rejRows = db
      .prepare(
        `SELECT speaker_label, voiceprint_id
         FROM speaker_voiceprint_rejections
         WHERE meeting_id = ?`,
      )
      .all(meetingId) as unknown as {
      speaker_label: string;
      voiceprint_id: string;
    }[];
    for (const r of rejRows) {
      rejectedPairs.add(`${r.speaker_label}\0${r.voiceprint_id}`);
    }
  } catch {
    // Table may not exist in partial test fixtures.
  }

  const vpMatches = matchVoiceprints({
    clusters,
    voiceprints,
    attendeeNames,
    folderRegularNames,
    ownerName,
    ownerNames: owner.allNames,
    includeOwner: isImportedNoMic,
    rejectedPairs,
  });

  // --- Layer 2: Deterministic Calendar 1-on-1 ---
  const cal1on1Raw = matchCalendarOneOnOne({
    allThemLabels: distinctLabels,
    attendeeNames,
    ownerName,
    ownerNames: owner.allNames,
    meetingTitle: meeting.calendar_title || meeting.title,
    clusterSpeechMs: clusterSpeechMs.size > 0 ? clusterSpeechMs : undefined,
    clusterEmbeddings:
      clusterEmbeddings.size > 0 ? clusterEmbeddings : undefined,
    voiceprints,
  });
  const cal1on1 =
    cal1on1Raw && !confirmedSet.has(cal1on1Raw.label) ? cal1on1Raw : null;

  const upsertAuto = db.prepare(
    `INSERT INTO meeting_speakers
       (meeting_id, speaker_label, display_name, auto_assigned, auto_source, auto_confidence, updated_at)
     VALUES (?, ?, ?, 1, ?, ?, ?)
     ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET
       display_name = excluded.display_name,
       auto_assigned = 1,
       auto_source = excluded.auto_source,
       auto_confidence = excluded.auto_confidence,
       updated_at = excluded.updated_at
     WHERE meeting_speakers.confirmed_at IS NULL`,
  );

  const upsertSuggest = db.prepare(
    `INSERT INTO meeting_speakers
       (meeting_id, speaker_label, suggested_name, suggested_evidence, suggested_kind, updated_at)
     VALUES (?, ?, ?, ?, 'name', ?)
     ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET
       suggested_name = excluded.suggested_name,
       suggested_evidence = excluded.suggested_evidence,
       suggested_kind = 'name',
       updated_at = excluded.updated_at
     WHERE meeting_speakers.confirmed_at IS NULL
       AND (meeting_speakers.display_name IS NULL OR meeting_speakers.auto_assigned = 1)`,
  );

  withTransaction(db, () => {
    for (const m of vpMatches) {
      if (m.decision === "auto") {
        upsertAuto.run(
          meetingId,
          m.label,
          m.displayName,
          "voiceprint",
          Math.round(m.rawCosine * 1000) / 1000,
          now,
        );
        autoAppliedLabels.add(m.label);
        result.autoApplied.push({
          label: m.label,
          displayName: m.displayName,
          source: "voiceprint",
          confidence: m.rawCosine,
        });
      } else {
        const pct = Math.round(m.rawCosine * 100);
        upsertSuggest.run(
          meetingId,
          m.label,
          m.displayName,
          `Voice match (${pct}%)`,
          now,
        );
        result.suggested.push({
          label: m.label,
          displayName: m.displayName,
          confidence: m.rawCosine,
        });
      }
    }

    if (cal1on1 && !autoAppliedLabels.has(cal1on1.label)) {
      upsertAuto.run(
        meetingId,
        cal1on1.label,
        cal1on1.displayName,
        "calendar_1on1",
        1.0,
        now,
      );
      autoAppliedLabels.add(cal1on1.label);
      result.autoApplied.push({
        label: cal1on1.label,
        displayName: cal1on1.displayName,
        source: "calendar_1on1",
        confidence: 1.0,
      });
    }
  });

  if (result.autoApplied.length > 0 || result.suggested.length > 0) {
    log.info(
      `meeting ${meetingId}: auto speaker id applied=${result.autoApplied.length} suggested=${result.suggested.length}`,
    );
  }
  return result;
}

// ---------------------------------------------------------------------------
// Voiceprint management CRUD (People page)
// ---------------------------------------------------------------------------

export interface VoiceprintSummary {
  id: string;
  displayName: string;
  aliases: string[];
  sampleCount: number;
  totalSpeechMs: number;
  meetingCount: number;
  updatedAt: number;
  createdAt: number;
}

interface VoiceprintFullRow {
  id: string;
  display_name: string;
  name_norm: string;
  aliases_json: string;
  embedding: Uint8Array;
  sample_count: number;
  total_speech_ms: number;
  updated_at: number;
  created_at: number;
}

function meetingCountByNameNorm(db: DatabaseSync): Map<string, number> {
  const rows = db
    .prepare(
      `SELECT display_name, meeting_id
       FROM meeting_speakers
       WHERE display_name IS NOT NULL AND TRIM(display_name) != ''`,
    )
    .all() as { display_name: string; meeting_id: string }[];
  const byNorm = new Map<string, Set<string>>();
  for (const r of rows) {
    const norm = normalizeName(r.display_name);
    if (!norm) continue;
    let set = byNorm.get(norm);
    if (!set) {
      set = new Set<string>();
      byNorm.set(norm, set);
    }
    set.add(r.meeting_id);
  }
  const counts = new Map<string, number>();
  for (const [k, set] of byNorm) counts.set(k, set.size);
  return counts;
}

function toSummary(
  row: Omit<VoiceprintFullRow, "embedding">,
  counts: Map<string, number>,
): VoiceprintSummary {
  const aliases = parseAliases(row.aliases_json);
  return {
    id: row.id,
    displayName: row.display_name,
    aliases,
    sampleCount: row.sample_count,
    totalSpeechMs: row.total_speech_ms,
    meetingCount: counts.get(row.name_norm) ?? 0,
    updatedAt: row.updated_at,
    createdAt: row.created_at,
  };
}

export function listVoiceprints(db: DatabaseSync): VoiceprintSummary[] {
  const rows = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json, sample_count, total_speech_ms, updated_at, created_at
       FROM speaker_voiceprints
       ORDER BY updated_at DESC, display_name COLLATE NOCASE ASC`,
    )
    .all() as Omit<VoiceprintFullRow, "embedding">[];
  if (rows.length === 0) return [];
  const counts = meetingCountByNameNorm(db);
  return rows.map((r) => toSummary(r, counts));
}

export type RenameVoiceprintResult =
  | { ok: true; voiceprint: VoiceprintSummary }
  | { ok: false; reason: "not_found" | "empty" }
  | { ok: false; reason: "conflict"; existingId: string };

export function renameVoiceprint(
  db: DatabaseSync,
  id: string,
  newName: string,
): RenameVoiceprintResult {
  const trimmed = newName.trim();
  const norm = normalizeName(trimmed);
  if (!norm) return { ok: false, reason: "empty" };

  const existing = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json, sample_count, total_speech_ms, updated_at, created_at
       FROM speaker_voiceprints WHERE id = ?`,
    )
    .get(id) as Omit<VoiceprintFullRow, "embedding"> | undefined;
  if (!existing) return { ok: false, reason: "not_found" };

  const collision = db
    .prepare(
      `SELECT id FROM speaker_voiceprints WHERE name_norm = ? AND id != ?`,
    )
    .get(norm, id) as { id: string } | undefined;
  if (collision) {
    return { ok: false, reason: "conflict", existingId: collision.id };
  }

  const now = Date.now();
  const cleanedAliases = cleanAliases(
    parseAliases(existing.aliases_json),
    trimmed,
  );
  const aliasesJson = JSON.stringify(cleanedAliases);
  db.prepare(
    `UPDATE speaker_voiceprints
     SET display_name = ?, name_norm = ?, aliases_json = ?, updated_at = ?
     WHERE id = ?`,
  ).run(trimmed, norm, aliasesJson, now, id);

  const counts = meetingCountByNameNorm(db);
  return {
    ok: true,
    voiceprint: toSummary(
      {
        ...existing,
        display_name: trimmed,
        name_norm: norm,
        aliases_json: aliasesJson,
        updated_at: now,
      },
      counts,
    ),
  };
}

export function updateVoiceprintAliases(
  db: DatabaseSync,
  id: string,
  aliases: readonly string[],
): VoiceprintSummary | null {
  const existing = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json, sample_count, total_speech_ms, updated_at, created_at
       FROM speaker_voiceprints WHERE id = ?`,
    )
    .get(id) as Omit<VoiceprintFullRow, "embedding"> | undefined;
  if (!existing) return null;
  const cleaned = cleanAliases(aliases, existing.display_name);
  const aliasesJson = JSON.stringify(cleaned);
  const now = Date.now();
  db.prepare(
    `UPDATE speaker_voiceprints SET aliases_json = ?, updated_at = ? WHERE id = ?`,
  ).run(aliasesJson, now, id);
  const counts = meetingCountByNameNorm(db);
  return toSummary(
    { ...existing, aliases_json: aliasesJson, updated_at: now },
    counts,
  );
}

export type MergeVoiceprintsResult =
  | { ok: true; voiceprint: VoiceprintSummary }
  | { ok: false; reason: "same_id" | "not_found" | "corrupt_embedding" };

export function mergeVoiceprints(
  db: DatabaseSync,
  sourceId: string,
  targetId: string,
): MergeVoiceprintsResult {
  if (sourceId === targetId) return { ok: false, reason: "same_id" };

  const fetch = db.prepare(
    `SELECT id, display_name, name_norm, aliases_json, embedding, sample_count, total_speech_ms, updated_at, created_at
     FROM speaker_voiceprints WHERE id = ?`,
  );
  const source = fetch.get(sourceId) as VoiceprintFullRow | undefined;
  const target = fetch.get(targetId) as VoiceprintFullRow | undefined;
  if (!source || !target) return { ok: false, reason: "not_found" };

  const srcVec = decodeEmbedding(source.embedding);
  const tgtVec = decodeEmbedding(target.embedding);
  if (!srcVec || !tgtVec) return { ok: false, reason: "corrupt_embedding" };

  const mergedVec = mergeEmbeddings(
    tgtVec,
    Math.max(1, target.total_speech_ms),
    srcVec,
    Math.max(1, source.total_speech_ms),
  );
  if (!mergedVec) return { ok: false, reason: "corrupt_embedding" };

  const now = Date.now();
  const nextSamples = target.sample_count + source.sample_count;
  const nextSpeechMs = target.total_speech_ms + source.total_speech_ms;
  const mergedAliases = cleanAliases(
    [
      ...parseAliases(target.aliases_json),
      ...parseAliases(source.aliases_json),
      source.display_name,
    ],
    target.display_name,
  );
  const aliasesJson = JSON.stringify(mergedAliases);

  let finalSamples = nextSamples;
  let finalSpeechMs = nextSpeechMs;

  withTransaction(db, () => {
    // Migrate negative feedback rejections from source -> target before deleting source.
    try {
      db.prepare(
        `INSERT OR IGNORE INTO speaker_voiceprint_rejections
           (meeting_id, speaker_label, voiceprint_id, created_at)
         SELECT meeting_id, speaker_label, ?, created_at
         FROM speaker_voiceprint_rejections
         WHERE voiceprint_id = ?`,
      ).run(target.id, source.id);
    } catch {
      // Ignore if table absent in minimal test schemas.
    }

    // Unify meeting_speakers rows referencing source's display name to target.
    db.prepare(
      `UPDATE meeting_speakers
       SET display_name = ?, updated_at = ?
       WHERE LOWER(TRIM(display_name)) = ?`,
    ).run(target.display_name, now, source.name_norm);

    db.prepare(
      `UPDATE speaker_voiceprints
       SET embedding = ?, aliases_json = ?, sample_count = ?, total_speech_ms = ?, updated_at = ?
       WHERE id = ?`,
    ).run(
      encodeEmbedding(mergedVec),
      aliasesJson,
      nextSamples,
      nextSpeechMs,
      now,
      target.id,
    );
    db.prepare(`DELETE FROM speaker_voiceprints WHERE id = ?`).run(source.id);

    // Retrain/rebuild target's centroid cleanly from all confirmed meeting
    // embeddings when available; otherwise keep the weighted vector average above.
    const rebuilt = rebuildVoiceprintFromConfirmedMeetings(db, target.id, now);
    if (rebuilt.rebuilt) {
      finalSamples = rebuilt.sampleCount;
      finalSpeechMs = rebuilt.totalSpeechMs;
    } else {
      // Restore weighted average metrics when no raw embeddings exist (e.g. legacy rows).
      db.prepare(
        `UPDATE speaker_voiceprints
         SET sample_count = ?, total_speech_ms = ?, updated_at = ?
         WHERE id = ?`,
      ).run(nextSamples, nextSpeechMs, now, target.id);
    }
  });

  const counts = meetingCountByNameNorm(db);
  return {
    ok: true,
    voiceprint: toSummary(
      {
        ...target,
        aliases_json: aliasesJson,
        sample_count: finalSamples,
        total_speech_ms: finalSpeechMs,
        updated_at: now,
      },
      counts,
    ),
  };
}

export function deleteVoiceprint(db: DatabaseSync, id: string): boolean {
  const res = db
    .prepare(`DELETE FROM speaker_voiceprints WHERE id = ?`)
    .run(id);
  return Number(res.changes) > 0;
}

export function clearVoiceprints(db: DatabaseSync): number {
  const res = db.prepare(`DELETE FROM speaker_voiceprints`).run();
  return Number(res.changes);
}
