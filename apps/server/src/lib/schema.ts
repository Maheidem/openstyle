import type { DatabaseSync } from "node:sqlite";
import { countFixes } from "./fixes.js";
import {
  isGenericRoleLabel,
  normalizeName,
} from "./meetings/speaker-labels.js";
import { migrateOwnServers } from "./own-servers-migration.js";

// The host the retired hosted service used to be keyed under. Only the
// host-keyed `sessions` migration below still references it, to rewrite rows
// written by older builds; nothing in the app talks to this host any more.
const DEFAULT_CLOUD_URL = "https://service.freestylevoice.com";

// Upstream's 0.8.x line pushed its own schema past ours (a database from 0.8.5
// reports 26). Migrations only run while currentVersion < SCHEMA_VERSION, so a
// fork migration numbered below that is silently skipped for anyone arriving
// from upstream. Keep this above the highest upstream version we have seen.
const SCHEMA_VERSION = 68;

// Legacy default format-rule patterns (used only by pre-v12 migrations below):
// domain/phrase entries match as substrings of url+title+app; bare words match
// the app name, a window-title segment ("Inbox - Gmail" -> "gmail"), or the URL
// host. The bare words give Windows/Linux parity, where context payloads carry
// no URL.
const DEFAULT_FORMAT_RULES = [
  {
    pattern: "mail.google.com|yahoo.com|proton mail|gmail|outlook|mail",
    label: "Email",
    instructions:
      "If the transcript clearly dictates an email, preserve greeting/sign-off only if spoken, keep paragraph breaks clean, and do not invent a subject line.",
  },
  {
    pattern: "slack.com|slack",
    label: "Slack",
    instructions:
      "Keep the wording intact. Add only light punctuation and paragraph breaks.",
  },
  {
    pattern: "discord.com|discord",
    label: "Discord",
    instructions:
      "Keep the wording intact. Add only light punctuation and paragraph breaks.",
  },
  {
    pattern: "github.com|gitlab.com|github|gitlab",
    label: "Code Platform",
    instructions:
      "Keep technical wording exact. Preserve explicit markdown, code blocks, or lists only if they were clearly dictated.",
  },
  {
    pattern: "docs.google.com|notion.so|google docs|notion",
    label: "Document",
    instructions:
      "Preserve paragraph breaks and headings only when they are already clearly implied by the transcript.",
  },
  {
    pattern: "code|cursor|terminal|iterm",
    label: "Code Editor",
    instructions:
      "Keep technical terms exact. Do not rewrite for tone or style.",
  },
  {
    pattern: "web.whatsapp.com|messages|whatsapp|telegram",
    label: "Messaging",
    instructions: "Keep the wording intact. Add only light punctuation.",
  },
  {
    pattern: "x.com|twitter.com|twitter|x",
    label: "X/Twitter",
    instructions:
      "Keep the wording intact. Do not shorten or rewrite for length.",
  },
  {
    pattern: "linkedin.com|linkedin",
    label: "LinkedIn",
    instructions:
      "Keep the wording intact. Add only light punctuation and paragraph breaks.",
  },
  {
    pattern: "chatgpt.com|claude.ai|perplexity.ai|chatgpt|claude|perplexity",
    label: "AI Chat",
    instructions:
      "Keep the wording intact. Preserve explicit prompt structure only if it was clearly dictated.",
  },
] as const;

const V11_DEFAULT_PATTERN_UPDATES = [
  {
    label: "Email",
    oldPattern: "mail.google.com|outlook|yahoo.com|proton",
  },
  { label: "Slack", oldPattern: "slack.com|Slack" },
  { label: "Discord", oldPattern: "discord.com|Discord" },
  { label: "Code Platform", oldPattern: "github.com|GitLab" },
  { label: "Document", oldPattern: "docs.google.com|notion.so|Notion" },
  { label: "Code Editor", oldPattern: "Code|Cursor|Terminal|iTerm" },
  { label: "Messaging", oldPattern: "Messages|WhatsApp|Telegram" },
  { label: "X/Twitter", oldPattern: "x.com|twitter.com" },
  { label: "LinkedIn", oldPattern: "linkedin.com" },
  { label: "AI Chat", oldPattern: "chatgpt.com|claude.ai|perplexity" },
] as const;

const LEGACY_DEFAULT_FORMAT_RULES = [
  {
    pattern: "mail.google.com|outlook|yahoo.com|proton",
    label: "Email",
    instructions:
      "Format as a proper email body: use greeting if dictated, clear paragraphs separated by blank lines, professional tone, sign-off if dictated. No subject line.",
  },
  {
    pattern: "slack.com|Slack",
    label: "Slack",
    instructions: "Conversational, concise, professional. Casual punctuation.",
  },
  {
    pattern: "discord.com|Discord",
    label: "Discord",
    instructions: "Casual and conversational tone.",
  },
  {
    pattern: "github.com|GitLab",
    label: "Code Platform",
    instructions: "Clear, technical, well-structured with markdown.",
  },
  {
    pattern: "docs.google.com|notion.so|Notion",
    label: "Document",
    instructions:
      "Proper document formatting with clear paragraphs and structure.",
  },
  {
    pattern: "Code|Cursor|Terminal|iTerm",
    label: "Code Editor",
    instructions:
      "Clean prose for code comments, commits, or documentation. Preserve technical terms.",
  },
  {
    pattern: "Messages|WhatsApp|Telegram",
    label: "Messaging",
    instructions: "Casual and brief, like a text message.",
  },
  {
    pattern: "x.com|twitter.com",
    label: "X/Twitter",
    instructions: "Concise (280 chars ideal), punchy, and direct.",
  },
  {
    pattern: "linkedin.com",
    label: "LinkedIn",
    instructions: "Professional and well-structured.",
  },
  {
    pattern: "chatgpt.com|claude.ai|perplexity",
    label: "AI Chat",
    instructions: "Clear, well-structured prompt or message.",
  },
] as const;

export function initSchema(db: DatabaseSync): void {
  db.exec(`
    CREATE TABLE IF NOT EXISTS schema_version (
      id INTEGER PRIMARY KEY CHECK(id = 1),
      version INTEGER NOT NULL
    )
  `);

  const row = db
    .prepare("SELECT version FROM schema_version WHERE id = 1")
    .get() as { version: number } | undefined;
  const currentVersion = row?.version ?? 0;

  if (currentVersion >= SCHEMA_VERSION) return;

  // v58 rebuilds meeting_folders. Other tables refer to it with ON DELETE
  // CASCADE, so the DROP of the old table must not run with foreign keys on:
  // it would delete those rows. SQLite ignores this pragma inside a
  // transaction, so set it before BEGIN (the SQLite 12-step ALTER procedure).
  const fkOff =
    currentVersion < 58 &&
    (db.prepare("PRAGMA foreign_keys").get() as { foreign_keys: number })
      .foreign_keys === 1;
  if (fkOff) db.exec("PRAGMA foreign_keys = OFF");

  // Run all migrations inside a transaction so a failure mid-way rolls back
  // cleanly instead of leaving the DB in a partial state (e.g. some tables
  // created but the version not yet bumped).
  try {
    db.exec("BEGIN");
    try {
      applyMigrations(db, currentVersion);
      db.exec("COMMIT");
    } catch (err) {
      db.exec("ROLLBACK");
      throw err;
    }
  } finally {
    if (fkOff) db.exec("PRAGMA foreign_keys = ON");
  }
}

/**
 * v58 (sub-folders): a "/" in a folder name becomes "-", because a folder
 * path joins the names with "/". A name that then clashes (case-insensitive)
 * gets a suffix " (2)", " (3)" and so on. The oldest folder keeps its name.
 */
function replaceSlashInFolderNames(db: DatabaseSync): void {
  const rows = db
    .prepare("SELECT id, name FROM meeting_folders ORDER BY created_at, id")
    .all() as { id: string; name: string }[];
  const taken = new Set(
    rows.filter((r) => !r.name.includes("/")).map((r) => r.name.toLowerCase()),
  );
  const rename = db.prepare("UPDATE meeting_folders SET name = ? WHERE id = ?");
  for (const row of rows) {
    if (!row.name.includes("/")) continue;
    const base = row.name.replaceAll("/", "-").trim() || "-";
    let name = base;
    for (let n = 2; taken.has(name.toLowerCase()); n++) {
      const suffix = ` (${n})`;
      name = `${Array.from(base)
        .slice(0, 60 - suffix.length)
        .join("")
        .trim()}${suffix}`;
    }
    taken.add(name.toLowerCase());
    rename.run(name, row.id);
  }
}

/**
 * Main's v17: replace the singleton sessions row with host-keyed rows so dev
 * and prod sessions coexist. Also invoked as a v19 repair for databases the
 * Remix prototype stamped v17 before this migration existed.
 */
