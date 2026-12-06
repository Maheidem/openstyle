import { SETTINGS_KEYS } from "@openstyle/validations";
import { readSetting } from "../db.js";

/** Settings for the Ask chat tab, read fresh per turn. */
export interface ChatSettings {
  enabled: boolean;
}

export function readChatSettings(): ChatSettings {
  return {
    enabled: readSetting(SETTINGS_KEYS.meetingChatEnabled) === "true",
  };
}
