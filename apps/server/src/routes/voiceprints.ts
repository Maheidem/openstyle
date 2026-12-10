import { zValidator } from "@hono/zod-validator";
import { Hono } from "hono";
import { z } from "zod";
import { getDb } from "../lib/db.js";
import {
  clearVoiceprints,
  deleteVoiceprint,
  listVoiceprints,
  mergeVoiceprints,
  renameVoiceprint,
} from "../lib/meetings/speaker-auto-id.js";

const renameBodySchema = z.object({
  displayName: z.string().trim().min(1).max(120),
});

const mergeBodySchema = z.object({
  sourceId: z.string().min(1),
  targetId: z.string().min(1),
});

const voiceprints = new Hono()
  .get("/", (c) => {
    const items = listVoiceprints(getDb());
    return c.json({ voiceprints: items });
  })
  .patch("/:id", zValidator("json", renameBodySchema), (c) => {
    const id = c.req.param("id");
    const { displayName } = c.req.valid("json");
    const res = renameVoiceprint(getDb(), id, displayName);
    if (res.ok) return c.json({ voiceprint: res.voiceprint });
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