function applyHostKeyedSessions(db: DatabaseSync): void {
  // Rebuild sessions table: replace singleton id=1 row with host-keyed rows
  // so dev (localhost:8787) and prod sessions can coexist without clobbering
  // each other.
  //
  // Backward compatibility: older released binaries still query this table by
  // `WHERE id = 1` and `INSERT ... ON CONFLICT(id)`. Dropping `id` outright
  // crashed those binaries with "no such column: id" whenever a user
  // downgraded. So we keep a nullable UNIQUE `id`: the default/prod host row
  // carries id=1 (what old binaries read/write), while `host` remains the
  // real key. Other hosts (e.g. dev) get NULL — SQLite treats multiple NULLs
  // as distinct, so the UNIQUE constraint still allows several host rows.
  const hasOldSessions = !!(db
    .prepare(
      "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'sessions'",
    )
    .get() as { name: string } | undefined);

  if (hasOldSessions) {
    db.exec(`
      CREATE TABLE sessions_new (
        id INTEGER UNIQUE,
        host TEXT PRIMARY KEY NOT NULL,
        token TEXT NOT NULL,
        refresh_token TEXT,
        expires_at INTEGER,
        issued_at INTEGER,
        user_id TEXT NOT NULL,
        email TEXT NOT NULL,
        name TEXT,
        image TEXT,
        updated_at INTEGER NOT NULL
      )
    `);
    // Preserve the existing session row (if any) under its stored host. The
    // default/prod host keeps id=1 so old binaries keep finding it.
    db.prepare(`
      INSERT OR IGNORE INTO sessions_new
        (id, host, token, refresh_token, expires_at, issued_at, user_id, email, name, image, updated_at)
      SELECT
        CASE WHEN COALESCE(NULLIF(host, ''), ?) = ? THEN 1 ELSE NULL END,
        COALESCE(NULLIF(host, ''), ?),
        token, refresh_token, expires_at, issued_at, user_id, email, name, image, updated_at
      FROM sessions
    `).run(DEFAULT_CLOUD_URL, DEFAULT_CLOUD_URL, DEFAULT_CLOUD_URL);
    db.exec("DROP TABLE sessions");
    db.exec("ALTER TABLE sessions_new RENAME TO sessions");
  } else {
    db.exec(`
      CREATE TABLE sessions (
        id INTEGER UNIQUE,
        host TEXT PRIMARY KEY NOT NULL,
        token TEXT NOT NULL,
        refresh_token TEXT,
        expires_at INTEGER,
        issued_at INTEGER,
        user_id TEXT NOT NULL,
        email TEXT NOT NULL,
        name TEXT,
        image TEXT,
        updated_at INTEGER NOT NULL
      )
    `);
  }
}

function tableExists(db: DatabaseSync, name: string): boolean {
  return !!(db
    .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?")
    .get(name) as { name: string } | undefined);
}

function hasColumn(db: DatabaseSync, table: string, column: string): boolean {
  return (
    db.prepare(`PRAGMA table_info(${table})`).all() as { name: string }[]
  ).some((col) => col.name === column);
}

