import { Button } from "@renderer/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@renderer/components/ui/popover";
import { Switch } from "@renderer/components/ui/switch";
import { Textarea } from "@renderer/components/ui/textarea";
import { getClient } from "@renderer/lib/api";
import { queryKeys, settingsQueryOptions } from "@renderer/lib/query";
import { putSetting } from "@renderer/lib/settings";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Info, Settings2, SlidersHorizontal } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { SETTINGS_KEYS } from "../../../../shared/settings-keys";
import type { DiarizationStatusResponse } from "./types";

export function SummaryInstructionsPopover(): React.JSX.Element {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery(settingsQueryOptions());
  const saved = settings?.[SETTINGS_KEYS.meetingSummaryInstructions] ?? "";
  // null = the user has not edited the text since the popover opened.
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [open, setOpen] = useState(false);

  const value = draft ?? saved;
  const dirty = draft !== null && draft !== saved;

  const save = useCallback(async () => {
    if (draft === null) return;
    setSaving(true);
    try {
      if (await putSetting(SETTINGS_KEYS.meetingSummaryInstructions, draft)) {
        await queryClient.invalidateQueries({ queryKey: queryKeys.settings });
        setDraft(null);
      }
    } finally {
      setSaving(false);
    }
  }, [draft, queryClient]);

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        if (next) setDraft(null);
        setOpen(next);
      }}
    >
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          size="icon-sm"
          aria-label={t("meetings.summaryInstructionsLabel")}
          title={t("meetings.summaryInstructionsLabel")}
        >
          <Settings2 />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-80">
        <p className="text-foreground text-[12.5px] font-medium">
          {t("meetings.summaryInstructionsLabel")}
        </p>
        <p className="text-muted-foreground text-[11px] leading-[1.5]">
          {t("meetings.summaryInstructionsHint")}
        </p>
        <div className="border-border bg-card/30 text-muted-foreground flex items-start gap-1.5 rounded-md border px-2.5 py-2 text-[11px] leading-[1.4]">
          <Info className="mt-0.5 h-3 w-3 shrink-0" />
          <span>
            <span className="text-foreground font-medium">
              {t("meetings.summaryInstructionsGlobalNote")}
            </span>{" "}
            {t("meetings.summaryInstructionsPerMeetingPointer")}
          </span>
        </div>
        <Textarea
          value={value}
          maxLength={4000}
          onChange={(e) => setDraft(e.target.value)}
          spellCheck={false}
          className="mono max-h-[40vh] min-h-[120px] resize-y overflow-y-auto text-[11.5px] leading-[1.5]"
          aria-label={t("meetings.summaryInstructionsLabel")}
        />
        <div className="flex justify-end">
          <Button
            size="sm"
            onClick={() => void save()}
            disabled={!dirty || saving}
          >
            {saving ? t("meetings.saving") : t("meetings.save")}
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}

/**
 * Consolidated Meetings options menu (replaces three unlabeled circular icon
 * buttons in the rail header): houses Speaker Identification (diarization),
 * Auto-Enhance, Auto-Title, and Previous-chunk ASR context in one labeled
 * popover so every option is self-explanatory.
 */
