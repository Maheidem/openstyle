import type { CalendarEvent } from "@openstyle/validations";
import { Badge } from "@renderer/components/ui/badge";
import { Button } from "@renderer/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@renderer/components/ui/dialog";
import { Input } from "@renderer/components/ui/input";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@renderer/components/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@renderer/components/ui/select";
import { getClient } from "@renderer/lib/api";
import { cn } from "@renderer/lib/utils";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { segmentSpeakerLabel } from "./shared";
import type { SpeakerRow, SpeakersResponse, TranscriptSegment } from "./types";

// ---------------------------------------------------------------------------
// Meeting speaker naming (specs/meeting-speaker-naming.md §7): the
// naming/merge dialog, one popover-turned-dialog reachable from a "Speakers"
// action button next to "Identify speakers"/"Enhance".
// ---------------------------------------------------------------------------

/** Radix `Select` reserves `""` internally to mean "no selection" and
 * throws — same convention `task-profiles-section.tsx` already uses. */
export const SPEAKER_MERGE_NONE_VALUE = "__none__";

/** Effective (dialog-relevant) name for merge-hint matching and merge-target
 * option labels: the confirmed name, else the suggestion, else undefined. */
export function effectiveSpeakerName(row: SpeakerRow): string | undefined {
  return row.displayName ?? row.suggestedName ?? undefined;
}

/**
 * Merge-hint pairs (specs/meeting-speaker-naming.md §7.2): any two unmerged
 * rows whose effective name matches, case-insensitively, after trim.
 * Comparing the effective name (not `suggestedName` alone) means confirming
 * one of a duplicate pair doesn't make the hint vanish for the other.
 */
export function computeMergeHints(speakers: SpeakerRow[]): Map<string, string> {
  const hints = new Map<string, string>();
  const unmerged = speakers.filter((s) => s.mergedInto === null);
  for (let i = 0; i < unmerged.length; i++) {
    const a = effectiveSpeakerName(unmerged[i])?.trim().toLowerCase();
    if (!a) continue;
    for (let j = 0; j < unmerged.length; j++) {
      if (i === j || hints.has(unmerged[i].label)) continue;
      const b = effectiveSpeakerName(unmerged[j])?.trim().toLowerCase();
      if (b && a === b) hints.set(unmerged[i].label, unmerged[j].label);
    }
  }
  return hints;
}

/**
 * Names only: never fall back to raw attendee email addresses.
 * When `knownPeople` is provided, any attendee name (or email) matching a
 * known person's alias is resolved to their canonical `displayName` so
 * merged emails like `filip.srezoski@symphony.is` don't duplicate `Filip Srezoski`.
 */
export function attendeeNameOptions(
  calendar: CalendarEvent | null | undefined,
  knownPeople?: readonly { displayName: string; aliases: readonly string[] }[],
): string[] {
  const aliasToCanonical = new Map<string, string>();
  for (const person of knownPeople ?? []) {
    const canonical = person.displayName.trim();
    if (!canonical) continue;
    aliasToCanonical.set(canonical.toLowerCase(), canonical);
    for (const alias of person.aliases) {
      const a = alias.trim().toLowerCase();
      if (a && !aliasToCanonical.has(a)) aliasToCanonical.set(a, canonical);
    }
  }

  const seen = new Set<string>();
  const names: string[] = [];
  for (const attendee of calendar?.attendees ?? []) {
    const rawName = attendee.name.trim();
    const emailKey = attendee.email?.trim().toLowerCase() ?? "";
    const resolved =
      (rawName ? aliasToCanonical.get(rawName.toLowerCase()) : undefined) ??
      (emailKey ? aliasToCanonical.get(emailKey) : undefined) ??
      rawName;
    const key = resolved.toLowerCase();
    if (!resolved || seen.has(key)) continue;
    seen.add(key);
    names.push(resolved);
  }
  return names;
}

