/**
 * People v2 insights, metrics, pairwise duplicate detection, recurring unknown
 * voice clustering, audio clip slicing, and suggestion/cluster actions.
 */

import { closeSync, existsSync, openSync } from "node:fs";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { createAppLogger } from "@openstyle/utils";
import { readWavInfo, sliceWav, wavDurationMs } from "../audio/wav.js";
import { getDb, withTransaction } from "../db.js";
import {
  persistClusterEmbeddings,
  runDiarizerWithEmbeddings,
} from "./diarize.js";
import { type PersonDossierView, readPersonDossier } from "./person-dossier.js";
import {
  cosineSimilarity,
  decodeEmbedding,
  enrollSpeakerVoiceprint,
  enrollSpeakerVoiceprintDetailed,
  getOwnerIdentity,
  normalizeName,
  parseAliases,
  rebuildVoiceprintFromConfirmedMeetings,
  recordSpeakerRejection,
  runAutoSpeakerId,
} from "./speaker-auto-id.js";

const log = createAppLogger("people-insights");
const MIC_WAV = "mic.wav";

const SYSTEM_WAV = "system.wav";
const SIMILAR_VOICE_THRESHOLD = 0.65;
const LIKELY_DUPLICATE_THRESHOLD = 0.78;
const UNKNOWN_CLUSTER_THRESHOLD = 0.7;
const MAX_CLIP_MS = 10_000;
const CLIP_PAD_MS = 150;

export type VoiceprintStrength = "weak" | "good" | "strong";

export function voiceprintStrength(totalSpeechMs: number): VoiceprintStrength {
  if (totalSpeechMs >= 180_000) return "strong";
  if (totalSpeechMs >= 30_000) return "good";
  return "weak";
}

function hasSystemWav(audioDir: string | null | undefined): boolean {
  if (!audioDir) return false;
  try {
    return existsSync(join(audioDir, SYSTEM_WAV));
  } catch {
    return false;
  }
}

export interface EnrichedVoiceprintSummary {
  id: string;
  displayName: string;
  aliases: string[];
  isOwner: boolean;
  sampleCount: number;
  totalSpeechMs: number;
  meetingCount: number;
  folderNames: string[];
  strength: VoiceprintStrength;
  hasAudioSample: boolean;
  lastSeenAt: number | null;
  updatedAt: number;
  createdAt: number;
}

export interface SimilarVoiceprintPair {
  sourceId: string;
  sourceName: string;
  targetId: string;
  targetName: string;
  similarity: number;
  kind: "likely_duplicate" | "similar_voice";
}

export interface PendingSpeakerSuggestion {
  meetingId: string;
  meetingTitle: string;
  startedAt: number;
  folderName: string | null;
  speakerLabel: string;
  suggestedName: string;
  confidence: number | null;
  source: string | null;
  hasAudio: boolean;
}

export interface UnknownVoiceAppearance {
  meetingId: string;
  meetingTitle: string;
  startedAt: number;
  folderName: string | null;
  speakerLabel: string;
  speechMs: number;
  hasAudio: boolean;
}

export interface RecurringUnknownVoice {
  clusterId: string;
  meetingCount: number;
  totalSpeechMs: number;
  folderNames: string[];
  appearances: UnknownVoiceAppearance[];
}

export interface PeopleOverview {
  voiceprints: EnrichedVoiceprintSummary[];
  similarPairs: SimilarVoiceprintPair[];
  pendingSuggestions: PendingSpeakerSuggestion[];
  recurringUnknowns: RecurringUnknownVoice[];
  unindexedMeetingCount: number;
}

export interface PersonMeetingEntry {
  id: string;
  title: string;
  startedAt: number;
  durationMs: number;
  folderId: string | null;
  folderName: string | null;
  speakerLabel: string;
  status: "confirmed" | "auto" | "suggested";
  source: string | null;
  confidence: number | null;
  speechMs: number;
  sharePct: number | null;
  hasAudio: boolean;
}

export interface PersonDetail {
  id: string;
  displayName: string;
  aliases: string[];
  isOwner: boolean;
  sampleCount: number;
  totalSpeechMs: number;
  strength: VoiceprintStrength;
  hasAudioSample: boolean;
  meetingCount: number;
  confirmedCount: number;
  autoCount: number;
  suggestedCount: number;
  avgSharePct: number | null;
  firstSeenAt: number | null;
  lastSeenAt: number | null;
  updatedAt: number;
  createdAt: number;
  folders: { id: string; name: string; meetingCount: number }[];
  meetings: PersonMeetingEntry[];
  similarPeople: {
    id: string;
    displayName: string;
    similarity: number;
    kind: "likely_duplicate" | "similar_voice";
  }[];
  dossier: PersonDossierView | null;
}

interface VpDbRow {
  id: string;
  display_name: string;
  name_norm: string;
  aliases_json: string;
  is_owner: number;
  embedding: Uint8Array;
  sample_count: number;
  total_speech_ms: number;
  updated_at: number;
  created_at: number;
}

interface SpeakerMeetingJoinRow {
  meeting_id: string;
  meeting_title: string;
  started_at: number;
  duration_ms: number;
  audio_dir: string | null;
  folder_id: string | null;
  folder_name: string | null;
  speaker_label: string;
  display_name: string | null;
  suggested_name: string | null;
  confirmed_at: number | null;
  auto_assigned: number;
  auto_source: string | null;
  auto_confidence: number | null;
}

