/** Model-class budgets and execution mode for conversational Ask. */

export type ChatModelClass = "small-local" | "large-local" | "cloud";

export interface ChatProfile {
  readonly cls: ChatModelClass;
  /** `direct` runs 1 pre-grounded streaming call; `agentic` adds optional tools. */
  readonly mode: "direct" | "agentic";
  readonly maxSteps: number;
  readonly staticTranscriptBudget: number;
  readonly staticFolderBudget: number;
  readonly dynamicBudget: number;
  readonly retrieveK: number;
  readonly historyTurns: number;
  readonly historyBudget: number;
  readonly maxOutputTokens: number;
}

const SMALL_LOCAL: ChatProfile = {
  cls: "small-local",
  mode: "direct",
  maxSteps: 1,
  staticTranscriptBudget: 10_000,
  staticFolderBudget: 4_500,
  dynamicBudget: 4_500,
  retrieveK: 10,
  historyTurns: 6,
  historyBudget: 3_000,
  maxOutputTokens: 1_536,
};

const LARGE_LOCAL: ChatProfile = {
  cls: "large-local",
  mode: "agentic",
  maxSteps: 5,
  staticTranscriptBudget: 16_000,
  staticFolderBudget: 6_000,
  dynamicBudget: 8_000,
  retrieveK: 12,
  historyTurns: 10,
  historyBudget: 4_500,
  maxOutputTokens: 2_500,
};

const CLOUD: ChatProfile = {
  cls: "cloud",
  mode: "agentic",
  maxSteps: 6,
  staticTranscriptBudget: 24_000,
  staticFolderBudget: 8_000,
  dynamicBudget: 12_000,
  retrieveK: 14,
  historyTurns: 12,
  historyBudget: 6_000,
  maxOutputTokens: 4_096,
};

const PROMPT_OVERHEAD_TOKENS = 1_200;

/** Pick the Ask profile for the active model and clamp if its window is tight. */
export function chatProfile(model: {
  modelId: string;
  isLocal: boolean;
  contextWindow: number | null;
}): ChatProfile {
  const base = !model.isLocal
    ? CLOUD
    : /(?:^|[^\d])(?:26|27|31|32|35|70)b/i.test(model.modelId)
      ? LARGE_LOCAL
      : SMALL_LOCAL;

  const win = model.contextWindow;
  if (win === null) return base;

  const maxOut = Math.min(
    base.maxOutputTokens,
    Math.max(512, Math.floor(win * 0.25)),
  );
  const available = Math.max(1_500, win - maxOut - PROMPT_OVERHEAD_TOKENS);
  const desired =
    base.staticTranscriptBudget + base.dynamicBudget + base.historyBudget;
  if (desired <= available) {
    return maxOut === base.maxOutputTokens
      ? base
      : { ...base, maxOutputTokens: maxOut };
  }

  const ratio = available / desired;
  return {
    ...base,
    maxOutputTokens: maxOut,
    staticTranscriptBudget: Math.max(
      800,
      Math.floor(base.staticTranscriptBudget * ratio),
    ),
    staticFolderBudget: Math.max(
      600,
      Math.floor(base.staticFolderBudget * ratio),
    ),
    dynamicBudget: Math.max(600, Math.floor(base.dynamicBudget * ratio)),
    historyBudget: Math.max(400, Math.floor(base.historyBudget * ratio)),
  };
}
