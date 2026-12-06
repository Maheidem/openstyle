import { HotkeyRecorderControl } from "@renderer/components/hotkey-recorder-control";
import {
  acceleratorsEqual,
  acceleratorToCombo,
} from "@renderer/hooks/use-hotkey-recorder";
import { queryKeys, settingsQueryOptions } from "@renderer/lib/query";
import { putSetting } from "@renderer/lib/settings";
import { useMeetingFolders } from "@renderer/pages/meetings/folders-data";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { SETTINGS_KEYS } from "../../../shared/settings-keys";

type RowComponent = (props: {
  label: string;
  desc: string;
  children: React.ReactNode;
  last?: boolean;
}) => React.JSX.Element;

/** Accelerators of the per-language dictation hotkeys, from the JSON setting. */
function languageHotkeyValues(raw: string | undefined): string[] {
  if (!raw) return [];
  try {
    const map = JSON.parse(raw) as Record<string, unknown>;
    return Object.values(map).filter((v): v is string => typeof v === "string");
  } catch {
    return [];
  }
}

function parseAutoAllowIds(raw: string | undefined): string[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed)
      ? parsed.filter((v): v is string => typeof v === "string" && v.length > 0)
      : [];
  } catch {
    return [];
  }
}

/** The "Ask" section of Settings. Shows only while Ask is enabled. */
export function AskSettingsPanel({
  Row,
}: {
  Row: RowComponent;
}): React.JSX.Element {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery(settingsQueryOptions());
  const { data: folders = [] } = useMeetingFolders(true);

  const autoAllowIds = parseAutoAllowIds(
    settings?.[SETTINGS_KEYS.chatAutoAllowFolders],
  );
  const folderNameById = new Map(folders.map((f) => [f.id, f.name]));

  const removeAutoAllowFolder = (folderId: string): void => {
    const next = autoAllowIds.filter((id) => id !== folderId);
    void putSetting(
      SETTINGS_KEYS.chatAutoAllowFolders,
      JSON.stringify(next),
    ).then(async () => {
      await queryClient.invalidateQueries({ queryKey: queryKeys.settings });
    });
  };

  const chatHotkey =
    settings?.[SETTINGS_KEYS.chatHotkey]?.trim() ||
    window.api?.defaultChatHotkey ||
    "";
  const dictationHotkeys = [
    settings?.[SETTINGS_KEYS.hotkey] || window.api?.defaultHotkey || "",
    ...languageHotkeyValues(settings?.[SETTINGS_KEYS.languageHotkeys]),
  ].filter(Boolean);

  const saveChatHotkey = (value: string): void => {
    void putSetting(SETTINGS_KEYS.chatHotkey, value).then(async () => {
      await queryClient.invalidateQueries({ queryKey: queryKeys.settings });
      window.api?.refreshChatHotkey();
    });
  };

  return (
    <div className="flex flex-col" data-testid="settings-ask">
      <Row
        label={t("settings.ask.hotkey")}
        desc={t("settings.ask.hotkeyDesc")}
        last={autoAllowIds.length === 0}
      >
        <HotkeyRecorderControl
          accelerator={chatHotkey}
          target="language"
          isBlocked={(accel) =>
            acceleratorToCombo(accel).key === null ||
            dictationHotkeys.some((other) => acceleratorsEqual(accel, other))
          }
          onRecorded={saveChatHotkey}
          onClear={
            settings?.[SETTINGS_KEYS.chatHotkey]
              ? () => saveChatHotkey("")
              : undefined
          }
          conflictNotice={t("settings.ask.hotkeyConflict")}
        />
      </Row>
      {autoAllowIds.length > 0 && (
        <Row
          label={t("settings.ask.autoAllow")}
          desc={t("settings.ask.autoAllowDesc")}
          last
        >
          <div className="flex flex-wrap justify-end gap-1.5">
            {autoAllowIds.map((folderId) => {
              const name = folderNameById.get(folderId) ?? folderId;
              return (
                <button
                  key={folderId}
                  type="button"
                  onClick={() => removeAutoAllowFolder(folderId)}
                  aria-label={t("settings.ask.autoAllowRemove", { name })}
                  data-testid="settings-ask-auto-allow-remove"
                  className="border-border bg-muted text-foreground hover:border-destructive/50 inline-flex items-center gap-1 rounded-md border px-2 py-1 text-[12px] transition-colors"
                >
                  <span>{name}</span>
                  <X
                    className="text-muted-foreground size-3"
                    aria-hidden="true"
                  />
                </button>
              );
            })}
          </div>
        </Row>
      )}
    </div>
  );
}
