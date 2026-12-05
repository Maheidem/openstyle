import { HotkeyRecorderControl } from "@renderer/components/hotkey-recorder-control";
import {
  acceleratorsEqual,
  acceleratorToCombo,
} from "@renderer/hooks/use-hotkey-recorder";
import { queryKeys, settingsQueryOptions } from "@renderer/lib/query";
import { putSetting } from "@renderer/lib/settings";
import { useQuery, useQueryClient } from "@tanstack/react-query";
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

/** The "Ask" section of Settings. Shows only while Ask is enabled. */
export function AskSettingsPanel({
  Row,
}: {
  Row: RowComponent;
}): React.JSX.Element {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery(settingsQueryOptions());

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
        last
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
    </div>
  );
}
