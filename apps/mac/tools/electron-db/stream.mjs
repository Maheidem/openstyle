// The live connections of the Electron app with a false WebSocket: what each provider sends and says
// for random events. The Rust machines get the same events.
import { registerHooks } from "node:module";
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
let trace = [];
let socket;
class False {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSED = 3;
  readyState = 0;
  handlers = {};
  constructor(url, options) {
    socket = this;
    this.url = url;
    this.headers = options?.headers ?? {};
  }
  on(name, run) {
    this.handlers[name] = run;
  }
  send(data) {
    trace.push(
      typeof data === "string"
        ? ["text", data]
        : ["bytes", Buffer.from(data).toString("hex")],
    );
  }
  close() {
    this.readyState = 3;
  }
}
globalThis.FalseSocket = False;
registerHooks({
  resolve: (name, context, next) =>
    name === "ws"
      ? {
          url: "data:text/javascript,export default globalThis.FalseSocket",
          shortCircuit: true,
        }
      : next(name, context),
});
globalThis.fetch = async () => Response.json({ token: "one-time" });
let late, beat;
globalThis.setTimeout = (run) => {
  late = run;
  return run;
};
globalThis.clearTimeout = (run) => {
  if (late === run) late = undefined;
};
globalThis.setInterval = (run) => {
  beat = run;
  return run;
};
globalThis.clearInterval = (run) => {
  if (beat === run) beat = undefined;
};

const names = {
  deepgram: "DeepgramTranscriptionProvider",
  elevenlabs: "ElevenLabsTranscriptionProvider",
  soniox: "SonioxTranscriptionProvider",
  openai: "OpenAITranscriptionProvider",
};
const providers = {};
for (const [id, name] of Object.entries(names)) {
  const module = await server(`streaming/providers/${id}.ts`);
  providers[id] = new module[name]();
}
const { buildAsrVocabularyBias } = await server("vocabulary-bias.ts");

let seed = 5;
const random = (n) => {
  seed = (seed * 48271) % 2147483647;
  return seed % n;
};
const pick = (list) => list[random(list.length)];
const WORDS =
  "hello Hello world the report the Report at nine <fin> . , ok".split(" ");
const words = () =>
  pick(["", " ", ""]) +
  Array.from({ length: random(5) }, () => pick(WORDS)).join(" ");
// ElevenLabs says the end of the last part again.
let told = [];
const again = () => {
  const own = "a b c d e f g h i j k l"
    .split(" ")
    .slice(random(6), 6 + random(6));
  const text = [...told.slice(-random(8) || told.length), ...own].join(" ");
  told = text.split(" ");
  return random(3) ? text : text.toUpperCase();
};
const MODELS = {
  deepgram: ["deepgram/nova-3", "nova-2-general", "base"],
  elevenlabs: ["elevenlabs/scribe_v2", "scribe_v2_realtime", "other"],
  soniox: ["soniox/stt-rt-v4"],
  openai: ["openai/gpt-live-transcribe", "gpt-4o-transcribe"],
};
const MESSAGES = {
  deepgram: () =>
    pick([
      () => ({
        type: "Results",
        is_final: random(2) === 0,
        channel: { alternatives: [{ transcript: words() }] },
      }),
      () => ({ type: "Metadata" }),
      () => ({ type: "Results" }),
    ])(),
  elevenlabs: () => ({
    message_type: pick([
      "session_started",
      "partial_transcript",
      "partial_transcript",
      "partial_transcript",
      "committed_transcript",
      "committed_transcript",
      "committed_transcript_with_timestamps",
      random(4) ? "partial_transcript" : "auth_error",
      random(4) ? "committed_transcript" : "rate_limited",
      random(4) ? "x" : "error",
    ]),
    text: random(8) ? (random(2) ? again() : words()) : undefined,
    error: random(2) ? "bad" : undefined,
  }),
  soniox: () =>
    pick([
      ...Array(8).fill(() => ({
        tokens: Array.from({ length: random(4) }, () => ({
          text: random(9) ? words() : undefined,
          is_final: random(2) === 0,
          translation_status: pick([undefined, "original", "translation"]),
        })),
        finished: random(6) === 0 || undefined,
      })),
      () => ({ finished: true }),
      () => ({
        error_code: pick([0, 401]),
        error_message: pick(["no", undefined]),
      }),
    ])(),
  openai: () => {
    const type = pick([
      "session.updated",
      "session.created",
      "conversation.item.input_audio_transcription.delta",
      "conversation.item.input_audio_transcription.delta",
      "conversation.item.input_audio_transcription.delta",
      "conversation.item.input_audio_transcription.completed",
      "other",
      random(3) ? "other" : "error",
    ]);
    return {
      type,
      delta: random(6) ? words() : undefined,
      transcript: random(2) ? words() : undefined,
      error: random(2) ? { message: "broken" } : undefined,
      message: random(2) ? "also" : undefined,
    };
  },
};