export function MeetingOptionsPopover(): React.JSX.Element {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery(settingsQueryOptions());
  const { data: models } = useQuery({
    queryKey: queryKeys.models.configured,
    queryFn: async () => {
      const res = await getClient().api.models.configured.$get();
      if (!res.ok) throw new Error("Failed to load configured models");
      return res.json();
    },
  });
  const hasLlm =
    models?.some((m) => m.type === "llm" && m.is_default === 1) ?? false;

  const [open, setOpen] = useState(false);
  const [diarization, setDiarization] =
    useState<DiarizationStatusResponse | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);

  const refreshDiarization =
    useCallback(async (): Promise<DiarizationStatusResponse | null> => {
      const res = await getClient().api.meetings.diarization.status.$get();
      if (!res.ok) return null;
      const body = await res.json();
      setDiarization(body);
      return body;
    }, []);

  useEffect(() => {
    if (!open) return;
    void refreshDiarization();
  }, [open, refreshDiarization]);

  const toggleDiarization = useCallback(async (next: boolean) => {
    setBusyKey(SETTINGS_KEYS.meetingDiarizationEnabled);
    try {
      await getClient().api.settings[":key"].$put({
        param: { key: SETTINGS_KEYS.meetingDiarizationEnabled },
        json: { value: String(next) },
      });
      setDiarization((s) => (s ? { ...s, enabled: next } : s));
    } finally {
      setBusyKey(null);
    }
  }, []);

  const toggleSetting = useCallback(
    async (key: string, next: boolean) => {
      setBusyKey(key);
      try {
        await putSetting(key, String(next));
        await queryClient.invalidateQueries({ queryKey: queryKeys.settings });
      } finally {
        setBusyKey(null);
      }
    },
    [queryClient],
  );

  const diarizationChecked = Boolean(diarization?.enabled);
  const enhanceAuto =
    settings?.[SETTINGS_KEYS.meetingEnhanceAutoRun] === "true";
  const autoTitle = settings?.[SETTINGS_KEYS.meetingAutoTitle] !== "false";
  const asrContext = settings?.[SETTINGS_KEYS.meetingAsrContext] === "true";

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          size="xs"
          data-testid="meetings-options-trigger"
          className="gap-1.5 px-2.5 text-[11.5px]"
        >
          <SlidersHorizontal className="size-3" />
          {t("meetings.optionsLabel", { defaultValue: "Options" })}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[340px] space-y-3.5 p-4">
        <div className="eyebrow">
          {t("meetings.optionsHeading", { defaultValue: "Meeting options" })}
        </div>

        {/* 1. Speaker identification (diarization) */}
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <p className="text-foreground m-0 text-[12.5px] font-medium">
              {t("meetings.diarizationLabel")}
            </p>
            <p className="text-muted-foreground m-0 mt-0.5 text-[11.5px] leading-[1.45]">
              {t("meetings.diarizationHint")}
            </p>
            {(diarization?.status === "unavailable" ||
              diarization?.status === "error") && (
              <p className="text-muted-foreground mt-1.5 text-[11px]">
                {t("meetings.diarizationUnavailable")}
              </p>
            )}
            {diarization?.status === "not-ready" && (
              <p className="text-destructive mt-1.5 text-[11px]">
                {t("meetings.diarizationNotReady")}
              </p>
            )}
          </div>
          <Switch
            checked={diarizationChecked}
            disabled={busyKey === SETTINGS_KEYS.meetingDiarizationEnabled}
            aria-label={t("meetings.diarizationLabel")}
            onCheckedChange={(v) => void toggleDiarization(v)}
          />
        </div>

        <div className="border-border/70 border-t" />

        {/* 2. Auto-Enhance */}
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <p className="text-foreground m-0 text-[12.5px] font-medium">
              {t("meetings.enhanceAutoLabel")}
            </p>
            <p className="text-muted-foreground m-0 mt-0.5 text-[11.5px] leading-[1.45]">
              {t("meetings.enhanceAutoHint")}
            </p>
            {!hasLlm && (
              <p className="text-muted-foreground mt-1.5 text-[11px]">
                {t("meetings.noLlmHint")}
              </p>
            )}
          </div>
          <Switch
            checked={enhanceAuto}
            disabled={
              busyKey === SETTINGS_KEYS.meetingEnhanceAutoRun || !hasLlm
            }
            aria-label={t("meetings.enhanceAutoLabel")}
            onCheckedChange={(v) =>
              void toggleSetting(SETTINGS_KEYS.meetingEnhanceAutoRun, v)
            }
          />
        </div>

        {/* 3. Auto-Title */}
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <p className="text-foreground m-0 text-[12.5px] font-medium">
              {t("meetings.autoTitleLabel")}
            </p>
            <p className="text-muted-foreground m-0 mt-0.5 text-[11.5px] leading-[1.45]">
              {t("meetings.autoTitleHint")}
            </p>
          </div>
          <Switch
            checked={autoTitle}
            disabled={busyKey === SETTINGS_KEYS.meetingAutoTitle || !hasLlm}
            aria-label={t("meetings.autoTitleLabel")}
            onCheckedChange={(v) =>
              void toggleSetting(SETTINGS_KEYS.meetingAutoTitle, v)
            }
          />
        </div>

        <div className="border-border/70 border-t" />

        {/* 4. Previous-chunk ASR context */}
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <p className="text-foreground m-0 text-[12.5px] font-medium">
              {t("meetings.asrContextLabel")}
            </p>
            <p className="text-muted-foreground m-0 mt-0.5 text-[11.5px] leading-[1.45]">
              {t("meetings.asrContextHint")}
            </p>
          </div>
          <Switch
            checked={asrContext}
            disabled={busyKey === SETTINGS_KEYS.meetingAsrContext}
            aria-label={t("meetings.asrContextLabel")}
            onCheckedChange={(v) =>
              void toggleSetting(SETTINGS_KEYS.meetingAsrContext, v)
            }
          />
        </div>
      </PopoverContent>
    </Popover>
  );
}
