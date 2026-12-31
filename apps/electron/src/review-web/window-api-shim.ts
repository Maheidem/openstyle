import type { CalendarEvent } from "@openstyle/validations";
import type { OpenstyleApi } from "../preload";
import type { AgentRow } from "../shared/agents";
import type { AudioPlaybackMode } from "../shared/audio-playback";
import type { ChatBubbleScope, ChatBubbleShown } from "../shared/chat-bubble";
import type { MeetingDevicePlan } from "../shared/meeting-devices";
import type { OnboardingDraft, OnboardingState } from "../shared/onboarding";
import type { PillCancelMode } from "../shared/pill-cancel";
import type { TrayScheduleState } from "../shared/tray-popover";

type Listener<A extends unknown[]> = (...args: A) => void;

class ChannelBus {
  private map = new Map<string, Set<Listener<unknown[]>>>();

  on<A extends unknown[]>(channel: string, cb: Listener<A>): () => void {
    let set = this.map.get(channel);
    if (!set) {
      set = new Set();
      this.map.set(channel, set);
    }
    const wrapped = cb as Listener<unknown[]>;
    set.add(wrapped);
    return () => {
      set?.delete(wrapped);
    };
  }

  emit(channel: string, ...args: unknown[]): void {
    const set = this.map.get(channel);
    if (!set) return;
    for (const cb of [...set]) {
      try {
        cb(...args);
      } catch {
        // Keep other listeners running in review mode.
      }
    }
  }
}

export interface ReviewSimControls {
  emitHotkeyDown: (language?: string) => void;
  emitHotkeyUp: () => void;
  emitAudioLevel: (level: number) => void;
  toggleMeetingRecording: () => void;
}

declare global {
  interface Window {
    __openstyleReviewSim?: ReviewSimControls;
  }
}

/**
 * Installs a synchronous, TypeScript-checked browser shim for `window.api`
 * (`OpenstyleApi`) so the real Electron renderer runs cleanly in any browser
 * during `pnpm review:web` without touching Electron production bundles.
 *
 * IMPORTANT: Must stay 100% synchronous (no await / dynamic import before
 * assigning `window.api`) because `dashboard.tsx:40,70` and `pill.tsx:18`
 * call `window.api` at module load.
 */