function voiceprintNameSet(
  displayName: string,
  aliases: string[],
): Set<string> {
  const set = new Set<string>();
  const main = normalizeName(displayName);
  if (main) set.add(main);
  for (const a of aliases) {
    const n = normalizeName(a);
    if (n) set.add(n);
  }
  return set;
}

function loadAllSpeakerMeetingJoins(db: DatabaseSync): SpeakerMeetingJoinRow[] {
  return db
    .prepare(
      `SELECT
         ms.meeting_id,
         m.title AS meeting_title,
         m.started_at,
         COALESCE(m.duration_ms, 0) AS duration_ms,
         m.audio_dir,
         m.folder_id,
         f.name AS folder_name,
         ms.speaker_label,
         ms.display_name,
         ms.suggested_name,
         ms.confirmed_at,
         COALESCE(ms.auto_assigned, 0) AS auto_assigned,
         ms.auto_source,
         ms.auto_confidence
       FROM meeting_speakers ms
       JOIN meetings m ON m.id = ms.meeting_id
       LEFT JOIN meeting_folders f ON f.id = m.folder_id
       ORDER BY m.started_at DESC`,
    )
    .all() as unknown as SpeakerMeetingJoinRow[];
}

function canonicalPair(aId: string, bId: string): [string, string] {
  return aId < bId ? [aId, bId] : [bId, aId];
}

function loadDismissedPairSet(db: DatabaseSync): Set<string> {
  const rows = db
    .prepare(`SELECT vp_a, vp_b FROM voiceprint_pair_dismissals`)
    .all() as unknown as { vp_a: string; vp_b: string }[];
  return new Set(rows.map((r) => `${r.vp_a}\0${r.vp_b}`));
}

export function dismissDuplicatePair(
  db: DatabaseSync,
  aId: string,
  bId: string,
  now = Date.now(),
): boolean {
  if (!aId || !bId || aId === bId) return false;
  const [vpA, vpB] = canonicalPair(aId, bId);
  db.prepare(
    `INSERT OR IGNORE INTO voiceprint_pair_dismissals (vp_a, vp_b, created_at)
     VALUES (?, ?, ?)`,
  ).run(vpA, vpB, now);
  return true;
}

export function findSimilarVoiceprintPairs(
  rows: readonly {
    id: string;
    displayName: string;
    aliases: string[];
    embedding: Float32Array;
  }[],
  dismissedPairs?: ReadonlySet<string>,
): SimilarVoiceprintPair[] {
  const pairs: SimilarVoiceprintPair[] = [];
  for (let i = 0; i < rows.length; i += 1) {
    const a = rows[i];
    if (!a) continue;
    for (let j = i + 1; j < rows.length; j += 1) {
      const b = rows[j];
      if (!b) continue;
      if (dismissedPairs) {
        const [vpA, vpB] = canonicalPair(a.id, b.id);
        if (dismissedPairs.has(`${vpA}\0${vpB}`)) continue;
      }
      const sim = cosineSimilarity(a.embedding, b.embedding);
      if (sim < SIMILAR_VOICE_THRESHOLD) continue;
      const aLower = a.displayName.toLowerCase();
      const bLower = b.displayName.toLowerCase();
      const nameHint =
        aLower.includes(bLower.split(/[@\s]/)[0] || "\0") ||
        bLower.includes(aLower.split(/[@\s]/)[0] || "\0");
      const kind: "likely_duplicate" | "similar_voice" =
        sim >= LIKELY_DUPLICATE_THRESHOLD || (sim >= 0.7 && nameHint)
          ? "likely_duplicate"
          : "similar_voice";
      pairs.push({
        sourceId: a.id,
        sourceName: a.displayName,
        targetId: b.id,
        targetName: b.displayName,
        similarity: Math.round(sim * 1000) / 1000,
        kind,
      });
    }
  }
  pairs.sort((x, y) => y.similarity - x.similarity);
  return pairs;
}

