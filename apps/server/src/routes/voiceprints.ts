import { zValidator } from "@hono/zod-validator";
import { Hono } from "hono";
import { z } from "zod";
import { getDb } from "../lib/db.js";
import {
  cancelLibraryScan,
  getLibraryScanStatus,
  startLibraryScan,
} from "../lib/meetings/library-scan.js";
import {
  assignUnknownCluster,
  confirmSpeakerMatch,
  dismissDuplicatePair,
  dismissSpeakerSuggestion,
  extractSpeakerAudioClip,
  extractVoiceprintAudioClip,
  getPeopleOverview,
  getPersonDetail,
  markSpeakersAsNoise,
  matchAllUnnamedMeetings,
  unassignSpeakerMatch,
} from "../lib/meetings/people-insights.js";
import {
  dismissPersonDossierItem,
  editPersonDossierItem,
  generatePersonDossier,
  savePersonDossierNotes,
} from "../lib/meetings/person-dossier.js";
import {
  clearVoiceprints,
  deleteVoiceprint,
  listVoiceprints,
  mergeVoiceprints,
  rebuildVoiceprintFromConfirmedMeetings,
  renameVoiceprint,
  setOwnerVoiceprint,
  updateVoiceprintAliases,
  type VoiceprintSummary,
} from "../lib/meetings/speaker-auto-id.js";

const patchVoiceprintSchema = z
  .object({
    displayName: z.string().trim().min(1).max(120).optional(),
    aliases: z.array(z.string().trim().min(1).max(120)).max(20).optional(),
  })
  .refine((v) => v.displayName !== undefined || v.aliases !== undefined, {
    message: "Provide displayName or aliases",
  });

const mergeBodySchema = z.object({
  sourceId: z.string().min(1),
  targetId: z.string().min(1),
});

const confirmSpeakerSchema = z.object({
  meetingId: z.string().min(1),
  speakerLabel: z.string().min(1),
  displayName: z.string().trim().min(1).max(120),
});

const dismissSuggestionSchema = z.object({
  meetingId: z.string().min(1),
  speakerLabel: z.string().min(1),
});

const unassignSpeakerSchema = z.object({
  meetingId: z.string().min(1),
  speakerLabel: z.string().min(1),
  voiceprintId: z.string().min(1).optional(),
  reject: z.boolean().optional(),
});

const markNoiseSchema = z.object({
  appearances: z
    .array(
      z.object({
        meetingId: z.string().min(1),
        speakerLabel: z.string().min(1),
      }),
    )
    .min(1)
    .max(200),
});

const assignClusterSchema = z.object({
  displayName: z.string().trim().min(1).max(120),
  appearances: z
    .array(
      z.object({
        meetingId: z.string().min(1),
        speakerLabel: z.string().min(1),
      }),
    )
    .min(1)
    .max(200),
});

const dossierNotesSchema = z.object({
  userNotes: z.string().max(4000),
});

const dossierDismissSchema = z.object({
  section: z.enum(["expertise", "style", "openLoopsTheirs", "openLoopsYours"]),
  itemId: z.string().min(1),
});

const dossierEditSchema = z.object({
  section: z.enum(["expertise", "style", "openLoopsTheirs", "openLoopsYours"]),
  itemId: z.string().min(1),
  text: z.string().trim().min(1).max(240),
});

const dismissDuplicateSchema = z.object({
  aId: z.string().min(1),
  bId: z.string().min(1),
});

const setOwnerSchema = z.object({
  isOwner: z.boolean().optional(),
});

