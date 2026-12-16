import { Eyebrow } from "@renderer/components/page-chrome";
import { Button } from "@renderer/components/ui/button";
import { Switch } from "@renderer/components/ui/switch";
import type { CleanupMode, ConfiguredModel } from "@renderer/lib/models";
import { cn } from "@renderer/lib/utils";
import { AlertTriangle } from "lucide-react";
import { useTranslation } from "react-i18next";
import { providerLabel, type ServerView } from "./server-roles";

// ---------------------------------------------------------------------------
// PairCard — the current model pair: Voice (required) + cleanup slot.
// Side-by-side layout; each "Change" opens the shared model modal. The cleanup
// side owns the cleanup mode: a 3-way Off / Built-in / AI selector when the
// voice model supports native clean/verbatim output, or the binary AI switch.
// ---------------------------------------------------------------------------

export function PairCard({
  voice,
  voiceCannotTranscribe,
  servers,
  llm,
  llmCleanup,
  cleanupMode,
  builtInCleanupModelName,
  onToggleCleanup,
  onChangeCleanupMode,
  onChangeVoice,
  onChangeLlm,
  onConfigureWarming,
  onConfigureLlmWarming,
  onConfigureSampling,
  voiceMissing,
  llmMissing,
}: {
  voice: ConfiguredModel | undefined;
  /** The default voice model is on an own server and cannot transcribe. */
  voiceCannotTranscribe: boolean;
  servers: ServerView[];
  llm: ConfiguredModel | undefined;
  llmCleanup: boolean;
  cleanupMode?: CleanupMode;
  builtInCleanupModelName?: string | null;
  onToggleCleanup: (next: boolean) => void;
  onChangeCleanupMode?: (next: CleanupMode) => void;
  onChangeVoice: () => void;
  onChangeLlm: () => void;
  /** When set, shows a "Configure model warming" link below the voice button. */
  onConfigureWarming?: () => void;
  /** When set, shows a "Configure model warming" link below the cleanup button (built-in LLM). */
  onConfigureLlmWarming?: () => void;
  /** When set, shows a sampling link below the cleanup button (local LLM only). */
  onConfigureSampling?: () => void;
  /** The selected speech model is not on the disk. */
  voiceMissing?: boolean;
  /** The selected built-in LLM is not on the disk. */
  llmMissing?: boolean;
}): React.JSX.Element {
  const { t } = useTranslation();
  const hasBuiltInMode = Boolean(
    builtInCleanupModelName && cleanupMode && onChangeCleanupMode,
  );

  return (
    <section className="border-border bg-card grid grid-cols-1 gap-6 rounded-lg border p-6 min-[820px]:grid-cols-2">
      <PairSide
        kicker={t("models.pair.transcriptionKicker")}
        modelName={voice?.model_name}
        providerName={voice ? providerLabel(voice, servers, t) : undefined}
        warning={
          voiceCannotTranscribe
            ? t("models.servers.cannotTranscribe")
            : voiceMissing
              ? t("models.missing.pairWarning")
              : undefined
        }
        cta={t("models.pair.changeVoiceShort")}
        ctaAriaLabel={t("models.pair.changeVoice")}
        noneLabel={t("models.pair.noneSelected")}
        onChange={onChangeVoice}
        warmingAction={
          onConfigureWarming
            ? {
                label: t("models.pair.configureWarming"),
                onClick: onConfigureWarming,
              }
            : undefined
        }
      />
      <div className="border-border border-t pt-6 min-[820px]:border-l min-[820px]:border-t-0 min-[820px]:pl-6 min-[820px]:pt-0">
        {hasBuiltInMode &&
        builtInCleanupModelName &&
        cleanupMode &&
        onChangeCleanupMode ? (
          <CleanupModePairSide
            mode={cleanupMode}
            builtInModelName={builtInCleanupModelName}
            llm={llm}
            llmProviderName={llm ? providerLabel(llm, servers, t) : undefined}
            llmMissing={llmMissing}
            onChangeMode={onChangeCleanupMode}
            onChangeLlm={onChangeLlm}
            warmingAction={
              onConfigureLlmWarming
                ? {
                    label: t("models.pair.configureWarming"),
                    onClick: onConfigureLlmWarming,
                  }
                : undefined
            }
            paramsAction={
              onConfigureSampling
                ? {
                    label: t("models.pair.configureSampling"),
                    onClick: onConfigureSampling,
                  }
                : undefined
            }
          />
        ) : (
          <PairSide
            kicker={t("models.pair.cleanupKicker")}
            // The saved model shows also when AI cleanup is off. The dimmed
            // card says that it is off. "None selected" means: no model.
            modelName={llm?.model_name}
            providerName={llm ? providerLabel(llm, servers, t) : undefined}
            cta={llm ? t("models.pair.change") : t("models.pair.pickModel")}
            noneLabel={t("models.pair.noneSelected")}
            toggle={llmCleanup}
            onToggle={onToggleCleanup}
            onChange={onChangeLlm}
            warning={llmMissing ? t("models.missing.pairWarning") : undefined}
            dimmed={!llmCleanup}
            warmingAction={
              onConfigureLlmWarming
                ? {
                    label: t("models.pair.configureWarming"),
                    onClick: onConfigureLlmWarming,
                  }
                : undefined
            }
            paramsAction={
              onConfigureSampling
                ? {
                    label: t("models.pair.configureSampling"),
                    onClick: onConfigureSampling,
                  }
                : undefined
            }
          />
        )}
      </div>
    </section>
  );
}