export function SpeakerRowEditor({
  meetingId,
  row,
  speakers,
  mergeHintTarget,
  attendeeNames,
  attendeeListId,
  onSaved,
  onInspect,
}: {
  meetingId: string;
  row: SpeakerRow;
  speakers: SpeakerRow[];
  mergeHintTarget: SpeakerRow | undefined;
  attendeeNames: string[];
  attendeeListId: string;
  onSaved: () => void;
  /** Advanced mode only: opens the Speaker view of the LLM inspector. */
  onInspect?: () => void;
}): React.JSX.Element {
  const { t } = useTranslation();
  const [name, setName] = useState(row.displayName ?? row.suggestedName ?? "");
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setName(row.displayName ?? row.suggestedName ?? "");
  }, [row.displayName, row.suggestedName]);

  const patch = useCallback(
    async (body: {
      displayName?: string | null;
      mergedInto?: string | null;
    }) => {
      const res = await getClient().api.meetings[":id"].speakers[
        ":label"
      ].$patch({
        param: { id: meetingId, label: row.label },
        json: body,
      });
      if (res.ok) onSaved();
      return res.ok;
    },
    [meetingId, row.label, onSaved],
  );

  const commitName = useCallback(async () => {
    const next = name.trim();
    const current = row.displayName ?? "";
    // A blur that lands back on the currently-confirmed value (or on
    // nothing, when nothing was ever confirmed) is a no-op — everything
    // else, including an auto-assigned name or an unconfirmed suggestion, is
    // an explicit confirmation (specs/meeting-speaker-naming.md §7.2).
    if (next === current && !row.autoAssigned) return;
    const ok = await patch({ displayName: next || null });
    if (!ok) setName(row.displayName ?? row.suggestedName ?? "");
  }, [name, row.displayName, row.suggestedName, row.autoAssigned, patch]);

  const isSuggestedUnconfirmed =
    row.displayName === null &&
    !!row.suggestedName &&
    name.trim() === row.suggestedName;
  const isAutoAssigned = row.autoAssigned === true && row.displayName !== null;
  const isRoleGuess = isSuggestedUnconfirmed && row.suggestedKind === "role";
  const autoTitle =
    row.autoSource === "calendar_1on1"
      ? t("meetings.speakerAutoCalendar")
      : t("meetings.speakerAutoVoice", {
          pct: Math.round((row.autoConfidence ?? 0) * 100),
        });

  const otherSpeakers = speakers.filter((s) => s.label !== row.label);
  const mergeTargetLabel = (label: string): string =>
    speakers.find((s) => s.label === label)?.displayName ??
    t("meetings.themNumbered", { n: label });

  return (
    <div className="border-border border-b py-3.5 last:border-b-0">
      <div className="mb-1.5 flex items-baseline justify-between gap-2">
        <span className="text-foreground text-[12.5px] font-medium">
          {t("meetings.themNumbered", { n: row.label })}
        </span>
        <span className="flex items-center gap-2">
          <span className="text-muted-foreground text-[11px]">
            {t("meetings.speakerSegments", { n: row.segmentCount })}
          </span>
          {onInspect && (
            <Button
              variant="ghost"
              size="sm"
              className="h-6 px-2 text-[11px]"
              onClick={onInspect}
              data-testid="meetings-speaker-inspect"
            >
              {t("meetings.inspector.inspectSpeaker")}
            </Button>
          )}
        </span>
      </div>
      {row.quote && (
        <p className="text-muted-foreground m-0 mb-2 truncate text-[11.5px] italic">
          “{row.quote}”
        </p>
      )}
      <div className="flex items-center gap-2">
        <div className="flex flex-1 items-center gap-1.5">
          <Input
            ref={inputRef}
            value={name}
            maxLength={80}
            list={attendeeNames.length > 0 ? attendeeListId : undefined}
            placeholder={t(
              attendeeNames.length > 0
                ? "meetings.speakerNamePickHint"
                : "meetings.speakerNamePlaceholder",
            )}
            onChange={(e) => setName(e.target.value)}
            onBlur={() => void commitName()}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                inputRef.current?.blur();
              }
            }}
            className={cn(
              "h-8 text-[12.5px]",
              isSuggestedUnconfirmed && "border-dashed",
              // Role guesses read visually distinct from a real name
              // suggestion — this is a descriptor the LLM inferred, never
              // evidence-backed identity (specs/meeting-speaker-naming.md
              // §5.2's hardened contract; real-E2E finding on meeting
              // 8e6aea86).
              isRoleGuess && "italic",
            )}
          />
          {isSuggestedUnconfirmed && (
            <Badge variant="passive" className="shrink-0">
              {t(
                isRoleGuess
                  ? "meetings.speakerRoleGuess"
                  : "meetings.speakerSuggested",
              )}
            </Badge>
          )}
          {isAutoAssigned && (
            <div className="flex shrink-0 items-center gap-1">
              <Badge
                variant="passive"
                title={autoTitle}
                data-testid="meetings-speaker-auto-badge"
              >
                {t("meetings.speakerAuto")}
              </Badge>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-[11px]"
                data-testid="meetings-speaker-auto-confirm"
                onClick={() => void patch({ displayName: row.displayName })}
              >
                {t("meetings.speakerConfirm")}
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="text-muted-foreground hover:text-destructive h-7 px-1.5 text-[11px]"
                data-testid="meetings-speaker-auto-undo"
                onClick={() => {
                  setName("");
                  void patch({ displayName: null });
                }}
              >
                {t("meetings.speakerUndo")}
              </Button>
            </div>
          )}
        </div>
        {row.mergedInto ? (
          <div className="flex shrink-0 items-center gap-1.5">
            <span className="text-muted-foreground text-[11px]">
              {t("meetings.speakerMergedInto", {
                name: mergeTargetLabel(row.mergedInto),
              })}
            </span>
            <Button
              variant="ghost"
              size="sm"
              className="h-8"
              onClick={() => void patch({ mergedInto: null })}
            >
              {t("meetings.speakerUnmerge")}
            </Button>
          </div>
        ) : (
          <Select
            value={SPEAKER_MERGE_NONE_VALUE}
            onValueChange={(v) =>
              void patch({
                mergedInto: v === SPEAKER_MERGE_NONE_VALUE ? null : v,
              })
            }
          >
            <SelectTrigger
              className="h-8 w-40 shrink-0 text-[12px]"
              aria-label={t("meetings.speakerMergeInto")}
            >
              <SelectValue placeholder={t("meetings.speakerMergeNone")} />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={SPEAKER_MERGE_NONE_VALUE}>
                {t("meetings.speakerMergeNone")}
              </SelectItem>
              {otherSpeakers.map((s) => (
                <SelectItem key={s.label} value={s.label}>
                  {s.displayName ?? t("meetings.themNumbered", { n: s.label })}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      </div>
      {row.suggestedEvidence && (
        <p className="text-muted-foreground m-0 mt-1 truncate text-[11px]">
          {t(
            isRoleGuess
              ? "meetings.speakerRoleEvidence"
              : "meetings.speakerEvidence",
            { evidence: row.suggestedEvidence },
          )}
        </p>
      )}
      {row.mergedInto === null && mergeHintTarget && (
        <div className="mt-2 flex items-center justify-between gap-2 rounded-md bg-[var(--accent-passive-tint)] px-2.5 py-1.5">
          <span className="text-[color:var(--accent-passive-ink)] text-[11px]">
            {t("meetings.speakerMergeHint", {
              name: effectiveSpeakerName(mergeHintTarget),
              label: mergeHintTarget.label,
            })}
          </span>
          <Button
            variant="ghost"
            size="sm"
            className="h-6 shrink-0 px-2 text-[11px]"
            onClick={() => void patch({ mergedInto: mergeHintTarget.label })}
          >
            {t("meetings.speakerMerge")}
          </Button>
        </div>
      )}
    </div>
  );
}

export function SpeakersDialog({
  id,
  open,
  onOpenChange,
  data,
  attendeeNames,
  knownPeopleNames = [],
  onSaved,
  onInspectSpeaker,
}: {
  id: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Owned by `MeetingDetailView`, not this dialog (specs/meeting-speaker-
   * naming.md §7.3): §7.4's re-diarize confirmation needs this data whether
   * or not the dialog is open, so the dialog is a consumer, not the owner. */
  data: SpeakersResponse | undefined;
  attendeeNames: string[];
  /** Known people from People/voiceprints, merged after calendar attendees. */
  knownPeopleNames?: string[];
  onSaved: () => void;
  /** Advanced mode only. The caller closes this dialog and opens the panel. */
  onInspectSpeaker?: (label: string) => void;
}): React.JSX.Element {
  const { t } = useTranslation();

  const attendeeListId = useId();
  const speakers = data?.speakers ?? [];
  const unlabeledCount = data?.unlabeledCount ?? 0;
  const mergeHints = computeMergeHints(speakers);
  const byLabel = new Map(speakers.map((s) => [s.label, s]));
  const nameSuggestions = mergeNameOptions(attendeeNames, knownPeopleNames);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("meetings.speakersDialogTitle")}</DialogTitle>
          <DialogDescription>
            {t("meetings.speakersDialogDesc")}
          </DialogDescription>
        </DialogHeader>

        {nameSuggestions.length > 0 && (
          <datalist id={attendeeListId}>
            {nameSuggestions.map((name) => (
              <option key={name} value={name} />
            ))}
          </datalist>
        )}

        {speakers.length === 0 && unlabeledCount === 0 ? (
          <p className="text-muted-foreground py-6 text-center text-[12.5px]">
            {t("meetings.speakerEmptyState")}
          </p>
        ) : (
          <div className="max-h-[60vh] overflow-y-auto">
            {speakers.map((row) => (
              <SpeakerRowEditor
                key={row.label}
                meetingId={id}
                row={row}
                speakers={speakers}
                attendeeNames={nameSuggestions}
                attendeeListId={attendeeListId}
                mergeHintTarget={
                  mergeHints.has(row.label)
                    ? byLabel.get(mergeHints.get(row.label) as string)
                    : undefined
                }
                onSaved={onSaved}
                onInspect={
                  onInspectSpeaker
                    ? () => onInspectSpeaker(row.label)
                    : undefined
                }
              />
            ))}
            {unlabeledCount > 0 && (
              <p className="text-muted-foreground border-border border-t pt-3 text-[11px]">
                {t("meetings.speakerUnlabeledNote", { n: unlabeledCount })}
              </p>
            )}
          </div>
        )}

        <DialogFooter>
          <Button
            variant="outline"
            size="sm"
            onClick={() => onOpenChange(false)}
          >
            {t("meetings.close")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Inline speaker editor (click-to-edit): the transcript chip of a "Them N"
// segment opens a Popover with just a name input and Save/Cancel. It is a
// deliberate sibling of the Speakers dialog, not a reuse of it: the dialog
// commits on blur and carries merge/unmerge, the popover is a
// read-while-naming affordance, so it never auto-saves.
// ---------------------------------------------------------------------------

/** The name a freshly opened editor surfaces as the input placeholder and
 * the FIRST dropdown option: the confirmed name, else the AI suggestion,
 * else "" (the caller falls back to the pick-hint placeholder and skips
 * the first option). The input itself is never pre-filled. */
export function existingSpeakerName(row: SpeakerRow | undefined): string {
  return row?.displayName ?? row?.suggestedName ?? "";
}

/** Names offered by the dropdown: the existing name first, then the invitee
 * names and the confirmed names of the speakers in this meeting,
 * deduplicated case-insensitively, first spellings kept, invitee order
 * preserved. */
export function mergeNameOptions(...groups: string[][]): string[] {
  const seen = new Set<string>();
  const names: string[] = [];
  for (const group of groups) {
    for (const name of group) {
      const trimmed = name.trim();
      const key = trimmed.toLowerCase();
      if (!trimmed || seen.has(key)) continue;
      seen.add(key);
      names.push(trimmed);
    }
  }
  return names;
}

/** Body of the PATCH: a trimmed name confirms it; a blank name clears the
 * confirmation (displayName: null) — saving an empty box always clears the
 * speaker's name. */
export function speakerPatchBody(name: string): {
  displayName: string | null;
} {
  const next = name.trim();
  return { displayName: next || null };
}

/** The chip looks exactly like the plain span it replaces, plus a
 * pointer/hover affordance and a data-testid hook. */
const CHIP_CLASSES =
  "mono inline-block max-w-[148px] truncate align-bottom whitespace-nowrap rounded-[5px] px-2 py-[3px] text-[10.5px] font-medium uppercase tracking-[0.08em]";

export function SpeakerChip({
  seg,
  meetingId,
  row,
  mergeTargetName,
  attendeeNames,
  knownPeopleNames = [],
  filledNames,
  open,
  onOpenChange,
  onSaved,
}: {
  seg: TranscriptSegment;
  meetingId: string;
  /** The speaker row of this segment's label, or undefined while the query
   * has not resolved — everything about the editor degrades gracefully. */
  row: SpeakerRow | undefined;
  /** Display name of the merge target, resolved by the caller from the
   * cached speakers query (undefined when the segment is not merged). */
  mergeTargetName: string | undefined;
  attendeeNames: string[];
  /** Known people from People/voiceprints, merged after calendar attendees. */
  knownPeopleNames?: string[];
  /** Confirmed names of other speakers, merged into the dropdown. */
  filledNames: string[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Called after the PATCH succeeds: invalidate + close the popover. */
  onSaved: () => void;
}): React.JSX.Element {
  const { t } = useTranslation();
  const label = segmentSpeakerLabel(seg, t);
  // Me / Unidentified are not editable (no speakerLabel, or not "Them"):
  // they render exactly the plain span the transcript always had.
  if (seg.speaker !== "Them" || !seg.speakerLabel) {
    return (
      <span
        title={label}
        className={cn(
          CHIP_CLASSES,
          seg.speaker === "Me"
            ? "bg-transparent px-0 font-semibold text-foreground"
            : "border border-border bg-transparent text-muted-foreground",
        )}
      >
        {label}
      </span>
    );
  }
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild>
        <button
          type="button"
          data-testid="meetings-speaker-chip"
          aria-label={t("meetings.speakerEditChip", { name: label })}
          title={label}
          className={cn(
            CHIP_CLASSES,
            "cursor-pointer border transition-colors",
            open
              ? "border-[var(--accent-passive-border)] bg-[var(--accent-passive-tint)] text-[color:var(--accent-passive-ink)]"
              : "border-border bg-secondary/75 text-foreground/85 hover:border-foreground/30 hover:bg-secondary",
          )}
        >
          {label}
        </button>
      </PopoverTrigger>
      <PopoverContent className="w-72">
        <InlineSpeakerEditor
          meetingId={meetingId}
          label={seg.speakerLabel}
          row={row}
          mergeTargetName={mergeTargetName}
          attendeeNames={attendeeNames}
          knownPeopleNames={knownPeopleNames}
          filledNames={filledNames}
          onSaved={onSaved}
          onClose={() => onOpenChange(false)}
        />
      </PopoverContent>
    </Popover>
  );
}

function InlineSpeakerEditor({
  meetingId,
  label,
  row,
  mergeTargetName,
  attendeeNames,
  knownPeopleNames,
  filledNames,
  onSaved,
  onClose,
}: {
  meetingId: string;
  label: string;
  row: SpeakerRow | undefined;
  mergeTargetName: string | undefined;
  attendeeNames: string[];
  knownPeopleNames: string[];
  /** Confirmed names of other speakers, merged into the dropdown. */
  filledNames: string[];
  onSaved: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const { t } = useTranslation();
  // The input always starts empty; the existing name (confirmed, else the
  // suggestion) lives in the placeholder, and leads the dropdown. Saving an
  // empty box clears the speaker's name.
  const [name, setName] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);
  const listId = useId();

  const existingName = existingSpeakerName(row);
  const options = mergeNameOptions(
    [existingName],
    attendeeNames,
    knownPeopleNames,
    filledNames,
  );
  const placeholder =
    existingName ||
    t(
      options.length > 0
        ? "meetings.speakerNamePickHint"
        : "meetings.speakerNamePlaceholder",
    );

  const save = useCallback(async () => {
    if (saving) return;
    setSaving(true);
    setError(false);
    try {
      const res = await getClient().api.meetings[":id"].speakers[
        ":label"
      ].$patch({
        param: { id: meetingId, label },
        json: speakerPatchBody(name),
      });
      if (!res.ok) {
        setError(true);
        return;
      }
      onSaved();
    } finally {
      setSaving(false);
    }
  }, [saving, meetingId, label, name, onSaved]);

  const titleName =
    row?.displayName ?? t("meetings.themNumbered", { n: label });
  const title = row
    ? t("meetings.speakerEditTitle", {
        name: titleName,
        count: row.segmentCount,
      })
    : titleName;

  return (
    <>
      <div className="flex flex-col gap-0.5">
        <p className="text-foreground m-0 text-[12.5px] font-medium">{title}</p>
        {row?.mergedInto && mergeTargetName && (
          <p className="text-muted-foreground m-0 text-[11px]">
            {t("meetings.speakerEditMergedNote", {
              name: mergeTargetName,
              label: t("meetings.themNumbered", { n: label }),
            })}
          </p>
        )}
      </div>
      {options.length > 0 && (
        <datalist id={listId}>
          {options.map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
      )}
      <Input
        value={name}
        maxLength={80}
        list={options.length > 0 ? listId : undefined}
        placeholder={placeholder}
        aria-label={t("meetings.themNumbered", { n: label })}
        onChange={(e) => {
          setName(e.target.value);
          setError(false);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void save();
          }
        }}
        className="h-8 text-[12.5px]"
        data-testid="meetings-speaker-chip-input"
      />
      {error && (
        <p
          className="text-destructive m-0 text-[11px]"
          data-testid="meetings-speaker-chip-error"
        >
          {t("meetings.speakerEditSaveFailed")}
        </p>
      )}
      <div className="flex items-center justify-end gap-2">
        <Button variant="outline" size="sm" className="h-8" onClick={onClose}>
          {t("meetings.cancel")}
        </Button>
        <Button
          size="sm"
          className="h-8"
          disabled={saving}
          onClick={() => void save()}
          data-testid="meetings-speaker-chip-save"
        >
          {saving ? t("meetings.saving") : t("meetings.save")}
        </Button>
      </div>
    </>
  );
}