const runs = [];
for (let n = 0; n < 4000; n++) {
  const provider = pick(Object.keys(names));
  const model = pick(MODELS[provider]);
  const languages = pick([[], ["pt"], ["en", "de"]]);
  const translate = random(3) === 0;
  const terms = pick([
    [],
    ["Ana Lima", "Nguyen", "a very long name of a product"],
  ]);
  const notes = pick([undefined, "Ana Lima: client"]);
  const context = pick([
    null,
    "Slack",
    JSON.stringify({ app: "Mail", windowTitle: " Inbox ", url: "" }),
    JSON.stringify({ title: "t".repeat(300) }),
  ]);
  trace = [];
  late = beat = undefined;
  let over = false;
  const say =
    (name) =>
    (...values) => {
      if (over) return;
      trace.push([name, ...values.slice(0, 1)]);
      over = name !== "partial";
    };
  const session = providers[provider].openStreamingSession({
    apiKey: "k",
    model,
    languages,
    translate,
    bias: buildAsrVocabularyBias(provider, model, terms, true, notes),
    appContext: context,
    callbacks: {
      onReady: () => {},
      onPartial: say("partial"),
      onFinal: say("final"),
      onError: say("fault"),
      onClose: say("closed"),
    },
  });
  await new Promise((done) => setImmediate(done));
  const steps = [];
  const step = (event, value, run) => {
    trace = [];
    run();
    steps.push([event, value, trace]);
  };
  // Sound can come before the connection is there.
  const before = Array.from({ length: random(3) }, () =>
    Buffer.from(
      Int16Array.from({ length: 1 + random(40) }, () => random(65536) - 32768)
        .buffer,
    ),
  );
  const buffer = (b) => b.buffer.slice(b.byteOffset, b.byteOffset + b.length);
  for (const pcm of before) session.sendAudio(buffer(pcm));
  let committed = random(4) === 0;
  if (committed) session.commit();
  step(
    "open",
    { sound: before.map((b) => b.toString("hex")), committed },
    () => {
      socket.readyState = 1;
      socket.handlers.open();
      // OpenAI takes nothing before this.
      if (provider === "openai")
        socket.handlers.message(JSON.stringify({ type: "session.created" }));
    },
  );
  for (let i = 0; i < 14 && !over; i++) {
    const what = random(10);
    if (what === 0 && !committed) {
      committed = true;
      step("commit", null, () => session.commit());
    } else if (what < 3 && !committed) {
      const pcm = Buffer.from(
        Int16Array.from({ length: 1 + random(40) }, () => random(65536) - 32768)
          .buffer,
      );
      step("sound", pcm.toString("hex"), () => session.sendAudio(buffer(pcm)));
    } else if (what === 3 && beat) step("tick", null, () => beat());
    else if (what === 4 && committed) {
      step("late", null, () => late());
    } else {
      const text = random(20)
        ? JSON.stringify(MESSAGES[provider]())
        : "not json";
      step("message", text, () => socket.handlers.message(text));
    }
  }
  runs.push({
    provider,
    model,
    languages,
    translate,
    terms,
    notes,
    context,
    url: `${socket.url}`,
    key: socket.headers.Authorization ?? null,
    steps,
  });
}
process.stdout.write(`\n${JSON.stringify(runs)}`);