function applyMigrations(db: DatabaseSync, currentVersion: number): void {
  if (currentVersion < 1) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);

    db.exec(`
      CREATE TABLE IF NOT EXISTS api_keys (
        provider TEXT PRIMARY KEY,
        key TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);

    db.exec(`
      CREATE TABLE IF NOT EXISTS model_configs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        provider TEXT NOT NULL,
        model_id TEXT NOT NULL,
        model_name TEXT NOT NULL,
        type TEXT NOT NULL CHECK(type IN ('voice', 'llm')),
        is_default INTEGER NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        UNIQUE(provider, model_id, type)
      )
    `);
  }

  if (currentVersion < 2) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS transcription_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        raw_text TEXT NOT NULL,
        cleaned_text TEXT,
        voice_provider TEXT NOT NULL,
        voice_model TEXT NOT NULL,
        llm_provider TEXT,
        llm_model TEXT,
        duration_ms INTEGER NOT NULL DEFAULT 0,
        audio_duration_ms INTEGER NOT NULL DEFAULT 0,
        input_tokens INTEGER NOT NULL DEFAULT 0,
        output_tokens INTEGER NOT NULL DEFAULT 0,
        cost_usd REAL NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
  }

  if (currentVersion < 3) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS dictionary (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        key TEXT NOT NULL UNIQUE,
        value TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
  }

  if (currentVersion < 4) {
    // Add usage_count to dictionary
    try {
      db.exec(
        "ALTER TABLE dictionary ADD COLUMN usage_count INTEGER NOT NULL DEFAULT 0",
      );
    } catch {
      // Column may already exist
    }
  }

  if (currentVersion < 5) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS format_rules (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        app_pattern TEXT NOT NULL,
        label TEXT NOT NULL,
        instructions TEXT NOT NULL,
        is_default INTEGER NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);

    // Seed default format rules
    const count = db
      .prepare("SELECT COUNT(*) as c FROM format_rules")
      .get() as { c: number };
    if (count.c === 0) {
      const stmt = db.prepare(
        "INSERT INTO format_rules (app_pattern, label, instructions, is_default) VALUES (?, ?, ?, ?)",
      );
      for (const rule of DEFAULT_FORMAT_RULES) {
        stmt.run(rule.pattern, rule.label, rule.instructions, 1);
      }
    }
  }

  if (currentVersion < 6) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS vocabulary (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        term TEXT NOT NULL UNIQUE,
        notes TEXT,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
  }

  if (currentVersion < 7) {
    // Add validation status to api_keys
    try {
      db.exec(
        "ALTER TABLE api_keys ADD COLUMN status TEXT NOT NULL DEFAULT 'unknown'",
      );
    } catch {
      // Column may already exist
    }
  }

  if (currentVersion < 8) {
    const updateStmt = db.prepare(
      "UPDATE format_rules SET instructions = ?, updated_at = datetime('now') WHERE app_pattern = ? AND label = ? AND instructions = ? AND is_default = 1",
    );

    for (let i = 0; i < LEGACY_DEFAULT_FORMAT_RULES.length; i += 1) {
      const legacy = LEGACY_DEFAULT_FORMAT_RULES[i];
      const next = DEFAULT_FORMAT_RULES[i];
      updateStmt.run(
        next.instructions,
        legacy.pattern,
        legacy.label,
        legacy.instructions,
      );
    }
  }

  if (currentVersion < 9) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS sessions (
        id INTEGER PRIMARY KEY CHECK(id = 1),
        token TEXT NOT NULL,
        refresh_token TEXT,
        expires_at INTEGER,
        issued_at INTEGER,
        user_id TEXT NOT NULL,
        email TEXT NOT NULL,
        name TEXT,
        image TEXT,
        host TEXT NOT NULL,
        updated_at INTEGER NOT NULL
      )
    `);
  }

  if (currentVersion < 10) {
    db.exec(
      `UPDATE model_configs
         SET model_name = replace(model_name, 'Freestyle Cloud', 'Freestyle Transcribe')
       WHERE provider = 'freestyle-cloud' AND model_name LIKE 'Freestyle Cloud%'`,
    );
  }

  if (currentVersion < 11) {
    // Only untouched default rules migrate; user-edited patterns are left alone.
    const updateStmt = db.prepare(
      "UPDATE format_rules SET app_pattern = ?, updated_at = datetime('now') WHERE app_pattern = ? AND label = ? AND is_default = 1",
    );
    for (const { label, oldPattern } of V11_DEFAULT_PATTERN_UPDATES) {
      const next = DEFAULT_FORMAT_RULES.find((r) => r.label === label);
      if (next) updateStmt.run(next.pattern, oldPattern, label);
    }
  }

  if (currentVersion < 12) {
    // The tone system replaces per-app format rules. Preserve any custom rules
    // the user created (as a settings backup) and drop the legacy table.
    try {
      const customRules = db
        .prepare(
          "SELECT * FROM format_rules WHERE is_default = 0 ORDER BY id ASC",
        )
        .all() as Record<string, unknown>[];

      if (customRules.length > 0) {
        db.prepare(
          `INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))
           ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')`,
        ).run("legacy_format_rules_backup", JSON.stringify(customRules));
      }

      db.exec("DROP TABLE IF EXISTS format_rules");
    } catch {
      // Older or partially migrated databases may not have the table anymore.
    }
  }

  if (currentVersion < 13) {
    // Soniox was removed as a transcription provider. Drop its stored API key
    // and any model configs. If it was the default voice model, clearing the
    // rows leaves no default and the models UI prompts the user to pick a
    // supported one (transcribe returns a clear "No voice model configured").
    try {
      db.exec("DELETE FROM api_keys WHERE provider = 'soniox'");
      db.exec("DELETE FROM model_configs WHERE provider = 'soniox'");
    } catch {
      // Older or partially migrated databases may not have these tables yet.
    }
  }

  if (currentVersion < 14) {
    // The hosted cleanup model stopped being a standalone LLM option here.
    // Drop those legacy llm model configs; if one was the default, also turn
    // off the cleanup toggle since no usable cleanup model remains selected.
    // (v22 below finishes the job by dropping the voice rows too.)
    try {
      const legacyDefault = db
        .prepare(
          "SELECT id FROM model_configs WHERE type = 'llm' AND is_default = 1 AND provider = 'freestyle-cloud' LIMIT 1",
        )
        .get();
      if (legacyDefault) {
        db.prepare(
          `INSERT INTO settings (key, value, updated_at) VALUES ('llm_cleanup', 'false', datetime('now'))
           ON CONFLICT(key) DO UPDATE SET value = 'false', updated_at = datetime('now')`,
        ).run();
      }
      db.exec(
        "DELETE FROM model_configs WHERE provider = 'freestyle-cloud' AND type = 'llm'",
      );
    } catch {
      // Older or partially migrated databases may not have these tables yet.
    }
  }

  if (currentVersion < 15) {
    // Persist how many words post-processing changed per session so the stats
    // sidebar can aggregate "AI fixes" in SQL. Backfill existing rows from the
    // stored raw/cleaned pair; rows without cleanup stay at 0.
    try {
      db.exec(
        "ALTER TABLE transcription_history ADD COLUMN fixes_count INTEGER NOT NULL DEFAULT 0",
      );
    } catch {
      // Column may already exist
    }
    const rows = db
      .prepare(
        "SELECT id, raw_text, cleaned_text FROM transcription_history WHERE cleaned_text IS NOT NULL",
      )
      .all() as { id: number; raw_text: string; cleaned_text: string }[];
    const update = db.prepare(
      "UPDATE transcription_history SET fixes_count = ? WHERE id = ?",
    );
    for (const row of rows) {
      update.run(countFixes(row.raw_text, row.cleaned_text), row.id);
    }
  }

  if (currentVersion < 16) {
    // Repair pass for v15: a dev-server restart mid-edit could stamp the DB
    // as v15 without the column actually existing. Re-ensure the column and
    // recompute the backfill; both steps are idempotent.
    const hasColumn = (
      db.prepare("PRAGMA table_info(transcription_history)").all() as {
        name: string;
      }[]
    ).some((col) => col.name === "fixes_count");
    if (!hasColumn) {
      db.exec(
        "ALTER TABLE transcription_history ADD COLUMN fixes_count INTEGER NOT NULL DEFAULT 0",
      );
    }
    const rows = db
      .prepare(
        "SELECT id, raw_text, cleaned_text FROM transcription_history WHERE cleaned_text IS NOT NULL",
      )
      .all() as { id: number; raw_text: string; cleaned_text: string }[];
    const update = db.prepare(
      "UPDATE transcription_history SET fixes_count = ? WHERE id = ?",
    );
    for (const row of rows) {
      update.run(countFixes(row.raw_text, row.cleaned_text), row.id);
    }
  }

  if (currentVersion < 17) {
    applyHostKeyedSessions(db);
  }

  if (currentVersion < 18) {
    // Durable outbox for cloud preference syncs. Each cloud field has at most
    // one pending row (PRIMARY KEY): since the cloud replaces a field wholesale
    // on PUT, only the newest value per field needs to be sent, so a burst of
    // offline edits collapses to a single row. `payload` is the JSON partial
    // PUT patch; `next_attempt_at` gates retry backoff.
    db.exec(`
      CREATE TABLE IF NOT EXISTS sync_outbox (
        cloud_field     TEXT PRIMARY KEY,
        payload         TEXT NOT NULL,
        updated_at      TEXT NOT NULL DEFAULT (datetime('now')),
        next_attempt_at TEXT NOT NULL DEFAULT (datetime('now')),
        attempts        INTEGER NOT NULL DEFAULT 0,
        last_error      TEXT
      )
    `);
  }

  if (currentVersion < 20) {
    const sessionsCols = db.prepare("PRAGMA table_info(sessions)").all() as {
      name: string;
      pk: number;
    }[];
    if (
      sessionsCols.length > 0 &&
      !sessionsCols.some((col) => col.name === "host" && col.pk > 0)
    ) {
      applyHostKeyedSessions(db);
    }

    // Remix: chat threads (UIMessage JSON verbatim — the AI SDK owns the
    // shape) and one row per write into the user's document, which powers
    // Revert and the history view. The cloud stores none of this.
    db.exec(`
      CREATE TABLE IF NOT EXISTS remix_threads (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        last_active_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
    db.exec(`
      CREATE TABLE IF NOT EXISTS remix_messages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        thread_id INTEGER NOT NULL REFERENCES remix_threads(id) ON DELETE CASCADE,
        message_id TEXT NOT NULL,
        ui_message TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        UNIQUE(thread_id, message_id)
      )
    `);
    db.exec(`
      CREATE TABLE IF NOT EXISTS remix_runs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        thread_id INTEGER REFERENCES remix_threads(id) ON DELETE SET NULL,
        lane TEXT NOT NULL CHECK(lane IN ('transform','agent')),
        instruction TEXT NOT NULL,
        before_text TEXT,
        after_text TEXT NOT NULL,
        app_name TEXT,
        llm_provider TEXT,
        llm_model TEXT,
        input_tokens INTEGER NOT NULL DEFAULT 0,
        output_tokens INTEGER NOT NULL DEFAULT 0,
        cost_usd REAL NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
    // The feature shipped briefly under "commands"; carry those settings over
    // so nobody loses a configured hotkey to the rename.
    db.exec(`
      INSERT INTO settings (key, value, updated_at)
        SELECT 'remix_hotkey', value, datetime('now') FROM settings WHERE key = 'command_hotkey'
        ON CONFLICT(key) DO NOTHING
    `);
    db.exec(`
      INSERT INTO settings (key, value, updated_at)
        SELECT 'remix_enabled', value, datetime('now') FROM settings WHERE key = 'commands_enabled'
        ON CONFLICT(key) DO NOTHING
    `);
    db.exec(
      "DELETE FROM settings WHERE key IN ('command_hotkey', 'commands_enabled')",
    );
    // Dismissals for in-app dialogs/banners (changelogs, feature prompts).
    // Presence of a key means the corresponding UI has been dismissed and
    // should not be shown again. Stored alongside settings in this server's
    // SQLite DB.
    db.exec(`
      CREATE TABLE IF NOT EXISTS dismissed_notifications (
        key          TEXT PRIMARY KEY,
        dismissed_at TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
  }

  if (currentVersion < 21) {
    // Indexes for the transcription hot path and history/stats queries, which
    // were previously full table scans + filesort:
    //   - transcription_history(created_at): the list view orders by it, the
    //     /daily and /stats endpoints range-scan it, and retention deletes
    //     `WHERE created_at < ?`. Grows unbounded with dictation volume.
    //   - model_configs(type, is_default): getDefaultModels() looks up the
    //     default voice + llm model on every transcription.
    // Guarded on table existence: some databases reach this migration stamped
    // at an intermediate version without the base tables (e.g. prototype/merge
    // lineages that skipped v1/v2), and CREATE INDEX on a missing table throws.
    if (tableExists(db, "transcription_history")) {
      db.exec(
        "CREATE INDEX IF NOT EXISTS idx_transcription_history_created_at ON transcription_history(created_at)",
      );
    }
    if (tableExists(db, "model_configs")) {
      db.exec(
        "CREATE INDEX IF NOT EXISTS idx_model_configs_type_default ON model_configs(type, is_default)",
      );
    }
  }

  if (currentVersion < 27) {
    // The hosted "freestyle-cloud" provider is gone. Databases from an install
    // that ever signed in still carry its model_configs rows — and the v14
    // migration deliberately left the *voice* row as the default. Those rows
    // now name a provider no registry can resolve, which would fail every
    // dictation with "No transcription provider for: freestyle-cloud" and show
    // a phantom entry in the model picker. Drop them and re-point any default
    // they held at a local engine.
    if (tableExists(db, "model_configs")) {
      const wasCleanupDefault = !!(db
        .prepare(
          "SELECT 1 FROM model_configs WHERE provider = 'freestyle-cloud' AND type = 'llm' AND is_default = 1",
        )
        .get() as { 1: number } | undefined);
      const wasVoiceDefault = !!(db
        .prepare(
          "SELECT 1 FROM model_configs WHERE provider = 'freestyle-cloud' AND type = 'voice' AND is_default = 1",
        )
        .get() as { 1: number } | undefined);

      db.exec("DELETE FROM model_configs WHERE provider = 'freestyle-cloud'");

      // Cleanup ran on the hosted model; with it gone there is nothing to clean
      // up with until the user picks a local/BYOK model, so turn the stage off
      // rather than leave it pointing at nothing.
      if (wasCleanupDefault) {
        db.exec(
          `INSERT INTO settings (key, value, updated_at) VALUES ('llm_cleanup', 'false', datetime('now'))
           ON CONFLICT(key) DO UPDATE SET value = 'false', updated_at = datetime('now')`,
        );
      }

      // Hand the voice default to whichever local engine this machine already
      // has configured. If neither is set up, leave no default: transcribe
      // then answers "No voice model configured. Go to Settings > Models to
      // add one." rather than failing on a provider that cannot be resolved.
      if (wasVoiceDefault) {
        const local = db
          .prepare(
            `SELECT id FROM model_configs
             WHERE type = 'voice' AND provider IN ('local-mlx', 'local-whisper')
             ORDER BY created_at DESC LIMIT 1`,
          )
          .get() as { id: number } | undefined;
        if (local) {
          db.exec(
            "UPDATE model_configs SET is_default = 0 WHERE type = 'voice'",
          );
          db.prepare(
            "UPDATE model_configs SET is_default = 1 WHERE id = ?",
          ).run(local.id);
        }
      }
    }
  }

  if (currentVersion < 28) {
    // Pre-fork telemetry and cloud-sync were fully removed from source (see
    // the v13 soniox and v27 freestyle-cloud purges above), but the *data*
    // they wrote to `settings` outlived the code: a real PostHog device id
    // and linked-user id, plus a real cloud account id and timezone, all
    // copied forward from the pre-fork `Freestyle` install during the data
    // migration. Nothing in this build can produce these keys again, so
    // purge them once and for all.
    //
    // Scoped to exactly the `posthog_*` / `cloud_synced_*` prefixes: keys
    // that merely look related (`analytics_last_version`,
    // `cloud_prefs_backfilled`, `freestyle_cloud_panel_expanded`) are
    // deliberately left alone, since they are outside what this cleanup
    // targets. Guarded on table existence for the same reason as the v21
    // indexes above: some databases reach this migration stamped at an
    // intermediate version without every base table present.
    if (tableExists(db, "settings")) {
      db.exec(
        "DELETE FROM settings WHERE key LIKE 'posthog\\_%' ESCAPE '\\' OR key LIKE 'cloud\\_synced\\_%' ESCAPE '\\'",
      );
    }
  }

  if (currentVersion < 29) {
    // Meeting Mode: dual-channel meeting recordings (mic + system audio),
    // their transcript segments, and one summary per meeting. Audio lives on
    // disk under `audio_dir` (userData/meetings/<id>/); the DB holds only
    // metadata and text. `status` walks the pipeline recording → recorded →
    // transcribing → transcribed → summarized, with 'interrupted' stamped by
    // the boot-time orphan sweep for rows a crash left in 'recording', and
    // 'failed' terminal with `error` populated.
    db.exec(`
      CREATE TABLE IF NOT EXISTS meetings (
        id TEXT PRIMARY KEY,
        title TEXT,
        started_at INTEGER,
        ended_at INTEGER,
        duration_ms INTEGER,
        status TEXT NOT NULL CHECK(status IN (
          'recording','interrupted','recorded','transcribing',
          'transcribed','summarized','failed'
        )),
        audio_dir TEXT,
        stt_provider TEXT,
        stt_model TEXT,
        error TEXT,
        created_at INTEGER
      )
    `);
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_segments (
        id TEXT PRIMARY KEY,
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        source TEXT NOT NULL CHECK(source IN ('mic','system')),
        idx INTEGER,
        start_ms INTEGER,
        end_ms INTEGER,
        text TEXT,
        status TEXT
      )
    `);
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_summaries (
        meeting_id TEXT PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE,
        markdown TEXT,
        llm_provider TEXT,
        llm_model TEXT,
        input_tokens INTEGER,
        output_tokens INTEGER,
        cost_usd REAL,
        created_at INTEGER
      )
    `);
    // Segments are always fetched per meeting, ordered by idx.
    db.exec(
      "CREATE INDEX IF NOT EXISTS idx_meeting_segments_meeting_id ON meeting_segments(meeting_id)",
    );
    // The list view orders meetings newest-first.
    db.exec(
      "CREATE INDEX IF NOT EXISTS idx_meetings_created_at ON meetings(created_at)",
    );
  }

  if (currentVersion < 30) {
    // Meeting diarization Phase 1 (specs/meeting-diarization.md): nullable
    // per-segment speaker label for the system channel only. NULL means "not
    // diarized" — renders as "Them", identical to pre-migration behavior.
    // Never populated for source='mic'. Stores a locale-neutral numeral as
    // text ("1", "2", ...), not the formatted "Them N" string — see §6 of
    // the spec for why.
    db.exec(`ALTER TABLE meeting_segments ADD COLUMN speaker_label TEXT`);
  }

  if (currentVersion < 31) {
    // Meeting transcription quality Phase A2
    // (specs/meeting-transcription-quality.md §3.2): resolved (or user-set)
    // transcription language for the meeting, pinned once and reused by
    // every later job for the same meeting (including re-transcribe) until
    // the user edits it. NULL means "not yet resolved" (falls back to
    // per-chunk auto, or triggers resolution on the next transcribe run).
    db.exec(`ALTER TABLE meetings ADD COLUMN language TEXT`);
  }

  if (currentVersion < 32) {
    // Meeting transcription quality Phase C
    // (specs/meeting-transcription-quality.md §6.1): LLM-corrected segment
    // text, separate from `text` so the raw ASR output is never destroyed.
    // NULL means "not enhanced" (or Enhance ran and left this segment
    // unchanged — the LLM's JSON response omits unchanged segments, §6.3).
    db.exec(`ALTER TABLE meeting_segments ADD COLUMN enhanced_text TEXT`);
  }

  if (currentVersion < 33) {
    // Meeting speaker naming (specs/meeting-speaker-naming.md): per-meeting
    // name/merge mapping over diarization's speaker_label index. Never
    // touches meeting_segments.speaker_label — a row here is a *mapping*,
    // not a rewrite. display_name is the only column the app treats as "the
    // name"; suggested_name/suggested_evidence are LLM evidence, read only
    // by the naming dialog, never auto-applied. merged_into, when set, is
    // another speaker_label in the same meeting whose display_name/segments
    // this row's segments should be attributed to; NULL = not merged.
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_speakers (
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        speaker_label TEXT NOT NULL,
        display_name TEXT,
        suggested_name TEXT,
        suggested_evidence TEXT,
        merged_into TEXT,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (meeting_id, speaker_label)
      )
    `);

    // Meeting Speaker Naming (specs/meeting-speaker-naming.md §3.4, amended
    // 2026-08-27 sign-off point 1): free-text per-meeting context, editable
    // anytime from the meeting detail UI. Feeds both the name-suggestion
    // prompt (§5.2) and the summarize prompt (§9.3) as optional evidence —
    // never required, never validated against transcript content. NULL by
    // default; unset is the common case and must produce a byte-identical
    // prompt to a meeting with no context (§5.2, §9.3).
    db.exec(`ALTER TABLE meetings ADD COLUMN context TEXT`);
  }

  if (currentVersion < 34) {
    // Speaker-suggestion evidence hardening (real-E2E finding on meeting
    // 8e6aea86: role-inference suggestions violated the naming prompt's own
    // no-guessing rule). Two additions, both on `meeting_speakers`:
    //
    // suggested_kind: "name" | "role" | NULL. The LLM's `speakers` block
    // entries now carry a `kind` alongside `name`/`evidence` — "name" when
    // grounded in self-identifying or addressed-as evidence, "role" for a
    // role/descriptor guess explicitly marked as not a confirmed name
    // (the speaker-suggestion block of the identify-speakers node). NULL for rows written
    // before this migration, or when the LLM omitted the field — treated as
    // "name" at read time for backward compatibility, matching the
    // pre-hardening contract.
    //
    // confirmed_at: set only by a human-initiated PATCH
    // (routes/meetings.ts's speakers PATCH handler) that writes
    // display_name and/or merged_into — never by Enhance's suggestion
    // upsert. Distinguishes "a user confirmed something about this speaker"
    // from "any row touch," which `updated_at` conflates: before this
    // column existed, `latestSpeakerUpdate` (§9.2's summary staleness hint)
    // read MAX(updated_at) across all rows, so a fresh Enhance run's
    // suggestion-only writes falsely marked an unrelated, already-generated
    // summary as stale. `latestSpeakerUpdate` now reads MAX(confirmed_at).
    db.exec(`ALTER TABLE meeting_speakers ADD COLUMN suggested_kind TEXT`);
    db.exec(`ALTER TABLE meeting_speakers ADD COLUMN confirmed_at INTEGER`);
  }

  if (currentVersion < 35) {
    // Custom local MLX speech models (specs/custom-mlx-models.md §5.1). One
    // row per Hugging Face repo the user added. `revision` and `files_json`
    // describe the downloaded snapshot: the completeness check (§8) compares
    // the files on disk with them. `id` is "custom--<org>--<name>", so it
    // never holds a "/" and never equals a curated id.
    db.exec(`
      CREATE TABLE IF NOT EXISTS custom_mlx_models (
        id            TEXT PRIMARY KEY,
        hf_id         TEXT NOT NULL UNIQUE,
        display_name  TEXT NOT NULL,
        family        TEXT NOT NULL,
        model_type    TEXT,
        total_bytes   INTEGER NOT NULL,
        revision      TEXT NOT NULL,
        files_json    TEXT NOT NULL,
        added_at      TEXT NOT NULL DEFAULT (datetime('now'))
      )
    `);
    // Two ids that differ only in case share one cache dir on a
    // case-insensitive volume, so a racing add must not insert both.
    db.exec(
      `CREATE UNIQUE INDEX IF NOT EXISTS idx_custom_mlx_models_hf_id_lower ON custom_mlx_models(lower(hf_id))`,
    );
  }

  if (currentVersion < 36) {
    // Own servers (specs/model-picker-groups.md section 6). One table for the
    // user's own OpenAI-compatible servers. The three old URL settings and the
    // `omlx` and `local-llm` model rows move into it. One way: an older build
    // has no `server` provider (rule M7).
    migrateOwnServers(db, (name) => tableExists(db, name));
  }

  if (currentVersion < 37) {
    // Meeting transcription v2 phase 4 (specs/meeting-transcription-v2.md
    // §3.4): the diarizer's raw turns, persisted when diarization runs so
    // the measurement can count chunks that overlap more than one turn
    // (multiTurnChunks, §7.4) and a re-transcribe can label again without
    // spending diarizer time. The OLD order (before phase 4) never stored
    // turns, only the derived speaker_label — those meetings have no rows
    // here and the metric reports null, exactly as before.
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_diarizer_turns (
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        idx INTEGER NOT NULL,
        speaker_id TEXT NOT NULL,
        start_ms INTEGER NOT NULL,
        end_ms INTEGER NOT NULL,
        PRIMARY KEY (meeting_id, idx)
      )
    `);
  }

  if (currentVersion < 38 && tableExists(db, "transcription_history")) {
    // History search with FTS5 (specs/under-the-hood.md, item 7). The trigram
    // tokenizer matches any substring of 3 or more characters. The table has
    // no copy of the text: it reads the columns from `transcription_history`.
    // The triggers keep the index in step with every insert, update and
    // delete. The 'rebuild' command fills the index from the existing rows.
    db.exec(`
      CREATE VIRTUAL TABLE IF NOT EXISTS transcription_history_fts USING fts5(
        raw_text,
        cleaned_text,
        voice_model,
        content='transcription_history',
        content_rowid='id',
        tokenize='trigram'
      )
    `);
    db.exec(`
      CREATE TRIGGER IF NOT EXISTS transcription_history_fts_ai
      AFTER INSERT ON transcription_history BEGIN
        INSERT INTO transcription_history_fts(rowid, raw_text, cleaned_text, voice_model)
        VALUES (new.id, new.raw_text, new.cleaned_text, new.voice_model);
      END
    `);
    db.exec(`
      CREATE TRIGGER IF NOT EXISTS transcription_history_fts_ad
      AFTER DELETE ON transcription_history BEGIN
        INSERT INTO transcription_history_fts(transcription_history_fts, rowid, raw_text, cleaned_text, voice_model)
        VALUES ('delete', old.id, old.raw_text, old.cleaned_text, old.voice_model);
      END
    `);
    db.exec(`
      CREATE TRIGGER IF NOT EXISTS transcription_history_fts_au
      AFTER UPDATE ON transcription_history BEGIN
        INSERT INTO transcription_history_fts(transcription_history_fts, rowid, raw_text, cleaned_text, voice_model)
        VALUES ('delete', old.id, old.raw_text, old.cleaned_text, old.voice_model);
        INSERT INTO transcription_history_fts(rowid, raw_text, cleaned_text, voice_model)
        VALUES (new.id, new.raw_text, new.cleaned_text, new.voice_model);
      END
    `);
    db.exec(
      `INSERT INTO transcription_history_fts(transcription_history_fts) VALUES('rebuild')`,
    );
  }

  if (currentVersion < 39 && tableExists(db, "meetings")) {
    // Calendar link (specs/calendar-eventkit.md). One linked event per
    // meeting, so columns, not a table. `calendar_attendees` holds a JSON
    // array of {name, email, isOrganizer}. Old rows keep NULL.
    db.exec(`ALTER TABLE meetings ADD COLUMN calendar_event_id TEXT`);
    db.exec(`ALTER TABLE meetings ADD COLUMN calendar_title TEXT`);
    db.exec(`ALTER TABLE meetings ADD COLUMN calendar_start INTEGER`);
    db.exec(`ALTER TABLE meetings ADD COLUMN calendar_end INTEGER`);
    db.exec(`ALTER TABLE meetings ADD COLUMN calendar_url TEXT`);
    db.exec(`ALTER TABLE meetings ADD COLUMN calendar_attendees TEXT`);
  }

  if (currentVersion < 40) {
    // Remix is gone. Children go first. Migration 20 stays as written: it
    // still creates the three tables on the way up, and this step drops them.
    db.exec(`
      DROP TABLE IF EXISTS remix_messages;
      DROP TABLE IF EXISTS remix_runs;
      DROP TABLE IF EXISTS remix_threads;
    `);
    if (tableExists(db, "settings")) {
      db.exec(
        `DELETE FROM settings WHERE key IN ('remix_hotkey', 'remix_bar_enabled', 'remix_enabled')`,
      );
    }
  }

  if (currentVersion < 40 && tableExists(db, "meetings")) {
    // LLM call record (specs/meeting-enhance-agentic.md 7.4). Six tables, all
    // scope-generic: a run names its scope (`scope`, `scope_id`). Only
    // `llm_runs.meeting_id` is a meeting column. It is the cascade root, so a
    // meeting delete removes the runs, and the other five tables follow. A link
    // has no FK to a segment, speaker or summary: it stores a string key. No
    // DEFAULT and no CHECK on enum columns: the recorder writes every column.
    db.exec(`
      CREATE TABLE IF NOT EXISTS llm_runs (
        id TEXT PRIMARY KEY,
        scope TEXT NOT NULL,
        scope_id TEXT NOT NULL,
        meeting_id TEXT REFERENCES meetings(id) ON DELETE CASCADE,
        kind TEXT NOT NULL, started_by TEXT NOT NULL, status TEXT NOT NULL,
        graph_version INTEGER NOT NULL, input_hash TEXT, resume_count INTEGER NOT NULL,
        result_json TEXT,
        lost_records INTEGER NOT NULL,
        error_kind TEXT, error_detail TEXT,
        started_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, finished_at INTEGER
      );
      CREATE INDEX IF NOT EXISTS idx_llm_runs_meeting ON llm_runs(meeting_id, started_at);
      CREATE INDEX IF NOT EXISTS idx_llm_runs_scope ON llm_runs(scope, scope_id, started_at);
      CREATE INDEX IF NOT EXISTS idx_llm_runs_open ON llm_runs(status) WHERE status = 'running';
      CREATE TABLE IF NOT EXISTS llm_run_steps (
        run_id TEXT NOT NULL REFERENCES llm_runs(id) ON DELETE CASCADE,
        step_key TEXT NOT NULL,
        node TEXT NOT NULL,
        seq INTEGER NOT NULL,
        status TEXT NOT NULL,
        attempts INTEGER NOT NULL,
        error_kind TEXT, error_detail TEXT, started_at INTEGER, finished_at INTEGER,
        PRIMARY KEY (run_id, step_key)
      );
      CREATE TABLE IF NOT EXISTS llm_calls (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        run_id TEXT NOT NULL REFERENCES llm_runs(id) ON DELETE CASCADE,
        scope TEXT NOT NULL, scope_id TEXT NOT NULL,
        step_key TEXT NOT NULL, node TEXT NOT NULL,
        attempt INTEGER NOT NULL, retry_reason TEXT,
        provider TEXT, requested_model TEXT, served_model TEXT,
        messages_json TEXT NOT NULL,
        schema_name TEXT NOT NULL, schema_version INTEGER NOT NULL, schema_json TEXT NOT NULL,
        params_json TEXT NOT NULL,
        raw_text TEXT, parsed_json TEXT,
        finish_unified TEXT, finish_raw TEXT,
        input_tokens INTEGER, output_tokens INTEGER, reasoning_tokens INTEGER, cached_tokens INTEGER,
        reasoning_chars INTEGER, queued_ms INTEGER, latency_ms INTEGER,
        error_kind TEXT, error_detail TEXT,
        started_at INTEGER NOT NULL, finished_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_llm_calls_run ON llm_calls(run_id, step_key, attempt);
      CREATE INDEX IF NOT EXISTS idx_llm_calls_scope ON llm_calls(scope, scope_id, started_at);
      CREATE TABLE IF NOT EXISTS llm_call_links (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        call_id INTEGER NOT NULL REFERENCES llm_calls(id) ON DELETE CASCADE,
        scope TEXT NOT NULL, scope_id TEXT NOT NULL,
        target_type TEXT NOT NULL,
        target_id TEXT NOT NULL,
        seq INTEGER NOT NULL,
        outcome TEXT NOT NULL,
        reason TEXT,
        applied_text TEXT,
        verdict_json TEXT, created_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_llm_call_links_target ON llm_call_links(scope, scope_id, target_type, target_id);
      CREATE INDEX IF NOT EXISTS idx_llm_call_links_call ON llm_call_links(call_id);
      CREATE UNIQUE INDEX IF NOT EXISTS uq_llm_call_links ON llm_call_links(call_id, target_type, target_id, seq);
      CREATE TABLE IF NOT EXISTS llm_checkpoints (
        thread_id TEXT NOT NULL REFERENCES llm_runs(id) ON DELETE CASCADE,
        checkpoint_ns TEXT NOT NULL, checkpoint_id TEXT NOT NULL,
        parent_checkpoint_id TEXT, type TEXT, checkpoint BLOB, metadata BLOB,
        PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id)
      );
      CREATE TABLE IF NOT EXISTS llm_checkpoint_writes (
        thread_id TEXT NOT NULL REFERENCES llm_runs(id) ON DELETE CASCADE,
        checkpoint_ns TEXT NOT NULL, checkpoint_id TEXT NOT NULL,
        task_id TEXT NOT NULL, idx INTEGER NOT NULL,
        task_path TEXT NOT NULL, channel TEXT NOT NULL, type TEXT, value BLOB,
        PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id, task_id, idx)
      );
    `);
    // The validated summary object as JSON text. Older rows keep NULL.
    // ALTER has no IF NOT EXISTS, so test the column first.
    if (
      tableExists(db, "meeting_summaries") &&
      !hasColumn(db, "meeting_summaries", "summary_json")
    ) {
      db.exec(`ALTER TABLE meeting_summaries ADD COLUMN summary_json TEXT`);
    }
  }

  if (currentVersion < 41) {
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_folders (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL COLLATE NOCASE UNIQUE
          CHECK(length(name) BETWEEN 1 AND 60 AND name = trim(name)),
        description TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
      );
    `);
    if (tableExists(db, "meetings")) {
      if (!hasColumn(db, "meetings", "folder_id")) {
        db.exec(`ALTER TABLE meetings ADD COLUMN folder_id TEXT
          REFERENCES meeting_folders(id) ON DELETE RESTRICT`);
      }
      db.exec(
        "CREATE INDEX IF NOT EXISTS idx_meetings_folder_id ON meetings(folder_id)",
      );
    }
  }

  if (currentVersion < 42) {
    // Meeting tags (#231). A tag name is lowercase and trimmed. The
    // meeting_tags rows go away with their meeting. A tag row can stay
    // with no meeting.
    db.exec(`
      CREATE TABLE IF NOT EXISTS tags (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
          CHECK(length(name) BETWEEN 1 AND 40
            AND name = trim(name) AND name = lower(name)),
        created_at INTEGER NOT NULL
      );
    `);
    if (tableExists(db, "meetings")) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS meeting_tags (
          meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
          tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
          source TEXT NOT NULL CHECK(source IN ('llm', 'user')),
          created_at INTEGER NOT NULL,
          PRIMARY KEY (meeting_id, tag_id)
        );
        CREATE INDEX IF NOT EXISTS idx_meeting_tags_tag_id ON meeting_tags(tag_id);
      `);
    }
  }

  if (currentVersion < 43 && tableExists(db, "meetings")) {
    // Meeting search index (specs/local-semantic-search.md 3.2). Plain
    // tables only: the vec0 table needs the extension and is created at run
    // time (S12). meeting_chunks.id is the vec0 rowid; AUTOINCREMENT never
    // gives an id again (S11). The trigger records each deleted chunk id,
    // also on a meeting cascade, so the indexer can delete its vector (6.6).
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_chunks (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        ordinal INTEGER NOT NULL,
        segment_ids TEXT NOT NULL,
        char_start INTEGER NOT NULL,
        char_end INTEGER,
        start_ms INTEGER,
        end_ms INTEGER,
        token_estimate INTEGER NOT NULL,
        text_hash TEXT NOT NULL,
        model_id TEXT NOT NULL,
        created_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_meeting_chunks_meeting
        ON meeting_chunks(meeting_id, model_id, ordinal);
      CREATE TABLE IF NOT EXISTS meeting_chunk_gc (chunk_id INTEGER PRIMARY KEY);
      CREATE TRIGGER IF NOT EXISTS meeting_chunks_ad AFTER DELETE ON meeting_chunks
      BEGIN
        INSERT OR IGNORE INTO meeting_chunk_gc(chunk_id) VALUES (old.id);
      END;
      CREATE TABLE IF NOT EXISTS meeting_index_state (
        meeting_id TEXT PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE,
        model_id TEXT NOT NULL,
        source_hash TEXT NOT NULL,
        folder_key TEXT NOT NULL,
        chunk_count INTEGER NOT NULL,
        indexed_at INTEGER NOT NULL,
        error_kind TEXT,
        attempts INTEGER NOT NULL DEFAULT 0
      );
    `);
  }

  if (
    currentVersion < 44 &&
    tableExists(db, "meeting_summaries") &&
    !hasColumn(db, "meeting_summaries", "partial")
  ) {
    // 1 when Summarize repaired a cut answer: the summary can miss the last
    // items (PR #258). Older rows keep NULL, read as complete.
    db.exec(`ALTER TABLE meeting_summaries ADD COLUMN partial INTEGER`);
  }

  if (
    currentVersion < 45 &&
    tableExists(db, "meeting_chunks") &&
    !hasColumn(db, "meeting_chunks", "kind")
  ) {
    // What a search chunk holds (specs/local-semantic-search.md 3.2, #286):
    // transcript text, the meta text (title and tags) or summary text. The
    // UI shows the kind of a hit and opens the meeting at the right place.
    db.exec(
      `ALTER TABLE meeting_chunks ADD COLUMN kind TEXT NOT NULL DEFAULT 'transcript'
         CHECK(kind IN ('transcript', 'meta', 'summary'))`,
    );
  }

  if (
    currentVersion < 46 &&
    tableExists(db, "meeting_folders") &&
    !hasColumn(db, "meeting_folders", "color")
  ) {
    // Folder color: one name from the palette in folderColorSchema. NULL
    // means no color. Older folders keep NULL.
    db.exec(`ALTER TABLE meeting_folders ADD COLUMN color TEXT`);
  }

  if (
    currentVersion < 47 &&
    tableExists(db, "meetings") &&
    !hasColumn(db, "meetings", "retention_exempt")
  ) {
    // 1 = the audio retention sweep never deletes this meeting's audio (eval
    // gold meetings; the sweep deleted two of them on 2026-10-24).
    db.exec(
      `ALTER TABLE meetings ADD COLUMN retention_exempt INTEGER NOT NULL DEFAULT 0`,
    );
  }

  if (currentVersion < 48 && tableExists(db, "meetings")) {
    // Folder batch runs (specs/meeting-folder-batch.md). A new summary
    // replaces the row in meeting_summaries. The save copies the old row
    // here first, so the meeting keeps its previous summaries as versions.
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_summary_versions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        markdown TEXT,
        summary_json TEXT,
        llm_provider TEXT,
        llm_model TEXT,
        input_tokens INTEGER,
        output_tokens INTEGER,
        cost_usd REAL,
        created_at INTEGER,
        partial INTEGER,
        replaced_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_meeting_summary_versions_meeting
        ON meeting_summary_versions(meeting_id, id);
    `);
    // The confirmed speaker names that a re-transcribe could not keep, as a
    // JSON array of names. NULL means none. The meeting page shows them.
    if (!hasColumn(db, "meetings", "speaker_names_lost")) {
      db.exec(`ALTER TABLE meetings ADD COLUMN speaker_names_lost TEXT`);
    }
  }

  if (currentVersion < 49 && tableExists(db, "meeting_folders")) {
    // Done marks of the action items on the folder Overview
    // (specs/folder-project-page.md 2.3). item_key is a hash of the meeting
    // id and the normalized task, so a changed task text is a new, open item.
    db.exec(`
      CREATE TABLE IF NOT EXISTS folder_action_item_state (
        folder_id TEXT NOT NULL REFERENCES meeting_folders(id) ON DELETE CASCADE,
        item_key TEXT NOT NULL,
        done INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (folder_id, item_key)
      )
    `);
  }

  if (currentVersion < 50 && tableExists(db, "meeting_folders")) {
    // The saved "where things stand" text of a folder
    // (specs/folder-project-page.md 6). input_hash is the hash of the input
    // that the model read. A different hash now means the text is out of date.
    db.exec(`
      CREATE TABLE IF NOT EXISTS folder_standing (
        folder_id TEXT PRIMARY KEY REFERENCES meeting_folders(id) ON DELETE CASCADE,
        input_hash TEXT NOT NULL,
        bullets_json TEXT NOT NULL,
        generated_at INTEGER NOT NULL
      )
    `);
  }

  if (currentVersion < 51 && tableExists(db, "meetings")) {
    // When an Enhance run last ended well on the transcript. A run that finds
    // nothing to correct writes no `enhanced_text`, so the folder batch needs
    // this mark to know that the stage is done. A new transcript clears it.
    if (!hasColumn(db, "meetings", "enhanced_at")) {
      db.exec(`ALTER TABLE meetings ADD COLUMN enhanced_at INTEGER`);
    }
  }

  if (currentVersion < 52 && tableExists(db, "meetings")) {
    // Live mode fixes (issue #375). The chat of a live recording is saved with
    // the meeting, so the user can read it after Stop and after a page change.
    // `transcript_source` is "live" while the transcript comes from the live
    // loop. A full transcription clears it.
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_chat_messages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        role TEXT NOT NULL CHECK(role IN ('user','assistant')),
        content TEXT NOT NULL,
        cites_json TEXT,
        ms INTEGER,
        created_at INTEGER NOT NULL
      )
    `);
    db.exec(
      "CREATE INDEX IF NOT EXISTS idx_meeting_chat_messages_meeting ON meeting_chat_messages(meeting_id, id)",
    );
    if (!hasColumn(db, "meetings", "transcript_source")) {
      db.exec(`ALTER TABLE meetings ADD COLUMN transcript_source TEXT`);
    }
  }

  if (currentVersion < 53 && tableExists(db, "dictionary")) {
    // The Shortcuts feature (say X, write Y) is removed. Keep the words of the
    // user: copy each entry VALUE into the vocabulary as a term, then drop the
    // table. A value that is already a term (any letter case) is skipped, and
    // so is a value longer than the 200 character term limit of the
    // vocabulary routes. No notes. The step is safe to run again: with no
    // table, it does nothing.
    const rows = db
      .prepare("SELECT value FROM dictionary ORDER BY id ASC")
      .all() as { value: string }[];
    const seen = new Set(
      (
        db.prepare("SELECT term FROM vocabulary").all() as { term: string }[]
      ).map((r) => r.term.toLowerCase()),
    );
    const insert = db.prepare("INSERT INTO vocabulary (term) VALUES (?)");
    for (const { value } of rows) {
      const term = value.trim();
      if (!term || term.length > 200 || seen.has(term.toLowerCase())) continue;
      insert.run(term);
      seen.add(term.toLowerCase());
    }
    db.exec("DROP TABLE dictionary");
  }

  if (currentVersion < 54 && tableExists(db, "meeting_chunks")) {
    // BM25 channel of the meeting search (specs/meeting-chat-agent.md 7.4.1,
    // owner decision 2026-10-31): a CONTENTLESS FTS5 table with the word
    // tokenizer. It holds the index only and no copy of the chunk text. The
    // rowid is meeting_chunks.id. A meeting, folder or date filter is a join
    // with meeting_chunks (a contentless table cannot filter by a column).
    // If this SQLite has no FTS5, the table is not made and the search stays
    // dense only.
    try {
      db.exec(`
        CREATE VIRTUAL TABLE IF NOT EXISTS meeting_chunks_fts USING fts5(
          text, title,
          content='', contentless_delete=1,
          tokenize='unicode61 remove_diacritics 2'
        )
      `);
    } catch {
      // FTS5 is not available: the chat uses the dense channel only.
    }
  }

  if (currentVersion < 55 && tableExists(db, "meetings")) {
    // Chat threads and messages (specs/meeting-chat-agent.md 4.2). A thread
    // has a meeting, a folder, or neither (scope "all"). P1 uses meeting and
    // folder. A deleted meeting or folder removes its threads.
    db.exec(`
      CREATE TABLE IF NOT EXISTS chat_threads (
        id TEXT PRIMARY KEY,
        meeting_id TEXT REFERENCES meetings(id) ON DELETE CASCADE,
        folder_id TEXT REFERENCES meeting_folders(id) ON DELETE CASCADE,
        title TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        CHECK (NOT (meeting_id IS NOT NULL AND folder_id IS NOT NULL))
      );
      CREATE INDEX IF NOT EXISTS idx_chat_threads_scope
        ON chat_threads(meeting_id, folder_id, updated_at);
      CREATE TABLE IF NOT EXISTS chat_messages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        thread_id TEXT NOT NULL REFERENCES chat_threads(id) ON DELETE CASCADE,
        role TEXT NOT NULL CHECK(role IN ('user','assistant')),
        content TEXT NOT NULL,
        blocks_json TEXT,
        cites_json TEXT,
        trace_json TEXT,
        run_id TEXT,
        model_id TEXT,
        provider TEXT,
        ms INTEGER,
        created_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_chat_messages_thread
        ON chat_messages(thread_id, id);
    `);
  }

  if (currentVersion < 56 && tableExists(db, "meetings")) {
    // The item ledger of the Ask tool loop (specs/meeting-chat-agent.md
    // 11.10.3.1, D22). One item is one thing across the meetings of a folder.
    // A mark is one mention in one meeting. Marks are append only. A deleted
    // meeting removes its marks, and the items it first raised. The table
    // `ledger_meetings` records which meetings the writer has read, so the
    // backfill can resume and does not read a meeting with no items twice.
    db.exec(`
      CREATE TABLE IF NOT EXISTS ledger_items (
        id TEXT PRIMARY KEY,
        folder_id TEXT,
        kind TEXT NOT NULL CHECK(kind IN ('action','decision','question')),
        text TEXT NOT NULL,
        first_meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_ledger_items_folder
        ON ledger_items(folder_id, created_at);
      CREATE TABLE IF NOT EXISTS ledger_marks (
        id TEXT PRIMARY KEY,
        item_id TEXT NOT NULL REFERENCES ledger_items(id) ON DELETE CASCADE,
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        meeting_date INTEGER NOT NULL,
        status TEXT NOT NULL CHECK(status IN ('raised','open','done','dropped','changed')),
        owner TEXT,
        reason TEXT,
        blocked_by TEXT,
        quote TEXT NOT NULL,
        quote_start_ms INTEGER,
        quote_ok INTEGER NOT NULL,
        writer_model TEXT NOT NULL,
        written_at INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_ledger_marks_item
        ON ledger_marks(item_id, meeting_date);
      CREATE INDEX IF NOT EXISTS idx_ledger_marks_meeting
        ON ledger_marks(meeting_id);
      CREATE TABLE IF NOT EXISTS ledger_meetings (
        meeting_id TEXT PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE,
        writer_model TEXT NOT NULL,
        marks INTEGER NOT NULL,
        written_at INTEGER NOT NULL
      );
    `);
  }

  if (currentVersion < 57 && tableExists(db, "transcription_history")) {
    // Why a dictation kept its raw text: the cleanup model was not on the disk
    // (`model_missing`). NULL for every other row.
    const hasColumn = (
      db.prepare("PRAGMA table_info(transcription_history)").all() as {
        name: string;
      }[]
    ).some((col) => col.name === "cleanup_skipped");
    if (!hasColumn) {
      db.exec(
        "ALTER TABLE transcription_history ADD COLUMN cleanup_skipped TEXT",
      );
    }
  }

  if (
    currentVersion < 58 &&
    tableExists(db, "meeting_folders") &&
    !hasColumn(db, "meeting_folders", "parent_id")
  ) {
    // Sub-folders, 2 levels only. parent_id is NULL for a top-level folder.
    // A name is unique per parent (the top level is one parent), so the
    // column UNIQUE goes away. SQLite cannot drop a column constraint, so
    // rebuild the table. initSchema turned foreign keys off, so the DROP does
    // not delete the rows that refer to a folder (meetings, chat threads,
    // done marks, standing). The ids do not change, so those rows stay valid.
    // The app also checks names with Unicode case (lib/meetings/folders.ts).
    replaceSlashInFolderNames(db);
    db.exec(`
      CREATE TABLE meeting_folders_v58 (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL COLLATE NOCASE
          CHECK(length(name) BETWEEN 1 AND 60 AND name = trim(name)),
        description TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        color TEXT,
        parent_id TEXT REFERENCES meeting_folders(id) ON DELETE RESTRICT
      );
      INSERT INTO meeting_folders_v58
        (id, name, description, created_at, updated_at, color, parent_id)
        SELECT id, name, description, created_at, updated_at, color, NULL
          FROM meeting_folders;
      DROP TABLE meeting_folders;
      ALTER TABLE meeting_folders_v58 RENAME TO meeting_folders;
      CREATE INDEX IF NOT EXISTS idx_meeting_folders_parent
        ON meeting_folders(parent_id);
      CREATE UNIQUE INDEX IF NOT EXISTS idx_meeting_folders_parent_name
        ON meeting_folders(COALESCE(parent_id, ''), name COLLATE NOCASE);
    `);
  }

  if (currentVersion < 59 && tableExists(db, "meetings")) {
    // Auto title: who wrote the title. The AI step writes only over
    // 'default' (no title) and 'file' (the import file name). The backfill
    // is safe (owner decision 2026-11-13): no title is 'default'; the event
    // title is 'calendar'; every other old title is 'user', so the AI never
    // writes over an old title. Only new imports store 'file'.
    if (!hasColumn(db, "meetings", "title_source")) {
      db.exec("ALTER TABLE meetings ADD COLUMN title_source TEXT");
    }
    // A partial test schema can lack the calendar column. Then that rule is
    // left out.
    const calendarRule = hasColumn(db, "meetings", "calendar_title")
      ? "WHEN calendar_title IS NOT NULL AND title = calendar_title THEN 'calendar'"
      : "";
    db.exec(`
      UPDATE meetings SET title_source = CASE
        WHEN title IS NULL OR trim(title) = '' THEN 'default'
        ${calendarRule}
        ELSE 'user'
      END
      WHERE title_source IS NULL
    `);
  }

  if (currentVersion < 60 && tableExists(db, "transcription_history")) {
    // Per-language stats (issue #443). The language of one dictation:
    //   an ISO-639-1 code ("en", "pt") or "mixed": the result;
    //   "" : checked, not known (shows as Unknown);
    //   "?": the text check was unsure, waits for the LLM check;
    //   NULL: not checked yet (old rows, and new rows before the check).
    // The language check job (lib/dictation-language.ts) fills NULL and "?"
    // rows in the background. The partial index keeps its query cheap after
    // the backfill is done.
    if (!hasColumn(db, "transcription_history", "language")) {
      db.exec("ALTER TABLE transcription_history ADD COLUMN language TEXT");
    }
    db.exec(`
      CREATE INDEX IF NOT EXISTS idx_transcription_history_language_todo
        ON transcription_history(id)
        WHERE language IS NULL OR language = '?'
    `);
  }

  if (currentVersion < 61 && tableExists(db, "meeting_folders")) {
    // Folder curation: store reconciled decisions & open questions alongside
    // folder_standing bullets, plus user dismissals per folder/kind/item_key.
    if (tableExists(db, "folder_standing")) {
      if (!hasColumn(db, "folder_standing", "decisions_json")) {
        db.exec("ALTER TABLE folder_standing ADD COLUMN decisions_json TEXT");
      }
      if (!hasColumn(db, "folder_standing", "questions_json")) {
        db.exec("ALTER TABLE folder_standing ADD COLUMN questions_json TEXT");
      }
    }
    db.exec(`
      CREATE TABLE IF NOT EXISTS folder_item_dismissals (
        folder_id TEXT NOT NULL REFERENCES meeting_folders(id) ON DELETE CASCADE,
        kind TEXT NOT NULL CHECK(kind IN ('decision', 'question')),
        item_key TEXT NOT NULL,
        dismissed INTEGER NOT NULL DEFAULT 1,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (folder_id, kind, item_key)
      )
    `);
  }

  if (currentVersion < 62 && tableExists(db, "meeting_speakers")) {
    // 3-layer automatic speaker identification (specs/auto-speaker-identification.md):
    // - auto_assigned / auto_source / auto_confidence on meeting_speakers
    // - meeting_speaker_embeddings: per-meeting 256-dim cluster centroids from FluidAudio
    // - speaker_voiceprints: cross-meeting person voiceprint library
    if (!hasColumn(db, "meeting_speakers", "auto_assigned")) {
      db.exec(
        "ALTER TABLE meeting_speakers ADD COLUMN auto_assigned INTEGER NOT NULL DEFAULT 0",
      );
    }
    if (!hasColumn(db, "meeting_speakers", "auto_source")) {
      db.exec("ALTER TABLE meeting_speakers ADD COLUMN auto_source TEXT");
    }
    if (!hasColumn(db, "meeting_speakers", "auto_confidence")) {
      db.exec("ALTER TABLE meeting_speakers ADD COLUMN auto_confidence REAL");
    }
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_speaker_embeddings (
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        speaker_label TEXT NOT NULL,
        embedding BLOB NOT NULL,
        speech_ms INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (meeting_id, speaker_label)
      );
      CREATE TABLE IF NOT EXISTS speaker_voiceprints (
        id TEXT PRIMARY KEY,
        display_name TEXT NOT NULL,
        name_norm TEXT NOT NULL UNIQUE,
        embedding BLOB NOT NULL,
        sample_count INTEGER NOT NULL DEFAULT 1,
        total_speech_ms INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL,
        created_at INTEGER NOT NULL
      );
    `);
  }

  if (currentVersion < 63) {
    if (
      tableExists(db, "speaker_voiceprints") &&
      !hasColumn(db, "speaker_voiceprints", "aliases_json")
    ) {
      db.exec(
        "ALTER TABLE speaker_voiceprints ADD COLUMN aliases_json TEXT NOT NULL DEFAULT '[]'",
      );
    }
    if (
      tableExists(db, "meeting_speaker_embeddings") &&
      !hasColumn(db, "meeting_speaker_embeddings", "enrolled_at")
    ) {
      db.exec(
        "ALTER TABLE meeting_speaker_embeddings ADD COLUMN enrolled_at INTEGER",
      );
    }
  }

  if (currentVersion < 64 && tableExists(db, "speaker_voiceprints")) {
    // Living Person Dossier (specs/people-dossier.md): incremental grounded
    // profile per voiceprint, with user-pinned notes and dismissed item keys.
    db.exec(`
      CREATE TABLE IF NOT EXISTS person_dossiers (
        voiceprint_id TEXT PRIMARY KEY REFERENCES speaker_voiceprints(id) ON DELETE CASCADE,
        input_hash TEXT NOT NULL DEFAULT '',
        role_summary TEXT NOT NULL DEFAULT '',
        expertise_json TEXT NOT NULL DEFAULT '[]',
        style_json TEXT NOT NULL DEFAULT '[]',
        open_loops_theirs_json TEXT NOT NULL DEFAULT '[]',
        open_loops_yours_json TEXT NOT NULL DEFAULT '[]',
        user_notes TEXT NOT NULL DEFAULT '',
        dismissed_keys_json TEXT NOT NULL DEFAULT '[]',
        meeting_count_processed INTEGER NOT NULL DEFAULT 0,
        generated_at INTEGER,
        updated_at INTEGER NOT NULL
      )
    `);
  }

  if (currentVersion < 65 && tableExists(db, "speaker_voiceprints")) {
    // People v3.1: owner ("Me") voiceprint flag + dismissed duplicate pairs.
    if (!hasColumn(db, "speaker_voiceprints", "is_owner")) {
      db.exec(
        "ALTER TABLE speaker_voiceprints ADD COLUMN is_owner INTEGER NOT NULL DEFAULT 0",
      );
    }
    db.exec(`
      CREATE TABLE IF NOT EXISTS voiceprint_pair_dismissals (
        vp_a TEXT NOT NULL REFERENCES speaker_voiceprints(id) ON DELETE CASCADE,
        vp_b TEXT NOT NULL REFERENCES speaker_voiceprints(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (vp_a, vp_b)
      )
    `);
  }

  if (
    currentVersion < 66 &&
    tableExists(db, "speaker_voiceprints") &&
    tableExists(db, "meetings")
  ) {
    // Voiceprint accuracy: negative feedback ("Not this person") so rejected
    // (meeting_id, speaker_label, voiceprint_id) tuples are never re-suggested.
    db.exec(`
      CREATE TABLE IF NOT EXISTS speaker_voiceprint_rejections (
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        speaker_label TEXT NOT NULL,
        voiceprint_id TEXT NOT NULL REFERENCES speaker_voiceprints(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (meeting_id, speaker_label, voiceprint_id)
      )
    `);
    db.exec(
      `CREATE INDEX IF NOT EXISTS idx_sv_rejections_meeting ON speaker_voiceprint_rejections(meeting_id)`,
    );
    db.exec(
      `CREATE INDEX IF NOT EXISTS idx_sv_rejections_vp ON speaker_voiceprint_rejections(voiceprint_id)`,
    );
  }

  if (currentVersion < 67 && tableExists(db, "meetings")) {
    // Speaker noise markers: user-flagged non-speech/noise diarization clusters
    // that are excluded from embeddings, matching, unknown-voice clustering,
    // and future library scans.
    db.exec(`
      CREATE TABLE IF NOT EXISTS meeting_speaker_noise (
        meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
        speaker_label TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (meeting_id, speaker_label)
      )
    `);
  }

  if (currentVersion < 68 && tableExists(db, "speaker_voiceprints")) {
    // Voiceprint hygiene:
    // 1. Remove legacy generic-role voiceprints (e.g. "Candidate", "Speaker 1")
    //    enrolled before `isGenericRoleLabel` existed, and clear unconfirmed
    //    auto-assigned speaker rows pointing to generic labels.
    // 2. Backfill `is_owner = 1` when `settings.owner_name` matches an existing
    //    voiceprint and no row is marked owner yet.
    const vpRows = db
      .prepare("SELECT id, display_name FROM speaker_voiceprints")
      .all() as unknown as { id: string; display_name: string }[];
    const delVp = db.prepare("DELETE FROM speaker_voiceprints WHERE id = ?");
    for (const row of vpRows) {
      if (isGenericRoleLabel(row.display_name)) {
        delVp.run(row.id);
      }
    }

    if (tableExists(db, "meeting_speakers")) {
      const autoRows = db
        .prepare(
          `SELECT meeting_id, speaker_label, display_name
           FROM meeting_speakers
           WHERE confirmed_at IS NULL AND auto_assigned = 1 AND display_name IS NOT NULL`,
        )
        .all() as unknown as {
        meeting_id: string;
        speaker_label: string;
        display_name: string;
      }[];
      const clearAuto = db.prepare(
        `UPDATE meeting_speakers
         SET display_name = NULL, auto_assigned = 0, auto_source = NULL, auto_confidence = NULL
         WHERE meeting_id = ? AND speaker_label = ? AND confirmed_at IS NULL`,
      );
      for (const row of autoRows) {
        if (isGenericRoleLabel(row.display_name)) {
          clearAuto.run(row.meeting_id, row.speaker_label);
        }
      }
    }

    if (
      hasColumn(db, "speaker_voiceprints", "is_owner") &&
      tableExists(db, "settings")
    ) {
      const existingOwner = db
        .prepare("SELECT 1 FROM speaker_voiceprints WHERE is_owner = 1 LIMIT 1")
        .get();
      if (!existingOwner) {
        const ownerSetting = db
          .prepare("SELECT value FROM settings WHERE key = 'owner_name'")
          .get() as { value: string } | undefined;
        const ownerNorm = ownerSetting?.value
          ? normalizeName(ownerSetting.value)
          : "";
        if (ownerNorm) {
          db.prepare(
            "UPDATE speaker_voiceprints SET is_owner = 1 WHERE name_norm = ?",
          ).run(ownerNorm);
        }
      }
    }
  }

  // Upsert schema version
  db.exec(`
    INSERT INTO schema_version (id, version) VALUES (1, ${SCHEMA_VERSION})
    ON CONFLICT(id) DO UPDATE SET version = ${SCHEMA_VERSION}
  `);
}