export function findRecurringUnknownVoices(
  db: DatabaseSync,
): RecurringUnknownVoice[] {
  const rows = db
    .prepare(
      `SELECT
         e.meeting_id,
         m.title AS meeting_title,
         m.started_at,
         m.audio_dir,
         f.name AS folder_name,
         e.speaker_label,
         e.embedding,
         e.speech_ms
       FROM meeting_speaker_embeddings e
       JOIN meetings m ON m.id = e.meeting_id
       LEFT JOIN meeting_folders f ON f.id = m.folder_id
       LEFT JOIN meeting_speakers ms
         ON ms.meeting_id = e.meeting_id AND ms.speaker_label = e.speaker_label
       LEFT JOIN meeting_speaker_noise n
         ON n.meeting_id = e.meeting_id AND n.speaker_label = e.speaker_label
       WHERE e.speech_ms >= 8000
         AND n.meeting_id IS NULL
         AND (ms.display_name IS NULL OR TRIM(ms.display_name) = '')
         AND ms.confirmed_at IS NULL
       ORDER BY m.started_at DESC`,
    )
    .all() as unknown as {
    meeting_id: string;
    meeting_title: string;
    started_at: number;
    audio_dir: string | null;
    folder_name: string | null;
    speaker_label: string;
    embedding: Uint8Array;
    speech_ms: number;
  }[];

  interface ClusterAcc {
    centroid: Float32Array;
    weight: number;
    meetingIds: Set<string>;
    folderNames: Set<string>;
    appearances: UnknownVoiceAppearance[];
    totalSpeechMs: number;
  }

  const clusters: ClusterAcc[] = [];

  for (const r of rows) {
    const vec = decodeEmbedding(r.embedding);
    if (!vec) continue;

    let bestIdx = -1;
    let bestSim = UNKNOWN_CLUSTER_THRESHOLD;
    for (let i = 0; i < clusters.length; i += 1) {
      const c = clusters[i];
      if (!c || c.meetingIds.has(r.meeting_id)) continue;
      const sim = cosineSimilarity(vec, c.centroid);
      if (sim >= bestSim) {
        bestSim = sim;
        bestIdx = i;
      }
    }

    const appearance: UnknownVoiceAppearance = {
      meetingId: r.meeting_id,
      meetingTitle: r.meeting_title || "Untitled meeting",
      startedAt: r.started_at,
      folderName: r.folder_name,
      speakerLabel: r.speaker_label,
      speechMs: r.speech_ms,
      hasAudio: hasSystemWav(r.audio_dir),
    };

    if (bestIdx >= 0) {
      const c = clusters[bestIdx]!;
      const w = Math.max(1, r.speech_ms);
      const next = new Float32Array(c.centroid.length);
      let normSq = 0;
      for (let d = 0; d < c.centroid.length; d += 1) {
        const v = c.centroid[d]! * c.weight + vec[d]! * w;
        next[d] = v;
        normSq += v * v;
      }
      const inv = normSq > 1e-8 ? 1 / Math.sqrt(normSq) : 1;
      for (let d = 0; d < next.length; d += 1) next[d] = next[d]! * inv;
      c.centroid = next;
      c.weight += w;
      c.meetingIds.add(r.meeting_id);
      if (r.folder_name) c.folderNames.add(r.folder_name);
      c.appearances.push(appearance);
      c.totalSpeechMs += r.speech_ms;
    } else {
      const folderNames = new Set<string>();
      if (r.folder_name) folderNames.add(r.folder_name);
      clusters.push({
        centroid: vec,
        weight: Math.max(1, r.speech_ms),
        meetingIds: new Set([r.meeting_id]),
        folderNames,
        appearances: [appearance],
        totalSpeechMs: r.speech_ms,
      });
    }
  }

  return clusters
    .filter((c) => c.meetingIds.size >= 2)
    .sort(
      (a, b) =>
        b.meetingIds.size - a.meetingIds.size ||
        b.totalSpeechMs - a.totalSpeechMs,
    )
    .map((c, idx) => ({
      clusterId: `unknown-${idx + 1}`,
      meetingCount: c.meetingIds.size,
      totalSpeechMs: c.totalSpeechMs,
      folderNames: [...c.folderNames].sort(),
      appearances: c.appearances,
    }));
}

export function listPendingSuggestions(
  db: DatabaseSync,
): PendingSpeakerSuggestion[] {
  const rows = db
    .prepare(
      `SELECT
         ms.meeting_id,
         m.title AS meeting_title,
         m.started_at,
         m.audio_dir,
         f.name AS folder_name,
         ms.speaker_label,
         ms.suggested_name,
         ms.auto_confidence,
         ms.auto_source
       FROM meeting_speakers ms
       JOIN meetings m ON m.id = ms.meeting_id
       LEFT JOIN meeting_folders f ON f.id = m.folder_id
       LEFT JOIN meeting_speaker_noise n
         ON n.meeting_id = ms.meeting_id AND n.speaker_label = ms.speaker_label
       WHERE ms.confirmed_at IS NULL
         AND n.meeting_id IS NULL
         AND (ms.display_name IS NULL OR TRIM(ms.display_name) = '')
         AND ms.suggested_name IS NOT NULL
         AND TRIM(ms.suggested_name) != ''
       ORDER BY COALESCE(ms.auto_confidence, 0) DESC, m.started_at DESC`,
    )
    .all() as unknown as {
    meeting_id: string;
    meeting_title: string;
    started_at: number;
    audio_dir: string | null;
    folder_name: string | null;
    speaker_label: string;
    suggested_name: string;
    auto_confidence: number | null;
    auto_source: string | null;
  }[];

  const owner = getOwnerIdentity(db);
  const ownerNorms = new Set(
    owner.allNames.map((n) => normalizeName(n)).filter(Boolean),
  );
  const ownerFirstWords = new Set(
    owner.allNames
      .map((n) => normalizeName(n).split(" ")[0] ?? "")
      .filter((w) => w.length >= 3),
  );

  return rows
    .filter((r) => {
      const hasMic = Boolean(
        r.audio_dir && existsSync(join(r.audio_dir, MIC_WAV)),
      );
      if (!hasMic || ownerNorms.size === 0) return true;
      const sn = normalizeName(r.suggested_name);
      if (ownerNorms.has(sn)) return false;
      const parts = sn.split(" ");
      if (parts.length === 1 && ownerFirstWords.has(parts[0] ?? ""))
        return false;
      return true;
    })
    .map((r) => ({
      meetingId: r.meeting_id,
      meetingTitle: r.meeting_title || "Untitled meeting",
      startedAt: r.started_at,
      folderName: r.folder_name,
      speakerLabel: r.speaker_label,
      suggestedName: r.suggested_name,
      confidence: r.auto_confidence,
      source: r.auto_source,
      hasAudio: hasSystemWav(r.audio_dir),
    }));
}

export function countUnindexedMeetings(db: DatabaseSync): number {
  const rows = db
    .prepare(
      `SELECT m.id, m.audio_dir
       FROM meetings m
       WHERE m.status IN ('transcribed', 'enhanced', 'summarized')
         AND m.audio_dir IS NOT NULL
         AND NOT EXISTS (
           SELECT 1 FROM meeting_speaker_embeddings e WHERE e.meeting_id = m.id
         )`,
    )
    .all() as unknown as { id: string; audio_dir: string | null }[];
  let count = 0;
  for (const r of rows) {
    if (hasSystemWav(r.audio_dir)) count += 1;
  }
  return count;
}