function CleanupModePairSide({
  mode,
  builtInModelName,
  llm,
  llmProviderName,
  llmMissing,
  onChangeMode,
  onChangeLlm,
  warmingAction,
  paramsAction,
}: {
  mode: CleanupMode;
  builtInModelName: string;
  llm: ConfiguredModel | undefined;
  llmProviderName: string | undefined;
  llmMissing?: boolean;
  onChangeMode: (next: CleanupMode) => void;
  onChangeLlm: () => void;
  warmingAction?: { label: string; onClick: () => void };
  paramsAction?: { label: string; onClick: () => void };
}): React.JSX.Element {
  const { t } = useTranslation();
  const options: ReadonlyArray<{ value: CleanupMode; labelKey: string }> = [
    { value: "off", labelKey: "models.pair.modeOff" },
    { value: "model", labelKey: "models.pair.modeBuiltIn" },
    { value: "ai", labelKey: "models.pair.modeAi" },
  ];
  const bottomLinks = [warmingAction, paramsAction].filter(
    (link) => link !== undefined,
  );

  return (
    <div className="flex h-full flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Eyebrow text={t("models.pair.cleanupModeKicker")} />
        <fieldset
          aria-label={t("tone.mode.label")}
          className="border-border bg-muted/40 inline-flex shrink-0 items-center gap-0.5 rounded-full border p-[2px]"
        >
          {options.map((opt) => {
            const active = mode === opt.value;
            return (
              <button
                key={opt.value}
                type="button"
                aria-pressed={active}
                onClick={() => onChangeMode(opt.value)}
                className={cn(
                  "cursor-pointer rounded-full border px-2.5 py-1 text-[11.5px] font-medium leading-none transition-colors",
                  active
                    ? "border-border bg-background text-foreground shadow-xs"
                    : "text-muted-foreground hover:text-foreground border-transparent",
                )}
              >
                {t(opt.labelKey)}
              </button>
            );
          })}
        </fieldset>
      </div>

      {mode === "ai" ? (
        <>
          <div>
            {llm?.model_name ? (
              <div
                className="display text-foreground"
                style={{ fontSize: 32, lineHeight: 1.05 }}
              >
                {llm.model_name}
              </div>
            ) : (
              <div
                className="display text-muted-foreground"
                style={{ fontSize: 30, lineHeight: 1.1 }}
              >
                {t("models.pair.noneSelected")}
              </div>
            )}
            {llmProviderName && (
              <div className="text-muted-foreground mt-1.5 text-[13px]">
                {t("models.pair.via")}{" "}
                <span className="text-foreground/80 font-medium">
                  {llmProviderName}
                </span>
              </div>
            )}
            {llmMissing && (
              <div className="text-destructive mt-2 flex items-start gap-1.5 text-[12.5px] leading-snug">
                <AlertTriangle className="mt-px size-3.5 shrink-0" />
                {t("models.missing.pairWarning")}
              </div>
            )}
          </div>
          <div className="mt-auto flex flex-col items-start gap-2.5 pt-1">
            <Button variant="outline" size="sm" onClick={onChangeLlm}>
              {llm ? t("models.pair.change") : t("models.pair.pickModel")}
            </Button>
            {bottomLinks.map((link) => (
              <Button
                key={link.label}
                variant="link"
                size="sm"
                onClick={link.onClick}
                className="text-muted-foreground h-auto px-0 text-[13px] font-normal"
              >
                {link.label}
              </Button>
            ))}
          </div>
        </>
      ) : mode === "model" ? (
        <>
          <div>
            <div
              className="display text-foreground"
              style={{ fontSize: 32, lineHeight: 1.05 }}
            >
              {t("models.pair.builtInTitle")}
            </div>
            <div className="text-muted-foreground mt-1.5 text-[13px]">
              {t("models.pair.via")}{" "}
              <span className="text-foreground/80 font-medium">
                {builtInModelName}
              </span>
            </div>
            <p className="text-muted-foreground mt-2 text-[12.5px] leading-snug">
              {t("models.pair.builtInDesc")}
            </p>
          </div>
          {llm?.model_name && (
            <div className="text-muted-foreground mt-auto flex flex-wrap items-center gap-x-2 gap-y-1 pt-1 text-[12.5px]">
              <span>
                {t("models.pair.savedAiModel", { model: llm.model_name })}
              </span>
              <Button
                variant="link"
                size="sm"
                onClick={onChangeLlm}
                className="text-muted-foreground h-auto px-0 text-[12.5px] font-normal underline-offset-4"
              >
                {t("models.pair.change")}
              </Button>
            </div>
          )}
        </>
      ) : (
        <div className="flex flex-1 flex-col gap-4 opacity-60">
          <div>
            <div
              className="display text-muted-foreground"
              style={{ fontSize: 30, lineHeight: 1.1 }}
            >
              {t("models.pair.offTitle")}
            </div>
            <p className="text-muted-foreground mt-2 text-[12.5px] leading-snug">
              {t("models.pair.offDesc")}
            </p>
          </div>
          {llm?.model_name && (
            <div className="text-muted-foreground mt-auto pt-1 text-[12.5px]">
              {t("models.pair.savedAiModel", { model: llm.model_name })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function PairSide({
  kicker,
  modelName,
  providerName,
  warning,
  cta,
  ctaAriaLabel,
  noneLabel,
  toggle,
  onToggle,
  onChange,
  dimmed,
  warmingAction,
  paramsAction,
}: {
  kicker: string;
  modelName: string | undefined;
  providerName: string | undefined;
  /** A problem with the selected model, shown under the provider line. */
  warning?: string;
  cta: string;
  ctaAriaLabel?: string;
  noneLabel: string;
  toggle?: boolean;
  onToggle?: (next: boolean) => void;
  onChange: () => void;
  dimmed?: boolean;
  /** "Configure model warming": the MLX voice model or the built-in LLM. */
  warmingAction?: { label: string; onClick: () => void };
  /** Cleanup side only: jumps to this task's row in TaskProfilesSection
   *  (specs/llm-task-profiles.md §9.5) — same bottom-link slot as
   *  `warmingAction`, just a different call site's action. */
  paramsAction?: { label: string; onClick: () => void };
}): React.JSX.Element {
  const bottomLinks = [warmingAction, paramsAction].filter(
    (link) => link !== undefined,
  );
  const { t } = useTranslation();
  return (
    <div
      className={cn(
        "flex h-full flex-col gap-4 transition-opacity",
        dimmed && "opacity-60",
      )}
    >
      <div className="flex items-center justify-between gap-3">
        <Eyebrow text={kicker} />
        {onToggle !== undefined && (
          <Switch checked={!!toggle} onCheckedChange={onToggle} />
        )}
      </div>
      <div>
        {modelName ? (
          <div
            className="display text-foreground"
            style={{ fontSize: 32, lineHeight: 1.05 }}
          >
            {modelName}
          </div>
        ) : (
          <div
            className="display text-muted-foreground"
            style={{ fontSize: 30, lineHeight: 1.1 }}
          >
            {noneLabel}
          </div>
        )}
        {providerName && (
          <div className="text-muted-foreground mt-1.5 text-[13px]">
            {t("models.pair.via")}{" "}
            <span className="text-foreground/80 font-medium">
              {providerName}
            </span>
          </div>
        )}
        {warning && (
          <div className="text-destructive mt-2 flex items-start gap-1.5 text-[12.5px] leading-snug">
            <AlertTriangle className="mt-px size-3.5 shrink-0" />
            {warning}
          </div>
        )}
      </div>
      <div className="mt-auto flex flex-col items-start gap-2.5 pt-1">
        <Button
          variant="outline"
          size="sm"
          onClick={onChange}
          aria-label={ctaAriaLabel}
        >
          {cta}
        </Button>
        {bottomLinks.map((link) => (
          <Button
            key={link.label}
            variant="link"
            size="sm"
            onClick={link.onClick}
            className="text-muted-foreground h-auto px-0 text-[13px] font-normal"
          >
            {link.label}
          </Button>
        ))}
      </div>
    </div>
  );
}