export function installReviewWindowApi(): void {
  if (typeof window === "undefined" || window.api) return;

  const bus = new ChannelBus();
  const listen =
    <A extends unknown[] = []>(channel: string) =>
    (callback: (...args: A) => void): (() => void) =>
      bus.on(channel, callback);

  let meetingStatus: "idle" | "recording" | "finalizing" = "idle";
  let meetingId: string | null = null;
  let startedAt: number | null = null;
  let pausedAt: number | null = null;
  let levelTimer: number | null = null;
  let onboardingState: OnboardingState = { step: 0, draft: {} };
  let autoUpdate = true;
  let updateChannel: "stable" | "dev" = "dev";
  let launchAtStartup = true;
  let showDashboardOnLaunch = true;
  let pillPosition = "bottom";
  let armedEvent: { eventId: string; start: number } | null = null;
  let bubbleScope: ChatBubbleScope = { kind: "all" };
  let bubbleOpenCount = 1;

  const now = Date.now();
  const sampleEvents: CalendarEvent[] = [
    {
      id: "evt_review_next",
      title: "Design System v1.0 · Mac Review",
      start: now + 25 * 60_000,
      end: now + 70 * 60_000,
      url: null,
      attendees: [
        { name: "Ana Ribeiro", email: "ana@example.com", isOrganizer: true },
        {
          name: "Carlos Mendes",
          email: "carlos@example.com",
          isOrganizer: false,
        },
      ],
    },
    {
      id: "evt_review_later",
      title: "Core ML ASR Latency Check-in",
      start: now + 150 * 60_000,
      end: now + 180 * 60_000,
      url: null,
      attendees: [
        {
          name: "Carlos Mendes",
          email: "carlos@example.com",
          isOrganizer: true,
        },
      ],
    },
  ];

  const sampleAgents: AgentRow[] = [
    {
      tool: "claude",
      name: "openstyle",
      found: true,
      state: "added",
      cliPath: "/usr/local/bin/claude",
      fallbackCommand: "claude mcp add openstyle openstyle-mcp",
    },
    {
      tool: "pi",
      name: "openstyle",
      found: true,
      state: "not-added",
      cliPath: "/usr/local/bin/pi",
      fallbackCommand: "pi mcp add openstyle openstyle-mcp",
    },
    {
      tool: "codex",
      name: "openstyle",
      found: false,
      state: "not-found",
      cliPath: null,
      fallbackCommand: "codex mcp add openstyle openstyle-mcp",
    },
  ];

  const defaultDevices: MeetingDevicePlan = {
    input: {
      uid: "BuiltInMicrophoneDevice",
      name: "MacBook Pro Microphone",
      transport: "bltn",
    },
    inputName: "MacBook Pro Microphone",
    output: {
      uid: "BuiltInSpeakerDevice",
      name: "MacBook Pro Speakers",
      transport: "bltn",
    },
    skippedInput: null,
    changed: false,
    previous: null,
  };

  function stopLevelLoop(): void {
    if (levelTimer !== null) {
      window.clearInterval(levelTimer);
      levelTimer = null;
    }
  }

  function startLevelLoop(): void {
    stopLevelLoop();
    levelTimer = window.setInterval(() => {
      if (meetingStatus !== "recording" || pausedAt !== null || !meetingId) {
        return;
      }
      bus.emit("meeting:level", {
        meetingId,
        source: "mic",
        rms: 0.12 + Math.random() * 0.38,
      });
      bus.emit("meeting:level", {
        meetingId,
        source: "system",
        rms: 0.08 + Math.random() * 0.42,
      });
    }, 180);
  }

  function broadcastMeetingStatus(): void {
    bus.emit("meeting:status-changed", meetingStatus, startedAt, pausedAt);
  }

  const traySchedule = (): TrayScheduleState => ({
    event: {
      id: sampleEvents[0].id,
      title: sampleEvents[0].title,
      start: sampleEvents[0].start,
      end: sampleEvents[0].end,
    },
    armed: armedEvent,
  });

  const api: OpenstyleApi = {
    platform: "darwin",
    isE2E: false,
    defaultHotkey: "Fn",
    defaultChatHotkey: "Control+Alt+K",

    pasteText: async (text: string) => {
      await navigator.clipboard?.writeText(text).catch(() => {});
    },
    copyText: async (text: string) => {
      await navigator.clipboard?.writeText(text).catch(() => {});
    },
    prepareSystemAudio: async () => {},
    restoreSystemAudio: async () => {},
    setHotkeyMode: () => {},
    hidePill: () => {},
    meetingPillExitDone: () => {},
    setPillExpanded: () => {},
    setPillCaptions: () => {},

    meetingSendMicChunk: () => {},
    meetingCaptureError: () => {},
    startMeetingRecording: async () => {
      meetingStatus = "recording";
      meetingId = `meet_review_live_${Date.now()}`;
      startedAt = Date.now();
      pausedAt = null;
      broadcastMeetingStatus();
      startLevelLoop();
      return { ok: true, id: meetingId };
    },
    getMeetingDevices: async () => defaultDevices,
    stopMeetingRecording: async () => {
      stopLevelLoop();
      meetingStatus = "idle";
      meetingId = null;
      startedAt = null;
      pausedAt = null;
      broadcastMeetingStatus();
      return { ok: true };
    },
    pauseMeetingRecording: async () => {
      if (meetingStatus === "recording" && pausedAt === null) {
        pausedAt = Date.now();
        broadcastMeetingStatus();
      }
      return { ok: true };
    },
    resumeMeetingRecording: async () => {
      if (meetingStatus === "recording" && pausedAt !== null && startedAt) {
        startedAt += Date.now() - pausedAt;
        pausedAt = null;
        broadcastMeetingStatus();
      }
      return { ok: true };
    },
    getMeetingStatus: async () => ({
      status: meetingStatus,
      meetingId,
      startedAt,
      pausedAt,
      supported: true,
    }),
    probeMeetingSystemAudio: async () => "ok",
    openAudioCaptureSettings: () => {},

    calendarStatus: async () => "fullAccess",
    calendarRequest: async () => "fullAccess",
    calendarListToday: async () => sampleEvents,
    calendarListRange: async () => sampleEvents,
    calendarOpenSettings: () => {},
    revealMeetingInFinder: async () => true,
    onMeetingLevel: listen("meeting:level"),
    onMeetingStatusChanged: listen("meeting:status-changed"),

    showErrorDialog: async () => {},
    getServerPort: async () => Number(window.location.port || 8787),
    getPathForFile: (file: File) => file.name,
    pickImportFile: async () => ({
      path: "/Users/demo/Recordings/voice-note.m4a",
      size: 4_820_000,
    }),
    importAudioFile: async () => ({
      ok: true,
      raw: "review mode simulated audio import transcript",
      cleaned: "Review mode simulated audio import transcript.",
      model: "local-mlx/qwen3-0.6b-8bit",
      audioDurationMs: 18_400,
      durationMs: 1_200,
    }),
    abortJob: () => {},
    pickMeetingAudioFile: async () => "/Users/demo/Recordings/sync-call.m4a",
    meetingImportFileDate: async () => Date.now() - 3_600_000,
    importMeetingAudio: async () => ({
      ok: false,
      error: "Simulated in browser review mode (no real transcription).",
    }),

    // Point the real renderer at same-origin so the Review Gateway proxies
    // `/api/*` and `/stream` to the isolated seeded server (injecting Bearer
    // and stripping LAN Origin). Known quirk: `isRemoteServer()` returns true.
    getServerUrl: async () => window.location.origin,
    setServerUrl: async (url: string) => url,
    getServerToken: async () => "",
    setServerToken: async (token: string) => token,
    onServerChanged: listen("server:changed"),

    openLogsFolder: async () => true,
    getDiskUsage: async () => ({
      meetingsBytes: 612_400_000,
      modelsBytes: 3_840_000_000,
    }),
    openExternal: async (url: string) => {
      window.open(url, "_blank", "noopener,noreferrer");
      return true;
    },

    onHotkeyDown: listen("hotkey:down"),
    updateLanguageHotkeys: () => {},
    onHotkeyUp: listen("hotkey:up"),
    onPillCancel: listen("pill:cancel"),
    checkMicPermission: async () => "granted",
    requestMicPermission: async () => "granted",
    checkAccessibilityPermission: async () => true,
    checkLinuxSetup: async () => null,
    openAccessibilitySettings: () => {},
    openMicSettings: () => {},

    setOnboardingComplete: () => {
      window.location.href = "/today";
    },
    getOnboardingState: async () => onboardingState,
    setOnboardingState: async (patch: {
      step?: number;
      draft?: OnboardingDraft;
    }) => {
      onboardingState = {
        step: patch.step ?? onboardingState.step,
        draft: { ...onboardingState.draft, ...(patch.draft ?? {}) },
      };
    },

    startHotkeyRecording: () => {},
    stopHotkeyRecording: () => {},
    onHotkeyRecordModifiers: listen("hotkey-record:modifiers"),
    onHotkeyRecordCaptured: listen("hotkey-record:captured"),
    onHotkeyRecordReleased: listen("hotkey-record:released"),
    onHotkeyRecordCancel: listen("hotkey-record:cancel"),

    checkForUpdate: async () => null,
    downloadUpdate: () => {},
    installUpdate: () => {},
    onUpdateConfirmStopRecording: listen("updater:confirm-stop-recording"),
    takeUpdateStopConfirm: async () => false,
    onUpdateAvailable: listen("updater:available"),
    onUpdateDownloaded: listen("updater:downloaded"),
    onUpdateDownloading: listen("updater:downloading"),
    onUpdateError: listen("updater:error"),
    onUpdateCleared: listen("updater:cleared"),

    getAutoUpdate: async () => autoUpdate,
    setAutoUpdate: (enabled: boolean) => {
      autoUpdate = enabled;
    },
    getUpdateChannel: async () => ({
      channel: updateChannel,
      version: "3.3.0-review",
    }),
    setUpdateChannel: async (channel: "stable" | "dev") => {
      updateChannel = channel;
    },
    getLaunchAtStartup: async () => launchAtStartup,
    setLaunchAtStartup: (enabled: boolean) => {
      launchAtStartup = enabled;
    },
    getShowDashboardOnLaunch: async () => showDashboardOnLaunch,
    setShowDashboardOnLaunch: (enabled: boolean) => {
      showDashboardOnLaunch = enabled;
    },

    getFrontmostApp: async () => "Slack",
    getOpenAppCandidates: async () => [
      { label: "Slack", match: "com.tinyspeck.slackmacgap" },
      { label: "Mail", match: "com.apple.mail" },
      { label: "Linear", match: "com.linear" },
    ],

    getPillPosition: async () => pillPosition,
    setPillPosition: (pos: string) => {
      pillPosition = pos;
      bus.emit("settings:pill-position-changed", pos);
    },
    onPillPositionChanged: listen("settings:pill-position-changed"),

    sendOutputModeChanged: (mode: string) =>
      bus.emit("settings:output-mode-changed", mode),
    onOutputModeChanged: listen("settings:output-mode-changed"),
    sendSoundEnabledChanged: (enabled: boolean) =>
      bus.emit("settings:sound-enabled-changed", enabled),
    onSoundEnabledChanged: listen("settings:sound-enabled-changed"),
    sendPillCancelModeChanged: (mode: PillCancelMode) =>
      bus.emit("settings:pill-cancel-mode-changed", mode),
    onPillCancelModeChanged: listen("settings:pill-cancel-mode-changed"),
    sendAudioPlaybackModeChanged: (mode: AudioPlaybackMode) =>
      bus.emit("settings:audio-playback-mode-changed", mode),
    onAudioPlaybackModeChanged: listen("settings:audio-playback-mode-changed"),
    sendCleanupContextChanged: () =>
      bus.emit("settings:cleanup-context-changed"),
    onCleanupContextChanged: listen("settings:cleanup-context-changed"),

    onHotkeyError: listen("hotkey:error"),
    sendAudioLevel: (level: number) => bus.emit("audio:level", level),
    onAudioLevel: listen("audio:level"),
    sendTranscriptionDone: () => bus.emit("transcription:done"),
    onTranscriptionDone: listen("transcription:done"),
    onFullscreenChanged: listen("fullscreen:changed"),

    setChatSelection: (scope: ChatBubbleScope | null) => {
      bubbleScope = scope ?? { kind: "all" };
    },
    refreshChatHotkey: () => {},
    onChatBubbleShown: listen("chat-bubble:shown"),
    getChatBubbleState: async (): Promise<ChatBubbleShown | null> => ({
      scope: bubbleScope,
      openCount: bubbleOpenCount++,
    }),
    onChatBubbleHidden: listen("chat-bubble:hidden"),
    hideChatBubble: () => {},
    setChatBubbleHeight: () => {},
    openChatBubbleThreadInAsk: (threadId: string) => {
      window.location.href = `/ask?thread=${encodeURIComponent(threadId)}`;
    },
    openChatBubbleCite: (meetingIdArg: string) => {
      window.location.href = `/meetings?meeting=${encodeURIComponent(meetingIdArg)}`;
    },

    getTrayPopoverState: async () => ({
      version: "3.3.0-review",
      hotkey: "Fn",
      hotkeyMode: "hold",
      dictating: false,
      meetingsAvailable: true,
      update: "idle",
      onboardingActive: false,
      visible: true,
    }),
    onTrayPopoverShown: listen("tray-popover:shown"),
    setTrayPopoverHeight: () => {},
    onTrayPopoverHidden: listen("tray-popover:hidden"),
    hideTrayPopover: () => {},
    openFromTrayPopover: (target) => {
      const dest =
        target === "settings"
          ? "/settings"
          : target === "history"
            ? "/today"
            : "/meetings";
      window.location.href = dest;
    },
    openMeetingFromTrayPopover: (id: string) => {
      window.location.href = `/meetings?meeting=${encodeURIComponent(id)}`;
    },
    quitFromTrayPopover: () => {},
    getTraySchedule: async () => traySchedule(),
    armRecordWhenItStarts: async (eventId: string) => {
      armedEvent = { eventId, start: sampleEvents[0].start };
      bus.emit("tray-popover:schedule-changed");
      return traySchedule();
    },
    disarmRecordWhenItStarts: async () => {
      armedEvent = null;
      bus.emit("tray-popover:schedule-changed");
      return traySchedule();
    },
    linkEventToNextStart: async () => true,
    onTrayScheduleChanged: listen("tray-popover:schedule-changed"),

    onDataChanged: listen("data:changed"),
    getMcpStatus: async () => ({
      port: Number(window.location.port || 8787),
      launcherPath: "/Applications/Openstyle.app/Contents/Resources/mcp",
      name: "openstyle",
    }),
    listAgents: async () => sampleAgents.map((a) => ({ ...a })),
    rescanAgents: async () => sampleAgents.map((a) => ({ ...a })),
    addAgent: async (tool) => {
      const row = sampleAgents.find((a) => a.tool === tool);
      if (row) row.state = "added";
      return row ? { ...row } : sampleAgents[0];
    },
    removeAgent: async (tool) => {
      const row = sampleAgents.find((a) => a.tool === tool);
      if (row) row.state = "not-added";
      return row ? { ...row } : sampleAgents[0];
    },
  };

  (window as unknown as { api: OpenstyleApi }).api = api;

  window.__openstyleReviewSim = {
    emitHotkeyDown: (language?: string) =>
      bus.emit("hotkey:down", language ? { language } : undefined),
    emitHotkeyUp: () => bus.emit("hotkey:up"),
    emitAudioLevel: (level: number) => bus.emit("audio:level", level),
    toggleMeetingRecording: () => {
      if (meetingStatus === "recording") {
        void api.stopMeetingRecording();
      } else {
        void api.startMeetingRecording();
      }
    },
  };
}