export function getPeopleOverview(db: DatabaseSync): PeopleOverview {
  const vpRows = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json, COALESCE(is_owner, 0) AS is_owner, embedding, sample_count, total_speech_ms, updated_at, created_at
       FROM speaker_voiceprints
       ORDER BY COALESCE(is_owner, 0) DESC, updated_at DESC, display_name COLLATE NOCASE ASC`,
    )
    .all() as unknown as VpDbRow[];

  const owner = getOwnerIdentity(db);
  const dismissedPairs = loadDismissedPairSet(db);
  const joins = loadAllSpeakerMeetingJoins(db);
  const decoded: {
    id: string;
    displayName: string;
    aliases: string[];
    embedding: Float32Array;
  }[] = [];

  const voiceprints: EnrichedVoiceprintSummary[] = vpRows.map((row) => {
    const aliases = parseAliases(row.aliases_json);
    const isOwner = row.is_owner === 1 || owner.voiceprintId === row.id;
    const vec = decodeEmbedding(row.embedding);
    if (vec) {
      decoded.push({
        id: row.id,
        displayName: row.display_name,
        aliases,
        embedding: vec,
      });
    }
    const nameSet = voiceprintNameSet(row.display_name, aliases);
    const meetingIds = new Set<string>();
    const folders = new Set<string>();
    let lastSeenAt: number | null = null;
    let hasAudioSample = false;

    for (const j of joins) {
      const dn = j.display_name ? normalizeName(j.display_name) : "";
      if (!dn || !nameSet.has(dn)) continue;
      meetingIds.add(j.meeting_id);
      if (j.folder_name) folders.add(j.folder_name);
      if (lastSeenAt === null || j.started_at > lastSeenAt) {
        lastSeenAt = j.started_at;
      }
      if (!hasAudioSample && hasSystemWav(j.audio_dir)) {
        hasAudioSample = true;
      }
    }

    return {
      id: row.id,
      displayName: row.display_name,
      aliases,
      isOwner,
      sampleCount: row.sample_count,
      totalSpeechMs: row.total_speech_ms,
      meetingCount: meetingIds.size,
      folderNames: [...folders].sort(),
      strength: voiceprintStrength(row.total_speech_ms),
      hasAudioSample,
      lastSeenAt,
      updatedAt: row.updated_at,
      createdAt: row.created_at,
    };
  });

  voiceprints.sort((a, b) => Number(b.isOwner) - Number(a.isOwner));

  return {
    voiceprints,
    similarPairs: findSimilarVoiceprintPairs(decoded, dismissedPairs),
    pendingSuggestions: listPendingSuggestions(db),
    recurringUnknowns: findRecurringUnknownVoices(db),
    unindexedMeetingCount: countUnindexedMeetings(db),
  };
}

export function getPersonDetail(
  db: DatabaseSync,
  id: string,
): PersonDetail | null {
  const row = db
    .prepare(
      `SELECT id, display_name, name_norm, aliases_json, COALESCE(is_owner, 0) AS is_owner, embedding, sample_count, total_speech_ms, updated_at, created_at
       FROM speaker_voiceprints WHERE id = ?`,
    )
    .get(id) as unknown as VpDbRow | undefined;
  if (!row) return null;

  const owner = getOwnerIdentity(db);
  const isOwner = row.is_owner === 1 || owner.voiceprintId === row.id;
  const dismissedPairs = loadDismissedPairSet(db);

  const aliases = parseAliases(row.aliases_json);
  const nameSet = voiceprintNameSet(row.display_name, aliases);

  const joins = loadAllSpeakerMeetingJoins(db);
  const matchedJoins = joins.filter((j) => {
    const dn = j.display_name ? normalizeName(j.display_name) : "";
    const sn = j.suggested_name ? normalizeName(j.suggested_name) : "";
    return (dn && nameSet.has(dn)) || (!dn && sn && nameSet.has(sn));
  });

  // Compute speech duration per (meeting_id, speaker_label) and total meeting speech.
  const speechByMeeting = new Map<
    string,
    { totalMs: number; byLabel: Map<string, number> }
  >();
  const uniqueMeetingIds = [...new Set(matchedJoins.map((j) => j.meeting_id))];
  if (uniqueMeetingIds.length > 0) {
    const placeholders = uniqueMeetingIds.map(() => "?").join(",");
    const segRows = db
      .prepare(
        `SELECT meeting_id, speaker_label, SUM(MAX(0, end_ms - start_ms)) AS speech_ms
         FROM meeting_segments
         WHERE meeting_id IN (${placeholders})
         GROUP BY meeting_id, speaker_label`,
      )
      .all(...uniqueMeetingIds) as unknown as {
      meeting_id: string;
      speaker_label: string | null;
      speech_ms: number;
    }[];
    for (const s of segRows) {
      let entry = speechByMeeting.get(s.meeting_id);
      if (!entry) {
        entry = { totalMs: 0, byLabel: new Map() };
        speechByMeeting.set(s.meeting_id, entry);
      }
      const ms = Number(s.speech_ms) || 0;
      entry.totalMs += ms;
      if (s.speaker_label) {
        entry.byLabel.set(
          s.speaker_label,
          (entry.byLabel.get(s.speaker_label) ?? 0) + ms,
        );
      }
    }
  }

  const meetings: PersonMeetingEntry[] = [];
  const folderMap = new Map<
    string,
    { id: string; name: string; meetingIds: Set<string> }
  >();
  const seenMeetingIds = new Set<string>();
  let confirmedCount = 0;
  let autoCount = 0;
  let suggestedCount = 0;
  let firstSeenAt: number | null = null;
  let lastSeenAt: number | null = null;
  let hasAudioSample = false;
  const sharePcts: number[] = [];

  for (const j of matchedJoins) {
    const isSuggestedOnly =
      !j.display_name?.trim() && Boolean(j.suggested_name);
    const status: "confirmed" | "auto" | "suggested" = isSuggestedOnly
      ? "suggested"
      : j.confirmed_at !== null
        ? "confirmed"
        : "auto";
    if (status === "confirmed") confirmedCount += 1;
    else if (status === "auto") autoCount += 1;
    else suggestedCount += 1;

    seenMeetingIds.add(j.meeting_id);
    if (firstSeenAt === null || j.started_at < firstSeenAt) {
      firstSeenAt = j.started_at;
    }
    if (lastSeenAt === null || j.started_at > lastSeenAt) {
      lastSeenAt = j.started_at;
    }

    if (j.folder_id && j.folder_name) {
      let f = folderMap.get(j.folder_id);
      if (!f) {
        f = { id: j.folder_id, name: j.folder_name, meetingIds: new Set() };
        folderMap.set(j.folder_id, f);
      }
      f.meetingIds.add(j.meeting_id);
    }

    const stats = speechByMeeting.get(j.meeting_id);
    const speechMs = stats?.byLabel.get(j.speaker_label) ?? 0;
    const sharePct =
      stats && stats.totalMs > 0
        ? Math.round((speechMs / stats.totalMs) * 100)
        : null;
    if (sharePct !== null && status !== "suggested") {
      sharePcts.push(sharePct);
    }

    const audio = hasSystemWav(j.audio_dir);
    if (audio && status !== "suggested") hasAudioSample = true;

    meetings.push({
      id: j.meeting_id,
      title: j.meeting_title || "Untitled meeting",
      startedAt: j.started_at,
      durationMs: j.duration_ms,
      folderId: j.folder_id,
      folderName: j.folder_name,
      speakerLabel: j.speaker_label,
      status,
      source: j.auto_source,
      confidence: j.auto_confidence,
      speechMs,
      sharePct,
      hasAudio: audio,
    });
  }

  // Similar people
  const selfVec = decodeEmbedding(row.embedding);
  const similarPeople: PersonDetail["similarPeople"] = [];
  if (selfVec) {
    const others = db
      .prepare(
        `SELECT id, display_name, aliases_json, embedding
         FROM speaker_voiceprints WHERE id != ?`,
      )
      .all(id) as unknown as Pick<
      VpDbRow,
      "id" | "display_name" | "aliases_json" | "embedding"
    >[];
    for (const o of others) {
      const [vpA, vpB] = canonicalPair(id, o.id);
      if (dismissedPairs.has(`${vpA}\0${vpB}`)) continue;
      const vec = decodeEmbedding(o.embedding);
      if (!vec) continue;
      const sim = cosineSimilarity(selfVec, vec);
      if (sim < SIMILAR_VOICE_THRESHOLD) continue;
      similarPeople.push({
        id: o.id,
        displayName: o.display_name,
        similarity: Math.round(sim * 1000) / 1000,
        kind:
          sim >= LIKELY_DUPLICATE_THRESHOLD
            ? "likely_duplicate"
            : "similar_voice",
      });
    }
    similarPeople.sort((a, b) => b.similarity - a.similarity);
  }

  const avgSharePct =
    sharePcts.length > 0
      ? Math.round(sharePcts.reduce((a, b) => a + b, 0) / sharePcts.length)
      : null;

  return {
    id: row.id,
    displayName: row.display_name,
    aliases,
    isOwner,
    sampleCount: row.sample_count,
    totalSpeechMs: row.total_speech_ms,
    strength: voiceprintStrength(row.total_speech_ms),
    hasAudioSample,
    meetingCount: seenMeetingIds.size,
    confirmedCount,
    autoCount,
    suggestedCount,
    avgSharePct,
    firstSeenAt,
    lastSeenAt,
    updatedAt: row.updated_at,
    createdAt: row.created_at,
    folders: [...folderMap.values()]
      .map((f) => ({
        id: f.id,
        name: f.name,
        meetingCount: f.meetingIds.size,
      }))
      .sort((a, b) => b.meetingCount - a.meetingCount),
    meetings,
    similarPeople,
    dossier: readPersonDossier(db, id),
  };
}

/** Minimum PCM16 RMS (~-47 dBFS) to consider a preview clip audible speech. */
const MIN_AUDIBLE_SPEECH_RMS = 150;

/** Compute approximate PCM16 RMS of a 16-bit LE mono WAV buffer (skipping 44B header). */
export function wavPcm16Rms(wavBytes: Uint8Array): number {
  if (wavBytes.byteLength <= 46) return 0;
  const view = new DataView(
    wavBytes.buffer,
    wavBytes.byteOffset,
    wavBytes.byteLength,
  );
  let sumSq = 0;
  let count = 0;
  // Stride by 8 bytes (every 4th PCM16 sample) for fast, accurate energy estimate.
  for (let off = 44; off + 1 < wavBytes.byteLength; off += 8) {
    const s = view.getInt16(off, true);
    sumSq += s * s;
    count += 1;
  }
  return count > 0 ? Math.sqrt(sumSq / count) : 0;
}

/**
 * Slice a clean 3–10s WAV clip of a speaker from a meeting's system.wav.
 * Prefers segments with actual audible speech energy (RMS >= MIN_AUDIBLE_SPEECH_RMS)
 * so previews avoid silence/room-noise segments when real speech exists.
 * Returns null if audio_dir is missing, WAV is gone, or no segments exist.
 */
export function extractSpeakerAudioClip(
  db: DatabaseSync,
  meetingId: string,
  speakerLabel: string,
): Uint8Array | null {
  const meeting = db
    .prepare(`SELECT audio_dir FROM meetings WHERE id = ?`)
    .get(meetingId) as { audio_dir: string | null } | undefined;
  if (!meeting?.audio_dir) return null;
  const wavPath = join(meeting.audio_dir, SYSTEM_WAV);
  if (!existsSync(wavPath)) return null;

  const segs = db
    .prepare(
      `SELECT start_ms, end_ms, text
       FROM meeting_segments
       WHERE meeting_id = ? AND source = 'system' AND speaker_label = ?
         AND end_ms > start_ms
       ORDER BY (end_ms - start_ms) DESC
       LIMIT 20`,
    )
    .all(meetingId, speakerLabel) as unknown as {
    start_ms: number;
    end_ms: number;
    text: string;
  }[];
  if (segs.length === 0) return null;

  // Order candidates: clean 3–10s segments with >= 12 chars of text first,
  // then remaining non-empty text segments, then fallback.
  const idealSegs = segs.filter((s) => {
    const dur = s.end_ms - s.start_ms;
    return dur >= 3_000 && dur <= MAX_CLIP_MS && s.text.trim().length >= 12;
  });
  const otherTextSegs = segs.filter(
    (s) => s.text.trim().length > 0 && !idealSegs.includes(s),
  );
  const restSegs = segs.filter((s) => s.text.trim().length === 0);
  const candidates = [...idealSegs, ...otherTextSegs, ...restSegs].slice(0, 6);

  const fd = openSync(wavPath, "r");
  try {
    const info = readWavInfo(wavPath);
    const totalMs = wavDurationMs(info);
    let bestClip: Uint8Array | null = null;
    let bestRms = -1;
    for (const seg of candidates) {
      const startMs = Math.max(0, seg.start_ms - CLIP_PAD_MS);
      const rawEnd = Math.min(totalMs, seg.end_ms + CLIP_PAD_MS);
      const endMs = Math.min(rawEnd, startMs + MAX_CLIP_MS);
      if (endMs <= startMs) continue;
      const clip = sliceWav(fd, info, startMs, endMs);
      const rms = wavPcm16Rms(clip);
      if (rms >= MIN_AUDIBLE_SPEECH_RMS) {
        return clip;
      }
      if (rms > bestRms) {
        bestRms = rms;
        bestClip = clip;
      }
    }
    return bestClip;
  } catch {
    return null;
  } finally {
    closeSync(fd);
  }
}

export function extractVoiceprintAudioClip(
  db: DatabaseSync,
  voiceprintId: string,
): Uint8Array | null {
  const vp = db
    .prepare(
      `SELECT display_name, aliases_json FROM speaker_voiceprints WHERE id = ?`,
    )
    .get(voiceprintId) as
    | { display_name: string; aliases_json: string }
    | undefined;
  if (!vp) return null;
  const nameSet = voiceprintNameSet(
    vp.display_name,
    parseAliases(vp.aliases_json),
  );
  const joins = loadAllSpeakerMeetingJoins(db);
  let fallbackClip: Uint8Array | null = null;
  let fallbackRms = -1;
  let checked = 0;
  for (const j of joins) {
    const dn = j.display_name ? normalizeName(j.display_name) : "";
    if (!dn || !nameSet.has(dn)) continue;
    if (!hasSystemWav(j.audio_dir)) continue;
    const clip = extractSpeakerAudioClip(db, j.meeting_id, j.speaker_label);
    if (!clip) continue;
    const rms = wavPcm16Rms(clip);
    if (rms >= MIN_AUDIBLE_SPEECH_RMS) return clip;
    if (rms > fallbackRms) {
      fallbackRms = rms;
      fallbackClip = clip;
    }
    checked += 1;
    if (checked >= 5) break;
  }
  return fallbackClip;
}

const inFlightIndexJobs = new Set<string>();

function queueOnDemandMeetingIndex(
  meetingId: string,
  audioDir: string,
  durationMs: number,
  speakerLabel: string,
  displayName: string,
): boolean {
  if (inFlightIndexJobs.has(meetingId)) return true;
  inFlightIndexJobs.add(meetingId);
  void (async () => {
    try {
      const out = await runDiarizerWithEmbeddings(audioDir, durationMs);
      if (out && Object.keys(out.embeddings).length > 0) {
        persistClusterEmbeddings(meetingId, out.segments, out.embeddings);
        enrollSpeakerVoiceprint(getDb(), meetingId, speakerLabel, displayName);
      }
    } catch (err) {
      log.warn(
        `on-demand voiceprint index failed for meeting ${meetingId}: ${String(err)}`,
      );
    } finally {
      inFlightIndexJobs.delete(meetingId);
    }
  })();
  return true;
}

function findVoiceprintIdByName(
  db: DatabaseSync,
  name: string | null | undefined,
): string | null {
  if (!name) return null;
  const norm = normalizeName(name);
  if (!norm) return null;
  const direct = db
    .prepare(`SELECT id FROM speaker_voiceprints WHERE name_norm = ?`)
    .get(norm) as { id: string } | undefined;
  if (direct) return direct.id;
  const all = db
    .prepare(`SELECT id, aliases_json FROM speaker_voiceprints`)
    .all() as unknown as { id: string; aliases_json: string }[];
  for (const row of all) {
    if (parseAliases(row.aliases_json).some((a) => normalizeName(a) === norm)) {
      return row.id;
    }
  }
  return null;
}

export interface ConfirmSpeakerResult {
  ok: boolean;
  enrolled: boolean;
  indexingQueued: boolean;
  hasAudio: boolean;
  outlierSkipped?: boolean;
  genericRoleSkipped?: boolean;
}

export function confirmSpeakerMatch(
  db: DatabaseSync,
  input: { meetingId: string; speakerLabel: string; displayName: string },
  now = Date.now(),
): ConfirmSpeakerResult {
  const trimmed = input.displayName.trim();
  if (!trimmed) {
    return {
      ok: false,
      enrolled: false,
      indexingQueued: false,
      hasAudio: false,
    };
  }

  const meeting = db
    .prepare(
      `SELECT id, audio_dir, COALESCE(duration_ms, 0) AS duration_ms FROM meetings WHERE id = ?`,
    )
    .get(input.meetingId) as
    | { id: string; audio_dir: string | null; duration_ms: number }
    | undefined;
  if (!meeting) {
    return {
      ok: false,
      enrolled: false,
      indexingQueued: false,
      hasAudio: false,
    };
  }

  const prevRow = db
    .prepare(
      `SELECT display_name, confirmed_at FROM meeting_speakers
       WHERE meeting_id = ? AND speaker_label = ?`,
    )
    .get(input.meetingId, input.speakerLabel) as
    | { display_name: string | null; confirmed_at: number | null }
    | undefined;
  const prevVpId =
    prevRow?.confirmed_at !== null && prevRow?.display_name
      ? findVoiceprintIdByName(db, prevRow.display_name)
      : null;

  withTransaction(db, () => {
    db.prepare(
      `INSERT INTO meeting_speakers
         (meeting_id, speaker_label, display_name, suggested_name, confirmed_at, auto_assigned, auto_source, auto_confidence, updated_at)
       VALUES (?, ?, ?, NULL, ?, 0, NULL, NULL, ?)
       ON CONFLICT(meeting_id, speaker_label) DO UPDATE SET
         display_name = excluded.display_name,
         suggested_name = NULL,
         confirmed_at = excluded.confirmed_at,
         auto_assigned = 0,
         auto_source = NULL,
         auto_confidence = NULL,
         updated_at = excluded.updated_at`,
    ).run(input.meetingId, input.speakerLabel, trimmed, now, now);
  });

  const outcome = enrollSpeakerVoiceprintDetailed(
    db,
    input.meetingId,
    input.speakerLabel,
    trimmed,
    now,
  );
  if (prevVpId && prevVpId !== outcome.voiceprintId) {
    rebuildVoiceprintFromConfirmedMeetings(db, prevVpId, now);
  }

  const hasAudio = hasSystemWav(meeting.audio_dir);
  let indexingQueued = false;
  if (
    !outcome.enrolled &&
    outcome.reason === "no_embedding" &&
    hasAudio &&
    meeting.audio_dir
  ) {
    indexingQueued = queueOnDemandMeetingIndex(
      input.meetingId,
      meeting.audio_dir,
      meeting.duration_ms,
      input.speakerLabel,
      trimmed,
    );
  }
  return {
    ok: true,
    enrolled: outcome.enrolled,
    indexingQueued,
    hasAudio,
    outlierSkipped: outcome.reason === "outlier",
    genericRoleSkipped: outcome.reason === "generic_role",
  };
}

export function unassignSpeakerMatch(
  db: DatabaseSync,
  input: {
    meetingId: string;
    speakerLabel: string;
    voiceprintId?: string;
    reject?: boolean;
  },
  now = Date.now(),
): { ok: boolean; rebuilt: boolean } {
  const prev = db
    .prepare(
      `SELECT display_name, suggested_name, confirmed_at
       FROM meeting_speakers
       WHERE meeting_id = ? AND speaker_label = ?`,
    )
    .get(input.meetingId, input.speakerLabel) as
    | {
        display_name: string | null;
        suggested_name: string | null;
        confirmed_at: number | null;
      }
    | undefined;

  const vpId =
    input.voiceprintId ??
    findVoiceprintIdByName(db, prev?.display_name ?? prev?.suggested_name);

  withTransaction(db, () => {
    db.prepare(
      `UPDATE meeting_speakers
       SET display_name = NULL,
           suggested_name = NULL,
           suggested_evidence = NULL,
           suggested_kind = NULL,
           confirmed_at = NULL,
           auto_assigned = 0,
           auto_source = NULL,
           auto_confidence = NULL,
           updated_at = ?
       WHERE meeting_id = ? AND speaker_label = ?`,
    ).run(now, input.meetingId, input.speakerLabel);

    if (input.reject !== false && vpId) {
      recordSpeakerRejection(
        db,
        input.meetingId,
        input.speakerLabel,
        vpId,
        now,
      );
    }
  });

  let rebuilt = false;
  if (vpId && prev?.confirmed_at !== null) {
    rebuilt = rebuildVoiceprintFromConfirmedMeetings(db, vpId, now).rebuilt;
  }
  return { ok: true, rebuilt };
}

export function dismissSpeakerSuggestion(
  db: DatabaseSync,
  input: { meetingId: string; speakerLabel: string },
  now = Date.now(),
): boolean {
  const prev = db
    .prepare(
      `SELECT suggested_name FROM meeting_speakers
       WHERE meeting_id = ? AND speaker_label = ? AND confirmed_at IS NULL`,
    )
    .get(input.meetingId, input.speakerLabel) as
    | { suggested_name: string | null }
    | undefined;
  const vpId = findVoiceprintIdByName(db, prev?.suggested_name);
  if (vpId) {
    recordSpeakerRejection(db, input.meetingId, input.speakerLabel, vpId, now);
  }

  const res = db
    .prepare(
      `UPDATE meeting_speakers
       SET suggested_name = NULL, auto_source = NULL, auto_confidence = NULL, updated_at = ?
       WHERE meeting_id = ? AND speaker_label = ? AND confirmed_at IS NULL`,
    )
    .run(now, input.meetingId, input.speakerLabel);
  return Number(res.changes) > 0;
}

/**
 * Mark one or more `(meetingId, speakerLabel)` appearances as non-speech/noise:
 * 1. Persists them in `meeting_speaker_noise` so future library scans & auto-ID ignore them.
 * 2. Deletes their embeddings from `meeting_speaker_embeddings`.
 * 3. Clears any name/suggestion on `meeting_speakers`.
 * 4. Rebuilds any affected voiceprints from their remaining confirmed meetings.
 */
export function markSpeakersAsNoise(
  db: DatabaseSync,
  appearances: readonly { meetingId: string; speakerLabel: string }[],
  now = Date.now(),
): { ok: true; markedCount: number; rebuiltVoiceprints: number } {
  if (appearances.length === 0) {
    return { ok: true, markedCount: 0, rebuiltVoiceprints: 0 };
  }

  const affectedVpIds = new Set<string>();
  const getSpeaker = db.prepare(
    `SELECT display_name, confirmed_at FROM meeting_speakers
     WHERE meeting_id = ? AND speaker_label = ?`,
  );
  const insertNoise = db.prepare(
    `INSERT OR IGNORE INTO meeting_speaker_noise (meeting_id, speaker_label, created_at)
     VALUES (?, ?, ?)`,
  );
  const deleteEmb = db.prepare(
    `DELETE FROM meeting_speaker_embeddings
     WHERE meeting_id = ? AND speaker_label = ?`,
  );
  const clearSpeaker = db.prepare(
    `UPDATE meeting_speakers
     SET display_name = NULL,
         suggested_name = NULL,
         suggested_evidence = NULL,
         suggested_kind = NULL,
         confirmed_at = NULL,
         auto_assigned = 0,
         auto_source = NULL,
         auto_confidence = NULL,
         updated_at = ?
     WHERE meeting_id = ? AND speaker_label = ?`,
  );

  let markedCount = 0;
  withTransaction(db, () => {
    for (const app of appearances) {
      const prev = getSpeaker.get(app.meetingId, app.speakerLabel) as
        | { display_name: string | null; confirmed_at: number | null }
        | undefined;
      if (prev?.confirmed_at !== null && prev?.display_name) {
        const vpId = findVoiceprintIdByName(db, prev.display_name);
        if (vpId) affectedVpIds.add(vpId);
      }
      insertNoise.run(app.meetingId, app.speakerLabel, now);
      deleteEmb.run(app.meetingId, app.speakerLabel);
      clearSpeaker.run(now, app.meetingId, app.speakerLabel);
      markedCount += 1;
    }
  });

  let rebuiltVoiceprints = 0;
  for (const vpId of affectedVpIds) {
    const res = rebuildVoiceprintFromConfirmedMeetings(db, vpId, now);
    if (res.rebuilt || res.sampleCount === 0) {
      rebuiltVoiceprints += 1;
    }
  }
  return { ok: true, markedCount, rebuiltVoiceprints };
}

export function assignUnknownCluster(
  db: DatabaseSync,
  input: {
    displayName: string;
    appearances: readonly { meetingId: string; speakerLabel: string }[];
  },
  now = Date.now(),
): { updatedCount: number; enrolledCount: number } {
  const trimmed = input.displayName.trim();
  if (!trimmed || input.appearances.length === 0) {
    return { updatedCount: 0, enrolledCount: 0 };
  }
  let updatedCount = 0;
  let enrolledCount = 0;
  for (const app of input.appearances) {
    const r = confirmSpeakerMatch(
      db,
      {
        meetingId: app.meetingId,
        speakerLabel: app.speakerLabel,
        displayName: trimmed,
      },
      now,
    );
    if (r.ok) updatedCount += 1;
    if (r.enrolled) enrolledCount += 1;
  }
  return { updatedCount, enrolledCount };
}

export function matchAllUnnamedMeetings(db: DatabaseSync): {
  scannedMeetings: number;
  autoAppliedCount: number;
  suggestedCount: number;
} {
  const rows = db
    .prepare(
      `SELECT DISTINCT e.meeting_id
       FROM meeting_speaker_embeddings e
       LEFT JOIN meeting_speakers ms
         ON ms.meeting_id = e.meeting_id AND ms.speaker_label = e.speaker_label
       WHERE ms.confirmed_at IS NULL
         AND (ms.display_name IS NULL OR TRIM(ms.display_name) = '')`,
    )
    .all() as unknown as { meeting_id: string }[];

  let autoAppliedCount = 0;
  let suggestedCount = 0;
  for (const r of rows) {
    const summary = runAutoSpeakerId(db, r.meeting_id);
    autoAppliedCount += summary.autoApplied.length;
    suggestedCount += summary.suggested.length;
  }
  return {
    scannedMeetings: rows.length,
    autoAppliedCount,
    suggestedCount,
  };
}