const voiceprints = new Hono()
  .get("/", (c) => {
    const items = listVoiceprints(getDb());
    return c.json({ voiceprints: items });
  })
  .get("/overview", (c) => {
    return c.json(getPeopleOverview(getDb()));
  })
  .get("/scan/status", (c) => {
    return c.json(getLibraryScanStatus());
  })
  .post("/scan", (c) => {
    return c.json(startLibraryScan(), 202);
  })
  .post("/scan/cancel", (c) => {
    return c.json(cancelLibraryScan());
  })
  .post("/match-all", (c) => {
    return c.json(matchAllUnnamedMeetings(getDb()));
  })
  .post("/merge", zValidator("json", mergeBodySchema), (c) => {
    const { sourceId, targetId } = c.req.valid("json");
    const res = mergeVoiceprints(getDb(), sourceId, targetId);
    if (res.ok) return c.json({ voiceprint: res.voiceprint });
    if (res.reason === "not_found") {
      return c.json({ error: "Voiceprint not found" }, 404);
    }
    return c.json({ error: "Cannot merge these voiceprints" }, 400);
  })
  .post("/confirm-speaker", zValidator("json", confirmSpeakerSchema), (c) => {
    const body = c.req.valid("json");
    const res = confirmSpeakerMatch(getDb(), body);
    if (!res.ok) {
      return c.json({ error: "Meeting not found or invalid name" }, 404);
    }
    return c.json(res);
  })
  .post(
    "/dismiss-suggestion",
    zValidator("json", dismissSuggestionSchema),
    (c) => {
      const body = c.req.valid("json");
      const dismissed = dismissSpeakerSuggestion(getDb(), body);
      return c.json({ dismissed });
    },
  )
  .post("/unassign-speaker", zValidator("json", unassignSpeakerSchema), (c) => {
    const body = c.req.valid("json");
    const res = unassignSpeakerMatch(getDb(), body);
    return c.json(res);
  })
  .post("/mark-noise", zValidator("json", markNoiseSchema), (c) => {
    const { appearances } = c.req.valid("json");
    const res = markSpeakersAsNoise(getDb(), appearances);
    return c.json(res);
  })
  .post("/assign-cluster", zValidator("json", assignClusterSchema), (c) => {
    const body = c.req.valid("json");
    const res = assignUnknownCluster(getDb(), body);
    return c.json(res);
  })
  .post(
    "/dismiss-duplicate",
    zValidator("json", dismissDuplicateSchema),
    (c) => {
      const { aId, bId } = c.req.valid("json");
      const dismissed = dismissDuplicatePair(getDb(), aId, bId);
      return c.json({ dismissed });
    },
  )
  .get("/speaker-audio/:meetingId/:speakerLabel", (c) => {
    const meetingId = c.req.param("meetingId");
    const speakerLabel = c.req.param("speakerLabel");
    const clip = extractSpeakerAudioClip(getDb(), meetingId, speakerLabel);
    if (!clip) {
      return c.json({ error: "Audio sample unavailable" }, 404);
    }
    return new Response(new Uint8Array(clip), {
      status: 200,
      headers: {
        "Content-Type": "audio/wav",
        "Content-Length": String(clip.byteLength),
        "Cache-Control": "no-store",
      },
    });
  })
  .get("/:id/detail", (c) => {
    const id = c.req.param("id");
    const detail = getPersonDetail(getDb(), id);
    if (!detail) return c.json({ error: "Voiceprint not found" }, 404);
    return c.json(detail);
  })
  .post("/:id/dossier/refresh", async (c) => {
    const id = c.req.param("id");
    try {
      const dossier = await generatePersonDossier(getDb(), id, { force: true });
      if (!dossier) return c.json({ error: "Voiceprint not found" }, 404);
      return c.json({ dossier });
    } catch (err) {
      return c.json(
        {
          error:
            err instanceof Error
              ? err.message
              : "Failed to generate person dossier",
        },
        503,
      );
    }
  })
  .patch("/:id/dossier/notes", zValidator("json", dossierNotesSchema), (c) => {
    const id = c.req.param("id");
    const { userNotes } = c.req.valid("json");
    const dossier = savePersonDossierNotes(getDb(), id, userNotes);
    if (!dossier) return c.json({ error: "Voiceprint not found" }, 404);
    return c.json({ dossier });
  })
  .post("/:id/set-owner", zValidator("json", setOwnerSchema), (c) => {
    const id = c.req.param("id");
    const { isOwner = true } = c.req.valid("json");
    const ok = setOwnerVoiceprint(getDb(), id, isOwner);
    if (!ok) return c.json({ error: "Voiceprint not found" }, 404);
    return c.json({ ok: true, isOwner });
  })
  .post("/:id/rebuild", (c) => {
    const id = c.req.param("id");
    const res = rebuildVoiceprintFromConfirmedMeetings(getDb(), id);
    return c.json({ ok: true, ...res });
  })
  .post("/:id/dossier/edit", zValidator("json", dossierEditSchema), (c) => {
    const id = c.req.param("id");
    const { section, itemId, text } = c.req.valid("json");
    const dossier = editPersonDossierItem(getDb(), id, section, itemId, text);
    if (!dossier) return c.json({ error: "Dossier not found" }, 404);
    return c.json({ dossier });
  })
  .post(
    "/:id/dossier/dismiss",
    zValidator("json", dossierDismissSchema),
    (c) => {
      const id = c.req.param("id");
      const { section, itemId } = c.req.valid("json");
      const dossier = dismissPersonDossierItem(getDb(), id, section, itemId);
      if (!dossier) return c.json({ error: "Dossier not found" }, 404);
      return c.json({ dossier });
    },
  )
  .get("/:id/audio", (c) => {
    const id = c.req.param("id");
    const clip = extractVoiceprintAudioClip(getDb(), id);
    if (!clip) {
      return c.json({ error: "Audio sample unavailable" }, 404);
    }
    return new Response(new Uint8Array(clip), {
      status: 200,
      headers: {
        "Content-Type": "audio/wav",
        "Content-Length": String(clip.byteLength),
        "Cache-Control": "no-store",
      },
    });
  })
  .patch("/:id", zValidator("json", patchVoiceprintSchema), (c) => {
    const id = c.req.param("id");
    const { displayName, aliases } = c.req.valid("json");
    const db = getDb();
    let latest: VoiceprintSummary | null = null;
    if (displayName !== undefined) {
      const res = renameVoiceprint(db, id, displayName);
      if (!res.ok) {
        if (res.reason === "not_found") {
          return c.json({ error: "Voiceprint not found" }, 404);
        }
        if (res.reason === "conflict") {
          return c.json(
            {
              error: "A voiceprint with that name already exists",
              existingId: res.existingId,
            },
            409,
          );
        }
        return c.json({ error: "Display name cannot be empty" }, 400);
      }
      latest = res.voiceprint;
    }
    if (aliases !== undefined) {
      const updated = updateVoiceprintAliases(db, id, aliases);
      if (!updated) return c.json({ error: "Voiceprint not found" }, 404);
      latest = updated;
    }
    return c.json({ voiceprint: latest });
  })
  .delete("/:id", (c) => {
    const id = c.req.param("id");
    const deleted = deleteVoiceprint(getDb(), id);
    if (!deleted) return c.json({ error: "Voiceprint not found" }, 404);
    return c.json({ deleted: true });
  })
  .delete("/", (c) => {
    const deleted = clearVoiceprints(getDb());
    return c.json({ deleted });
  });

export default voiceprints;
