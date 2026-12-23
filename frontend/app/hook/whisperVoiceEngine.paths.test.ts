// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * The Whisper capture-and-send voice engine, one behaviour per test: when it is available, which
 * microphone it asks for and what each refusal reports, how both capture modes (webm from a
 * MediaRecorder, WAV from raw PCM) cut speech into utterances on silence and on the length cap,
 * what is posted to the transcribe endpoint and how its answers and failures reach the pane, that
 * utterances are applied in the order they were spoken, what stopping releases, what a start does when
 * srv says the engine is not set up, and the level the mic button shows. The microphone, the audio graph,
 * the recorder and `fetch` are fakes; the level reading is set by the test. `fetchMock` sees the
 * transcribe requests only; the question a start asks srv first goes to `statusMock`.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ settings: {} as Record<string, unknown>, rms: 0, polls: 0 }));

vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: (key: string) => () => h.settings[key] }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://srv:1" }));
vi.mock("@/app/store/auth-headers", () => ({
    authHeaders: (extra: Record<string, string> = {}) => ({ ...extra, "X-Auth": "key" }),
}));
vi.mock("./audioLevel", async (original) => ({
    ...(await original<typeof import("./audioLevel")>()),
    computeRms: () => {
        h.polls++;
        return h.rms;
    },
}));

import type { PaneVoiceHandle } from "./useVoiceInput";
import { createWhisperVoiceSession, pickMime } from "./whisperVoiceEngine";

class FakeTrack {
    stop = vi.fn();
}
class FakeProcessor {
    onaudioprocess: ((e: AudioProcessingEvent) => void) | null = null;
    connect = vi.fn();
    disconnect = vi.fn();
}
class FakeAnalyser {
    fftSize = 0;
    connect = vi.fn();
}
class FakeAudioContext {
    static instances: FakeAudioContext[] = [];
    static failConstruct = false;
    static failClose = false;
    options: { sampleRate?: number } | undefined;
    destination = {};
    analyser: FakeAnalyser | null = null;
    processor: FakeProcessor | null = null;
    processorArgs: number[] = [];
    source = { connect: vi.fn() };
    close = vi.fn(async () => {
        if (FakeAudioContext.failClose) throw new Error("close failed");
    });
    constructor(options?: { sampleRate?: number }) {
        if (FakeAudioContext.failConstruct) throw new Error("bad rate");
        this.options = options;
        FakeAudioContext.instances.push(this);
    }
    createMediaStreamSource = vi.fn(() => this.source);
    createAnalyser = vi.fn(() => (this.analyser = new FakeAnalyser()));
    createScriptProcessor = vi.fn((...args: number[]) => {
        this.processorArgs = args;
        return (this.processor = new FakeProcessor());
    });
}
class FakeRecorder {
    static instances: FakeRecorder[] = [];
    static supported: string[] = ["audio/webm;codecs=opus", "audio/webm", "audio/ogg;codecs=opus", "audio/mp4"];
    static stopThrows = false;
    /** Like a real MediaRecorder: the last chunk is handed over a moment after stop(), not inside it. */
    static asyncStop = false;
    static isTypeSupported(mime: string) {
        return FakeRecorder.supported.includes(mime);
    }
    state = "inactive";
    ondataavailable: ((e: { data: Blob }) => void) | null = null;
    onstop: (() => void) | null = null;
    starts = 0;
    constructor(
        public stream: unknown,
        public options: { mimeType: string }
    ) {
        FakeRecorder.instances.push(this);
    }
    start() {
        this.state = "recording";
        this.starts++;
    }
    stop() {
        if (FakeRecorder.stopThrows) throw new Error("stop failed");
        this.state = "inactive";
        if (FakeRecorder.asyncStop) setTimeout(() => this.onstop?.(), 5);
        else this.onstop?.();
    }
    emit(text: string) {
        this.ondataavailable?.({ data: new Blob([text]) });
    }
}

let tracks: FakeTrack[];
const getUserMedia = vi.fn();
const fetchMock = vi.fn();
const statusMock = vi.fn();
const fetchByRoute = (url: string, init?: RequestInit) =>
    String(url).includes("/api/v1/voice/status") ? statusMock(url, init) : fetchMock(url, init);
const errors = vi.fn();
const onErrorEvent = (e: Event) => errors((e as CustomEvent).detail);

const okJson = (body: unknown) => ({ ok: true, status: 200, json: async () => body });
const failJson = (status: number, body: unknown) => ({ ok: false, status, json: async () => body });

const setMediaDevices = (value: unknown) =>
    Object.defineProperty(navigator, "mediaDevices", { value, configurable: true });
const setLanguage = (value: string) => Object.defineProperty(navigator, "language", { value, configurable: true });

beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000_000);
    h.settings = {};
    h.rms = 0;
    h.polls = 0;
    tracks = [];
    FakeAudioContext.instances = [];
    FakeAudioContext.failConstruct = false;
    FakeAudioContext.failClose = false;
    FakeRecorder.instances = [];
    FakeRecorder.supported = ["audio/webm;codecs=opus", "audio/webm", "audio/ogg;codecs=opus", "audio/mp4"];
    FakeRecorder.stopThrows = false;
    FakeRecorder.asyncStop = false;
    getUserMedia.mockReset();
    getUserMedia.mockImplementation(async () => {
        tracks = [new FakeTrack(), new FakeTrack()];
        return { getTracks: () => tracks };
    });
    fetchMock.mockReset();
    fetchMock.mockImplementation(async () => okJson({ text: "hello" }));
    statusMock.mockReset();
    statusMock.mockImplementation(async () => okJson({ engine: "groq", ready: true, missing: null, error: null }));
    errors.mockReset();
    setMediaDevices({ getUserMedia });
    setLanguage("en-US");
    vi.stubGlobal("AudioContext", FakeAudioContext);
    vi.stubGlobal("MediaRecorder", FakeRecorder);
    vi.stubGlobal("fetch", fetchByRoute);
    window.addEventListener("voice-input-error", onErrorEvent);
});
afterEach(() => {
    window.removeEventListener("voice-input-error", onErrorEvent);
    vi.unstubAllGlobals();
    vi.useRealTimers();
    Reflect.deleteProperty(navigator, "mediaDevices");
});

/** What the engine asks the browser's own audio processing for by name, so a television in the room stays under the voice gate. */
const PROCESSING = { echoCancellation: true, noiseSuppression: true, autoGainControl: true };

const makeHandle = () => ({ appendFinal: vi.fn(), setInterim: vi.fn() }) satisfies PaneVoiceHandle;
const flush = () => vi.advanceTimersByTimeAsync(0);
const tick = (ms: number) => vi.advanceTimersByTimeAsync(ms);

function open(local = false, withHandle = true) {
    h.settings["voice:engine"] = local ? "whisper-local" : "groq";
    const session = createWhisperVoiceSession();
    const handle = makeHandle();
    if (withHandle) session.registerPane("blk", handle);
    return { session, handle };
}
async function listen(local = false, withHandle = true) {
    const o = open(local, withHandle);
    o.session.toggleListening();
    await flush();
    return o;
}
const recorder = () => FakeRecorder.instances[FakeRecorder.instances.length - 1];
const ctx = () => FakeAudioContext.instances[FakeAudioContext.instances.length - 1];

/** Feeds the WAV capture one audio block of the given samples. */
function block(samples: Float32Array | number[]) {
    const data = samples instanceof Float32Array ? samples : new Float32Array(samples);
    ctx().processor!.onaudioprocess!({
        inputBuffer: { getChannelData: (channel: number) => (channel === 0 ? data : new Float32Array(0)) },
    } as unknown as AudioProcessingEvent);
}
/** One spoken utterance in WAV mode: speech, a pause long enough to cut, then the cut. */
function wavUtterance(speech: number[] = [0.5, 0.5], pauseMs = 800) {
    block(speech);
    vi.advanceTimersByTime(400);
    block([0]);
    vi.advanceTimersByTime(pauseMs);
    block([0]);
}
const readBytes = async (blob: Blob) => {
    vi.useRealTimers();
    try {
        return await new Promise<DataView>((resolve) => {
            const reader = new FileReader();
            reader.onload = () => resolve(new DataView(reader.result as ArrayBuffer));
            reader.readAsArrayBuffer(blob);
        });
    } finally {
        vi.useFakeTimers();
    }
};
const ascii = (view: DataView, off: number, n: number) =>
    String.fromCharCode(...Array.from({ length: n }, (_, i) => view.getUint8(off + i)));

describe("availability", () => {
    it("is unavailable without a microphone API, and then does nothing", () => {
        for (const devices of [undefined, {}]) {
            setMediaDevices(devices);
            const session = createWhisperVoiceSession();
            expect(session.isAvailable()).toBe(false);
            session.registerPane("blk", makeHandle());
            session.toggleListening();
            expect(session.isListening()).toBe(false);
            expect(session.currentTargetId()).toBeNull();
            expect(session.lastError()).toBeNull();
            expect(session.lastErrorDetail()).toBeNull();
        }
        expect(getUserMedia).not.toHaveBeenCalled();
    });

    it("is unavailable where there is no navigator", () => {
        vi.stubGlobal("navigator", undefined);
        expect(createWhisperVoiceSession().isAvailable()).toBe(false);
    });

    it("is unavailable without an audio context", () => {
        vi.stubGlobal("AudioContext", undefined);
        expect(createWhisperVoiceSession().isAvailable()).toBe(false);
    });

    it("needs a media recorder for the webm engine, but not for the local WAV engine", () => {
        vi.stubGlobal("MediaRecorder", undefined);
        h.settings["voice:engine"] = "groq";
        expect(createWhisperVoiceSession().isAvailable()).toBe(false);
        h.settings["voice:engine"] = "whisper-local";
        expect(createWhisperVoiceSession().isAvailable()).toBe(true);
    });

    it("is available with everything present, and registering a pane targets it", () => {
        const { session } = open();
        expect(session.isAvailable()).toBe(true);
        expect(session.currentTargetId()).toBe("blk");
        expect(session.isListening()).toBe(false);
    });
});

describe("pickMime", () => {
    it("prefers opus in webm, then falls down the list", () => {
        expect(pickMime()).toBe("audio/webm;codecs=opus");
        FakeRecorder.supported = ["audio/webm", "audio/mp4"];
        expect(pickMime()).toBe("audio/webm");
        FakeRecorder.supported = ["audio/ogg;codecs=opus", "audio/mp4"];
        expect(pickMime()).toBe("audio/ogg;codecs=opus");
        FakeRecorder.supported = ["audio/mp4"];
        expect(pickMime()).toBe("audio/mp4");
    });

    it("answers audio/webm when nothing is supported, or there is no recorder", () => {
        FakeRecorder.supported = [];
        expect(pickMime()).toBe("audio/webm");
        vi.stubGlobal("MediaRecorder", undefined);
        expect(pickMime()).toBe("audio/webm");
    });
});

describe("starting capture", () => {
    it("asks for the default microphone, and says it is listening", async () => {
        const { session } = await listen();
        expect(getUserMedia).toHaveBeenCalledWith({ audio: PROCESSING });
        expect(session.isListening()).toBe(true);
    });

    it("asks for the chosen device exactly, but treats 'default' and none as no choice", async () => {
        h.settings["voice:inputDeviceId"] = "mic-2";
        await listen();
        expect(getUserMedia).toHaveBeenLastCalledWith({ audio: { ...PROCESSING, deviceId: { exact: "mic-2" } } });
        h.settings["voice:inputDeviceId"] = "default";
        await listen();
        expect(getUserMedia).toHaveBeenLastCalledWith({ audio: PROCESSING });
        h.settings["voice:inputDeviceId"] = "";
        await listen();
        expect(getUserMedia).toHaveBeenLastCalledWith({ audio: PROCESSING });
    });

    it("clears the last error it showed", async () => {
        const { session } = open();
        getUserMedia.mockRejectedValueOnce(Object.assign(new Error("x"), { name: "NotAllowedError" }));
        session.toggleListening();
        await flush();
        expect(session.lastError()).toBe("not-allowed");
        session.toggleListening();
        await flush();
        expect(session.lastError()).toBeNull();
        expect(session.isListening()).toBe(true);
    });

    it("webm mode: records in the chosen mime from a plain audio context, metering through an analyser", async () => {
        FakeRecorder.supported = ["audio/webm"];
        await listen();
        expect(ctx().options).toBeUndefined();
        expect(ctx().analyser!.fftSize).toBe(2048);
        expect(ctx().source.connect).toHaveBeenCalledWith(ctx().analyser);
        expect(recorder().options).toEqual({ mimeType: "audio/webm", audioBitsPerSecond: 24_000 });
        expect(recorder().state).toBe("recording");
        expect(recorder().starts).toBe(1);
    });

    it("WAV mode: captures 16 kHz mono PCM through a script processor wired to the output", async () => {
        await listen(true);
        expect(ctx().options).toEqual({ sampleRate: 16000 });
        expect(ctx().processorArgs).toEqual([4096, 1, 1]);
        expect(ctx().source.connect).toHaveBeenCalledWith(ctx().processor);
        expect(ctx().processor!.connect).toHaveBeenCalledWith(ctx().destination);
        expect(typeof ctx().processor!.onaudioprocess).toBe("function");
        expect(FakeRecorder.instances.length).toBe(0);
    });

    it("toggling while listening stops, and toggling again starts again", async () => {
        const { session } = await listen();
        session.toggleListening();
        await flush();
        expect(session.isListening()).toBe(false);
        session.toggleListening();
        await flush();
        expect(session.isListening()).toBe(true);
        expect(FakeAudioContext.instances.length).toBe(2);
    });
});

describe("refusals", () => {
    const refuse = async (name: string | undefined) => {
        const { session } = open();
        getUserMedia.mockRejectedValueOnce(name === undefined ? {} : Object.assign(new Error("x"), { name }));
        session.toggleListening();
        await flush();
        return session;
    };

    it.each([
        ["NotAllowedError", "not-allowed"],
        ["SecurityError", "not-allowed"],
        ["NotFoundError", "audio-capture"],
        ["OverconstrainedError", "audio-capture"],
        ["AbortError", "service-not-allowed"],
        [undefined, "service-not-allowed"],
    ])("a %s refusal is reported as %s, once, and nothing starts", async (name, code) => {
        const session = await refuse(name);
        expect(session.lastError()).toBe(code);
        expect(errors).toHaveBeenCalledTimes(1);
        expect(errors).toHaveBeenCalledWith(code);
        expect(session.isListening()).toBe(false);
        expect(FakeAudioContext.instances.length).toBe(0);
    });

    it("closes the microphone and stops listening when the audio graph can't be built", async () => {
        FakeAudioContext.failConstruct = true;
        const { session } = await listen();
        expect(session.lastError()).toBe("service-not-allowed");
        expect(errors).toHaveBeenCalledWith("service-not-allowed");
        expect(session.isListening()).toBe(false);
        expect(tracks.every((t) => t.stop.mock.calls.length === 1)).toBe(true);
    });
});

describe("cutting utterances (webm)", () => {
    const poll = async (rms: number, ms = 100) => {
        h.rms = rms;
        await tick(ms);
    };

    it("reads the level once every 100 ms", async () => {
        await listen();
        await tick(99);
        expect(h.polls).toBe(0);
        await tick(1);
        expect(h.polls).toBe(1);
        await tick(100);
        expect(h.polls).toBe(2);
        await tick(300);
        expect(h.polls).toBe(5);
    });

    it("cuts after 600 ms of silence following speech, and not a moment before", async () => {
        await listen();
        await poll(0.5, 400);
        await poll(0, 100); // silence noticed
        await poll(0, 500);
        expect(FakeRecorder.instances.length).toBe(1);
        expect(recorder().state).toBe("recording");
        await poll(0, 100);
        expect(FakeRecorder.instances.length).toBe(2);
    });

    it("counts a level exactly at the voice gate as speech, and a level just under it as no speech", async () => {
        const { handle } = await listen();
        recorder().emit("voice");
        await poll(0.0299, 400);
        await poll(0, 100);
        await poll(0, 800);
        expect(FakeRecorder.instances.length, "under the gate: nothing began").toBe(1);
        recorder().emit("voice");
        await poll(0.03, 400);
        await poll(0, 100);
        await poll(0, 800);
        expect(FakeRecorder.instances.length).toBe(2);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(handle.appendFinal).toHaveBeenCalledTimes(1);
    });

    it("counts a level between the floor and the gate as speech that has begun going on, and a level just under the floor as silence", async () => {
        await listen();
        await poll(0.5, 400);
        await poll(0.012, 900); // quiet speech holds the chunk open
        expect(FakeRecorder.instances.length).toBe(1);
        await poll(0.0119, 100);
        await poll(0.0119, 600);
        expect(FakeRecorder.instances.length).toBe(2);
    });

    it("cuts a chunk older than 6 s at a pause of 250 ms, so only the last chunk waits after the person stops", async () => {
        const { handle } = await listen();
        recorder().emit("voice");
        await poll(0.5, 6_500);
        await poll(0, 100);
        await poll(0, 200);
        expect(FakeRecorder.instances.length).toBe(1);
        await poll(0, 100);
        expect(FakeRecorder.instances.length).toBe(2);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(handle.appendFinal).toHaveBeenCalledWith("hello");
    });

    it("starts the silence over when speech comes back", async () => {
        await listen();
        await poll(0.5, 400);
        await poll(0, 400);
        await poll(0.5, 100);
        await poll(0, 100);
        await poll(0, 400);
        expect(FakeRecorder.instances.length).toBe(1);
        await poll(0, 200);
        expect(FakeRecorder.instances.length).toBe(2);
    });

    it("waits for speech: silence alone never cuts before the length cap", async () => {
        await listen();
        await poll(0, 11_900);
        expect(FakeRecorder.instances.length).toBe(1);
    });

    it("cuts at the 12 s cap whatever was heard, and sends only a segment with speech", async () => {
        const { handle } = await listen();
        await poll(0, 12_000);
        expect(FakeRecorder.instances.length).toBe(2);
        expect(fetchMock).not.toHaveBeenCalled();
        recorder().emit("voice");
        await poll(0.5, 12_000);
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(handle.appendFinal).toHaveBeenCalledWith("hello");
    });

    it("does not send what was recorded in a segment with no speech", async () => {
        await listen();
        recorder().emit("noise");
        await poll(0, 12_000);
        expect(FakeRecorder.instances.length).toBe(2);
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("ignores a piece of recording that has no data", async () => {
        await listen();
        recorder().ondataavailable!({ data: undefined as unknown as Blob });
        recorder().emit("x");
        await poll(0.5, 400);
        await poll(0, 900);
        expect((fetchMock.mock.calls[0][1].body as Blob).size).toBe(1);
    });

    it("posts the recorded data as one blob in the capture mime, then records the next utterance", async () => {
        FakeRecorder.supported = ["audio/webm"];
        await listen();
        recorder().emit("ab");
        recorder().emit("cde");
        await poll(0.5, 400);
        await poll(0, 900);
        const [, init] = fetchMock.mock.calls[0];
        expect((init.body as Blob).size).toBe(5);
        expect((init.body as Blob).type).toBe("audio/webm");
        expect(FakeRecorder.instances.length).toBe(2);
        expect(recorder().state).toBe("recording");
    });

    it("leaves out empty pieces of recording", async () => {
        await listen();
        recorder().emit("");
        recorder().emit("x");
        await poll(0.5, 400);
        await poll(0, 900);
        expect((fetchMock.mock.calls[0][1].body as Blob).size).toBe(1);
    });

    it("drops a blip shorter than 350 ms, and keeps one of exactly 350 ms", async () => {
        vi.setSystemTime(1_000_000);
        const { session } = await listen();
        recorder().emit("blip");
        // A cut at < 350 ms: the cap can't be used, so stop the recorder directly.
        h.rms = 0.5;
        await tick(100);
        recorder().stop();
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
        recorder().emit("edge");
        h.rms = 0.5;
        await tick(300);
        h.rms = 0.5;
        vi.advanceTimersByTime(50);
        recorder().stop();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(session.isListening()).toBe(true);
        recorder().emit("short");
        h.rms = 0.5;
        await tick(349);
        recorder().stop();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    it("sends nothing when the speech segment recorded no data", async () => {
        await listen();
        await poll(0.5, 400);
        await poll(0, 900);
        expect(fetchMock).not.toHaveBeenCalled();
        expect(FakeRecorder.instances.length).toBe(2);
    });

    it("does not stop a recorder that is already stopped", async () => {
        await listen();
        const first = recorder();
        const stop = vi.spyOn(first, "stop");
        first.state = "inactive";
        await poll(0.5, 400);
        await poll(0, 900);
        expect(stop).not.toHaveBeenCalled();
    });

    it("stops recording when stopped, without restarting, and sends what was said since the last cut", async () => {
        const { session, handle } = await listen();
        recorder().emit("voice");
        await poll(0.5, 400);
        session.toggleListening();
        await flush();
        expect(FakeRecorder.instances.length).toBe(1);
        expect(recorder().state).toBe("inactive");
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(handle.appendFinal).toHaveBeenCalledWith("hello");
    });

    it("sends nothing at a stop click when only noise was heard since the last cut", async () => {
        const { session } = await listen();
        recorder().emit("tv");
        await poll(0.02, 1_000);
        session.toggleListening();
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("logs one [perf] voice line for a dictation, once its last chunk is in the composer", async () => {
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        const { session } = await listen();
        recorder().emit("voice");
        await poll(0.5, 400);
        session.toggleListening();
        await flush();
        const lines = info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] voice"));
        expect(lines).toHaveLength(1);
        expect(lines[0]).toMatch(/chunks=1 audio=\d+\.\ds bytes=\d+ stop-to-text=\d+ms \(encode=\d+ms post=\d+ms apply=\d+ms\)/);
        info.mockRestore();
    });
});

describe("cutting utterances (WAV)", () => {
    it("sends a spoken utterance as a WAV blob, then starts the next one clean", async () => {
        const { handle } = await listen(true);
        wavUtterance();
        await flush();
        const [, init] = fetchMock.mock.calls[0];
        expect((init.body as Blob).type).toBe("audio/wav");
        expect(handle.appendFinal).toHaveBeenCalledWith("hello");
        wavUtterance();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    it("writes a 16 kHz mono 16-bit PCM WAV header and the clamped samples", async () => {
        await listen(true);
        wavUtterance([0, 1, -1, 2, -2, 0.5, -0.5]);
        await flush();
        const blob = fetchMock.mock.calls[0][1].body as Blob;
        const v = await readBytes(blob);
        const samples = 7 + 1 + 1;
        expect(blob.size).toBe(44 + samples * 2);
        expect(ascii(v, 0, 4)).toBe("RIFF");
        expect(v.getUint32(4, true)).toBe(36 + samples * 2);
        expect(ascii(v, 8, 4)).toBe("WAVE");
        expect(ascii(v, 12, 4)).toBe("fmt ");
        expect(v.getUint32(16, true)).toBe(16);
        expect(v.getUint16(20, true)).toBe(1);
        expect(v.getUint16(22, true)).toBe(1);
        expect(v.getUint32(24, true)).toBe(16000);
        expect(v.getUint32(28, true)).toBe(32000);
        expect(v.getUint16(32, true)).toBe(2);
        expect(v.getUint16(34, true)).toBe(16);
        expect(ascii(v, 36, 4)).toBe("data");
        expect(v.getUint32(40, true)).toBe(samples * 2);
        const pcm = Array.from({ length: 7 }, (_, i) => v.getInt16(44 + i * 2, true));
        expect(pcm).toEqual([0, 32767, -32768, 32767, -32768, Math.trunc(0.5 * 0x7fff), -16384]);
    });

    it("copies each block, so the engine reusing its buffer can't change what was captured", async () => {
        await listen(true);
        const reused = new Float32Array([0.5, 0.5]);
        block(reused);
        reused.fill(0);
        vi.advanceTimersByTime(400);
        block([0]);
        vi.advanceTimersByTime(800);
        block([0]);
        await flush();
        const v = await readBytes(fetchMock.mock.calls[0][1].body as Blob);
        expect(v.getInt16(44, true)).toBe(Math.trunc(0.5 * 0x7fff));
    });

    it("joins the blocks of an utterance in the order they arrived", async () => {
        await listen(true);
        block([0.25]);
        block([0.5]);
        vi.advanceTimersByTime(400);
        block([0]);
        vi.advanceTimersByTime(800);
        block([0]);
        await flush();
        const v = await readBytes(fetchMock.mock.calls[0][1].body as Blob);
        expect([v.getInt16(44, true), v.getInt16(46, true)]).toEqual([
            Math.trunc(0.25 * 0x7fff),
            Math.trunc(0.5 * 0x7fff),
        ]);
    });

    it("measures the level of each block as its root mean square", async () => {
        await listen(true);
        block([0.029, -0.029, 0.029, -0.029]);
        vi.advanceTimersByTime(12_000);
        block([0]);
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
        block([0.0301, -0.0301, 0.0301, -0.0301]);
        vi.advanceTimersByTime(400);
        block([0]);
        vi.advanceTimersByTime(800);
        block([0]);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    it("reads the first channel", async () => {
        await listen(true);
        const read = vi.fn((channel: number) => (channel === 0 ? new Float32Array([0.5]) : new Float32Array(0)));
        ctx().processor!.onaudioprocess!({ inputBuffer: { getChannelData: read } } as unknown as AudioProcessingEvent);
        expect(read).toHaveBeenCalledWith(0);
        expect(read).toHaveBeenCalledTimes(1);
    });

    it("cuts when the silence has lasted 600 ms, not 599", async () => {
        await listen(true);
        block([0.5]);
        vi.advanceTimersByTime(400);
        block([0]);
        vi.advanceTimersByTime(599);
        block([0]);
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        block([0]);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    it("starts each utterance with no speech heard and the cap counted from the last cut", async () => {
        await listen(true);
        wavUtterance();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        block([0]);
        vi.advanceTimersByTime(12_000);
        block([0]);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        block([0.5]);
        vi.advanceTimersByTime(11_000);
        block([0.5]);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    it("leaves out what an earlier stop left half captured", async () => {
        const { session } = await listen(true);
        block([0.5, 0.5]);
        session.toggleListening();
        await flush();
        session.toggleListening();
        await flush();
        wavUtterance([0.25]);
        await flush();
        expect((fetchMock.mock.calls[0][1].body as Blob).size).toBe(44 + 3 * 2);
    });

    it("drops a segment with no speech", async () => {
        await listen(true);
        block([0]);
        vi.advanceTimersByTime(12_000);
        block([0]);
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("cuts at the 12 s cap even in unbroken speech", async () => {
        await listen(true);
        block([0.5]);
        vi.advanceTimersByTime(11_999);
        block([0.5]);
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1);
        block([0.5]);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    it("detaches the processor from its callback and the graph when stopped", async () => {
        const { session } = await listen(true);
        const proc = ctx().processor!;
        session.toggleListening();
        await flush();
        expect(proc.onaudioprocess).toBeNull();
        expect(proc.disconnect).toHaveBeenCalledTimes(1);
    });
});

describe("posting an utterance", () => {
    const utter = async (local = true) => {
        const o = await listen(local);
        wavUtterance();
        await flush();
        return o;
    };

    it("posts the clip to the transcribe endpoint with the mime and the auth headers", async () => {
        await utter();
        const [url, init] = fetchMock.mock.calls[0];
        expect(url).toBe("http://srv:1/api/v1/voice/transcribe?mime=audio%2Fwav");
        expect(init.method).toBe("POST");
        expect(init.headers).toEqual({ "Content-Type": "audio/wav", "X-Auth": "key" });
    });

    it("names the webm mime the recorder chose", async () => {
        FakeRecorder.supported = ["audio/ogg;codecs=opus"];
        await listen();
        recorder().emit("x");
        h.rms = 0.5;
        await tick(400);
        h.rms = 0;
        await tick(900);
        const [url, init] = fetchMock.mock.calls[0];
        expect(url).toContain("mime=audio%2Fogg%3Bcodecs%3Dopus");
        expect(init.headers["Content-Type"]).toBe("audio/ogg;codecs=opus");
    });

    // The app ships English only, so the browser says "en" whatever the person speaks: a hint from it made
    // Whisper write other languages as English. With none, Whisper finds the language itself.
    it("sends no language, whatever the browser says", async () => {
        for (const language of ["en-US", "de-DE", ""]) {
            setLanguage(language);
            fetchMock.mockClear();
            await utter();
            expect(fetchMock.mock.calls[0][0], language).not.toContain("lang=");
        }
    });

    it("keeps posting later utterances after a pane's handle throws while one is being reported", async () => {
        const { handle } = await listen(true);
        fetchMock.mockImplementationOnce(async () => {
            throw new Error("offline");
        });
        handle.setInterim
            .mockImplementationOnce(() => {})
            .mockImplementationOnce(() => {
                throw new Error("pane gone");
            });
        wavUtterance();
        await flush();
        wavUtterance();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(2);
        expect(handle.appendFinal).toHaveBeenCalledWith("hello");
    });

    it("shows a placeholder while it waits, then clears it", async () => {
        const { handle } = await utter();
        expect(handle.setInterim.mock.calls.map((c) => c[0])).toEqual(["…", ""]);
    });

    // A mark written into the message box was sent with the message, or became part of what was typed.
    it("says it waits beside the text where the pane can, and writes no mark into it", async () => {
        const { session, handle } = open(true);
        const setWaiting = vi.fn();
        session.registerPane("blk", { ...handle, setWaiting });
        session.toggleListening();
        await flush();
        wavUtterance();
        await flush();
        expect(setWaiting.mock.calls.map((c) => c[0])).toEqual([true, false]);
        expect(handle.setInterim).not.toHaveBeenCalledWith("…");
        expect(handle.appendFinal).toHaveBeenCalledWith("hello");
    });

    it("adds the transcript, trimmed, and clears the last error detail", async () => {
        const { session, handle } = await listen(true);
        fetchMock.mockImplementationOnce(async () => failJson(500, { error: "first" }));
        wavUtterance();
        await flush();
        expect(session.lastErrorDetail()).toBe("first");
        fetchMock.mockImplementationOnce(async () => okJson({ text: "  spoken words \n" }));
        wavUtterance();
        await flush();
        expect(handle.appendFinal).toHaveBeenCalledWith("spoken words");
        expect(session.lastErrorDetail()).toBeNull();
    });

    it.each([[{ text: "   " }], [{ text: "" }], [{}]])("adds nothing for the answer %j", async (body) => {
        fetchMock.mockImplementation(async () => okJson(body));
        const { handle } = await utter();
        expect(handle.appendFinal).not.toHaveBeenCalled();
    });

    it("sends nothing when no pane is targeted", async () => {
        await listen(true, false);
        wavUtterance();
        await flush();
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("reports a server error with its message, keeps listening, and carries on", async () => {
        fetchMock.mockImplementationOnce(async () => failJson(500, { error: "model missing" }));
        const { session, handle } = await utter();
        expect(session.lastErrorDetail()).toBe("model missing");
        expect(session.lastError()).toBe("service-not-allowed");
        expect(errors).toHaveBeenCalledWith("service-not-allowed");
        expect(session.isListening()).toBe(true);
        expect(handle.setInterim.mock.calls.map((c) => c[0])).toEqual(["…", ""]);
        expect(handle.appendFinal).not.toHaveBeenCalled();
    });

    it("says a refused key in the pane, stops the mic and does not leave an empty ellipsis (#49549)", async () => {
        const said = "Voice input: Groq refused the key. Choose a valid key in Settings > Recording";
        fetchMock.mockImplementationOnce(async () => failJson(502, { error: said, code: "key-refused" }));
        const { session, handle } = await utter();
        expect(session.notSetUp!()).toEqual({ blockId: "blk", missing: "groq-key-refused", detail: said });
        expect(session.lastErrorDetail()).toBe(said);
        expect(session.isListening()).toBe(false);
        expect(tracks.every((t) => t.stop.mock.calls.length === 1)).toBe(true);
        // The placeholder is cleared once, when the last chunk in flight is settled, never left behind.
        expect(handle.setInterim.mock.calls.map((c) => c[0])).toEqual(["…", ""]);
        expect(handle.appendFinal).not.toHaveBeenCalled();
        // A pane with no notice of its own gets the toast, once.
        expect(errors).toHaveBeenCalledTimes(1);
        expect(errors).toHaveBeenCalledWith("not-configured");
    });

    it("gives each other Groq failure its own gap: busy, not answering, not reachable", async () => {
        for (const [code, missing] of [["rate-limited", "groq-rate-limited"], ["unavailable", "groq-unavailable"], ["network", "groq-network"]]) {
            errors.mockReset();
            fetchMock.mockImplementationOnce(async () => failJson(502, { error: `Voice input: ${code}`, code }));
            const { session } = await utter();
            expect(session.notSetUp!()?.missing).toBe(missing);
            expect(session.isListening()).toBe(false);
        }
    });

    it("has no detail when the error body isn't readable or has no message", async () => {
        const { session } = await listen(true);
        fetchMock.mockImplementationOnce(async () => ({
            ok: false,
            status: 500,
            json: async () => {
                throw new Error("not json");
            },
        }));
        wavUtterance();
        await flush();
        expect(session.lastErrorDetail()).toBeNull();
        fetchMock.mockImplementationOnce(async () => failJson(502, {}));
        wavUtterance();
        await flush();
        expect(session.lastErrorDetail()).toBeNull();
    });

    it("stops listening when the service says it isn't configured (501)", async () => {
        fetchMock.mockImplementationOnce(async () => failJson(501, { error: "no backend" }));
        const { session } = await utter();
        expect(session.lastError()).toBe("service-not-allowed");
        expect(session.lastErrorDetail()).toBe("no backend");
        expect(errors).toHaveBeenCalledTimes(1);
        expect(session.isListening()).toBe(false);
        expect(tracks.every((t) => t.stop.mock.calls.length === 1)).toBe(true);
    });

    it("reports a failed request with its message, keeps listening, and clears the placeholder", async () => {
        fetchMock.mockImplementationOnce(async () => {
            throw new Error("offline");
        });
        const { session, handle } = await utter();
        expect(session.lastError()).toBe("service-not-allowed");
        expect(session.lastErrorDetail()).toBe("offline");
        expect(errors).toHaveBeenCalledWith("service-not-allowed");
        expect(session.isListening()).toBe(true);
        expect(handle.setInterim.mock.calls.map((c) => c[0])).toEqual(["…", ""]);
    });

    it("has no detail for a failure that isn't an Error", async () => {
        const { session } = await listen(true);
        fetchMock.mockImplementationOnce(async () => failJson(500, { error: "old" }));
        wavUtterance();
        await flush();
        fetchMock.mockImplementationOnce(async () => {
            throw "plain";
        });
        wavUtterance();
        await flush();
        expect(session.lastErrorDetail()).toBeNull();
    });

    it("sends each utterance at once and applies the text in the order they were spoken, whichever answer comes first", async () => {
        const gates: ((v: unknown) => void)[] = [];
        const words = ["first", "second"];
        fetchMock.mockImplementation(
            () =>
                new Promise((resolve) => {
                    const word = words[gates.length];
                    gates.push(() => resolve(okJson({ text: word })));
                })
        );
        const { handle } = await listen(true);
        wavUtterance();
        wavUtterance();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(2);
        gates[1](null);
        await flush();
        expect(handle.appendFinal).not.toHaveBeenCalled();
        gates[0](null);
        await flush();
        expect(handle.appendFinal.mock.calls.map((c) => c[0])).toEqual(["first", "second"]);
    });
});

describe("stopping", () => {
    const speak = async (ms: number, rms = 0.5) => {
        h.rms = rms;
        await tick(ms);
    };

    it("sends the chunk a stop click cuts, and a stop a failure caused does not send the open one (the backend just refused it)", async () => {
        // The first chunk is refused (501): the capture stops, and the speech still open in the next chunk is not sent.
        fetchMock.mockImplementation(async () => failJson(501, { error: "no backend" }));
        await listen(true);
        wavUtterance();
        block([0.5]);
        vi.advanceTimersByTime(400);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(errors).toHaveBeenCalledTimes(1);
    });

    it("webm: a stop a failure caused does not send the open chunk either", async () => {
        fetchMock.mockImplementation(async () => failJson(501, { error: "no backend" }));
        await listen();
        recorder().emit("first");
        await speak(400);
        await speak(0, 0);
        await speak(700, 0); // the first chunk is cut and sent, and refused
        const next = recorder();
        next.emit("second");
        await speak(400);
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(errors).toHaveBeenCalledTimes(1);
    });

    it("times the wait from the stop click to the chunk that click sent, even when the recorder hands it over a moment later", async () => {
        FakeRecorder.asyncStop = true;
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        const { session } = await listen();
        recorder().emit("voice");
        await speak(400);
        session.toggleListening();
        await tick(50);
        const lines = info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] voice"));
        expect(lines).toHaveLength(1);
        expect(lines[0]).toContain("chunks=1");
        info.mockRestore();
    });

    it("names the pane in a refusal of the chunk a stop click sent, though the click cleared the target", async () => {
        fetchMock.mockImplementation(async () => failJson(502, { error: "Voice input: the key was refused", code: "key-refused" }));
        const { session } = await listen();
        recorder().emit("voice");
        await speak(400);
        session.toggleListening();
        await flush();
        expect(session.notSetUp!()).toEqual({ blockId: "blk", missing: "groq-key-refused", detail: "Voice input: the key was refused" });
    });

    it("keeps the chunks of one dictation from clearing the placeholder of the next", async () => {
        const gates: ((v: unknown) => void)[] = [];
        fetchMock.mockImplementation(() => new Promise((resolve) => gates.push(() => resolve(okJson({ text: "late" })))));
        const { session, handle } = await listen(true);
        wavUtterance();
        session.toggleListening();
        await flush();
        session.toggleListening();
        await flush();
        wavUtterance();
        await flush();
        const cleared = handle.setInterim.mock.calls.length;
        gates[0](null); // the first dictation's chunk is answered while the second one's is still out
        await flush();
        expect(handle.setInterim.mock.calls.slice(cleared).map((c) => c[0])).not.toContain("");
        gates[1](null);
        await flush();
        expect(handle.setInterim).toHaveBeenLastCalledWith("");
    });

    it("releases everything: the level timer, the recorder, the graph and the microphone", async () => {
        const { session, handle } = await listen();
        const rec = recorder();
        const audio = ctx();
        h.rms = 0.5;
        session.toggleListening();
        await flush();
        expect(session.isListening()).toBe(false);
        expect(session.currentTargetId()).toBeNull();
        expect(rec.state).toBe("inactive");
        expect(audio.close).toHaveBeenCalledTimes(1);
        expect(tracks.map((t) => t.stop.mock.calls.length)).toEqual([1, 1]);
        expect(handle.setInterim).toHaveBeenLastCalledWith("");
        await tick(5_000);
        expect(FakeRecorder.instances.length).toBe(1);
    });

    it("clears the level timer", async () => {
        const { session } = await listen();
        expect(vi.getTimerCount()).toBe(1);
        session.toggleListening();
        await flush();
        expect(vi.getTimerCount()).toBe(0);
    });

    it("releases the microphone, the graph and the processor once however many errors stop it", async () => {
        fetchMock.mockImplementation(async () => failJson(501, { error: "no backend" }));
        await listen(true);
        const audio = ctx();
        const proc = audio.processor!;
        wavUtterance();
        wavUtterance();
        await flush();
        await flush();
        expect(fetchMock).toHaveBeenCalledTimes(2);
        expect(errors).toHaveBeenCalledTimes(2);
        expect(audio.close).toHaveBeenCalledTimes(1);
        expect(proc.disconnect).toHaveBeenCalledTimes(1);
        expect(tracks.map((t) => t.stop.mock.calls.length)).toEqual([1, 1]);
    });

    it("clears the target so the pane's mic button goes idle", async () => {
        const { session } = await listen();
        expect(session.currentTargetId()).toBe("blk");
        session.toggleListening();
        await flush();
        expect(session.currentTargetId()).toBeNull();
    });

    it("still releases the microphone when the recorder, the processor or the context fail to stop", async () => {
        const { session } = await listen();
        FakeRecorder.stopThrows = true;
        FakeAudioContext.failClose = true;
        session.toggleListening();
        await flush();
        expect(tracks.every((t) => t.stop.mock.calls.length === 1)).toBe(true);
        const local = await listen(true);
        ctx().processor!.disconnect.mockImplementation(() => {
            throw new Error("disconnect failed");
        });
        local.session.toggleListening();
        await flush();
        expect(tracks.every((t) => t.stop.mock.calls.length === 1)).toBe(true);
        expect(local.session.isListening()).toBe(false);
    });

    it("leaves a recorder that is already inactive alone", async () => {
        const { session } = await listen();
        const stop = vi.spyOn(recorder(), "stop");
        recorder().state = "inactive";
        session.toggleListening();
        await flush();
        expect(stop).not.toHaveBeenCalled();
    });

    it("can be stopped without a targeted pane", async () => {
        const { session } = await listen(false, false);
        session.toggleListening();
        await flush();
        expect(session.isListening()).toBe(false);
    });
});

describe("a start asks srv whether the engine is set up", () => {
    const notSetUp = (missing = "groq-key", error: string | null = "Groq backend not configured") =>
        statusMock.mockImplementation(async () => okJson({ engine: "groq", ready: false, missing, error }));

    it("asks with the window's credentials before it touches the microphone", async () => {
        await listen();
        expect(statusMock).toHaveBeenCalledTimes(1);
        const [url, init] = statusMock.mock.calls[0];
        expect(url).toBe("http://srv:1/api/v1/voice/status");
        expect(init.headers).toEqual({ "X-Auth": "key" });
        expect(getUserMedia).toHaveBeenCalledTimes(1);
    });

    it("records nothing when the engine is not set up, and says which pane asked and what is missing", async () => {
        notSetUp();
        const { session } = await listen();
        expect(getUserMedia).not.toHaveBeenCalled();
        expect(session.isListening()).toBe(false);
        expect(session.lastError()).toBe("not-configured");
        expect(session.lastErrorDetail()).toBe("Groq backend not configured");
        expect(session.notSetUp!()).toEqual({ blockId: "blk", missing: "groq-key", detail: "Groq backend not configured" });
        // No pane's mic is the live one.
        expect(session.currentTargetId()).toBeNull();
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("leaves the telling to a pane that shows it, and toasts for one that does not", async () => {
        notSetUp();
        await listen();
        expect(errors).toHaveBeenCalledTimes(1);
        expect(errors).toHaveBeenCalledWith("not-configured");

        errors.mockReset();
        const session = createWhisperVoiceSession();
        session.registerPane("agent", { ...makeHandle(), showsSetupNotice: true });
        session.toggleListening();
        await flush();
        expect(session.notSetUp!()?.blockId).toBe("agent");
        expect(errors).not.toHaveBeenCalled();
    });

    it("names a gap srv did not name, and passes on a missing sentence as none", async () => {
        statusMock.mockImplementation(async () => okJson({ ready: false }));
        const { session } = await listen();
        expect(session.notSetUp!()).toEqual({ blockId: "blk", missing: "engine", detail: null });
        expect(session.lastErrorDetail()).toBeNull();
    });

    it("records as before when srv gives no answer: a refusal, a failed request, an answer with no verdict", async () => {
        const answers = [
            async () => failJson(404, {}),
            async () => {
                throw new Error("offline");
            },
            async () => okJson({}),
        ];
        for (const answer of answers) {
            getUserMedia.mockClear();
            statusMock.mockImplementation(answer);
            const { session } = await listen();
            expect(getUserMedia).toHaveBeenCalledTimes(1);
            expect(session.isListening()).toBe(true);
            expect(session.notSetUp!()).toBeNull();
            session.toggleListening();
            await flush();
        }
    });

    it("takes the line down when a later start records", async () => {
        notSetUp();
        const { session } = await listen();
        expect(session.notSetUp!()).not.toBeNull();
        statusMock.mockImplementation(async () => okJson({ ready: true }));
        session.registerPane("blk", makeHandle());
        session.toggleListening();
        await flush();
        expect(session.isListening()).toBe(true);
        expect(session.notSetUp!()).toBeNull();
        expect(session.lastError()).toBeNull();
    });

    it("starts once for two clicks while the question is out, and can start again after", async () => {
        let answer: (value: unknown) => void = () => {};
        statusMock.mockImplementation(() => new Promise((resolve) => (answer = resolve)));
        const { session } = open();
        session.toggleListening();
        session.toggleListening();
        expect(statusMock).toHaveBeenCalledTimes(1);
        answer(okJson({ ready: true }));
        await flush();
        expect(getUserMedia).toHaveBeenCalledTimes(1);
        expect(session.isListening()).toBe(true);
        session.toggleListening();
        await flush();
        session.toggleListening();
        await flush();
        expect(statusMock).toHaveBeenCalledTimes(2);
    });
});

describe("the level the mic button shows", () => {
    it("follows what the microphone hears in webm mode, and is zero once stopped", async () => {
        const { session } = await listen();
        expect(session.level!()).toBe(0);
        h.rms = 0.156;
        await tick(100);
        expect(session.level!()).toBe(1);
        h.rms = 0.001;
        await tick(100);
        expect(session.level!()).toBe(0);
        h.rms = 0.05;
        await tick(100);
        expect(session.level!()).toBeGreaterThan(0.4);
        session.toggleListening();
        await flush();
        expect(session.level!()).toBe(0);
    });

    it("follows each block of samples in WAV mode", async () => {
        const { session } = await listen(true);
        block([0.5, 0.5]);
        expect(session.level!()).toBe(1);
        block([0, 0]);
        expect(session.level!()).toBe(0);
    });
});

describe("saying send it", () => {
    /** A pane that can send, as the composer can. */
    const sendable = (session: ReturnType<typeof open>["session"]) => {
        const submit = vi.fn();
        const handle = { ...makeHandle(), submit };
        session.registerPane("blk", handle);
        return { handle, submit };
    };
    const say = async (text: string) => {
        fetchMock.mockImplementationOnce(async () => okJson({ text }));
        wavUtterance();
        await flush();
    };

    it("adds the words before it, then sends", async () => {
        const { session } = open(true);
        const { handle, submit } = sendable(session);
        session.toggleListening();
        await flush();
        await say("Fix the login bug. Send it.");
        expect(handle.appendFinal).toHaveBeenCalledWith("Fix the login bug.");
        expect(submit).toHaveBeenCalledTimes(1);
        expect(handle.appendFinal.mock.invocationCallOrder[0]).toBeLessThan(submit.mock.invocationCallOrder[0]);
    });

    it("sends what an earlier chunk said when the last one is only send it, without sending the placeholder", async () => {
        const { session } = open(true);
        const { handle, submit } = sendable(session);
        session.toggleListening();
        await flush();
        await say("Fix the login bug.");
        expect(submit).not.toHaveBeenCalled();
        await say("Send it.");
        expect(handle.appendFinal).toHaveBeenCalledTimes(1);
        expect(submit).toHaveBeenCalledTimes(1);
        // The "…" the chunk showed is taken out of the box before it is sent.
        const cleared = handle.setInterim.mock.calls.map((c, i) => (c[0] === "" ? handle.setInterim.mock.invocationCallOrder[i] : -1));
        const shown = handle.setInterim.mock.calls.map((c, i) => (c[0] === "…" ? handle.setInterim.mock.invocationCallOrder[i] : -1));
        const placeholderAt = Math.max(...shown);
        expect(cleared.some((order) => order > placeholderAt && order < submit.mock.invocationCallOrder[0])).toBe(true);
    });

    it("keeps the words in a pane that cannot send, such as a terminal", async () => {
        const { handle } = await listen(true);
        await say("Fix the login bug. Send it.");
        expect(handle.appendFinal).toHaveBeenCalledWith("Fix the login bug. Send it.");
    });

    it("does not send for send it in the middle of a sentence", async () => {
        const { session } = open(true);
        const { handle, submit } = sendable(session);
        session.toggleListening();
        await flush();
        await say("Tell it to send it");
        expect(handle.appendFinal).toHaveBeenCalledWith("Tell it to send it");
        expect(submit).not.toHaveBeenCalled();
    });

    it("sends on the phrase the person chose, and not on the old one", async () => {
        h.settings["voice:sendPhrase"] = "over and out";
        const { session } = open(true);
        const { handle, submit } = sendable(session);
        session.toggleListening();
        await flush();
        await say("Fix it. Send it.");
        expect(handle.appendFinal).toHaveBeenLastCalledWith("Fix it. Send it.");
        expect(submit).not.toHaveBeenCalled();
        await say("Fix it. Over and out.");
        expect(handle.appendFinal).toHaveBeenLastCalledWith("Fix it.");
        expect(submit).toHaveBeenCalledTimes(1);
    });

    it("keeps the words and sends nothing when the setting is off", async () => {
        h.settings["voice:sendEnabled"] = false;
        const { session } = open(true);
        const { handle, submit } = sendable(session);
        session.toggleListening();
        await flush();
        await say("Fix it. Send it.");
        expect(handle.appendFinal).toHaveBeenCalledWith("Fix it. Send it.");
        expect(submit).not.toHaveBeenCalled();
    });

    it("uses the default phrase when the setting is blank", async () => {
        h.settings["voice:sendPhrase"] = "   ";
        const { session } = open(true);
        const { submit } = sendable(session);
        session.toggleListening();
        await flush();
        await say("Send it.");
        expect(submit).toHaveBeenCalledTimes(1);
    });

    it("still adds the text when the pane's send throws", async () => {
        const { session } = open(true);
        const { handle, submit } = sendable(session);
        submit.mockImplementation(() => {
            throw new Error("closed");
        });
        session.toggleListening();
        await flush();
        await say("Fix it. Send it.");
        expect(handle.appendFinal).toHaveBeenCalledWith("Fix it.");
        expect(handle.setInterim).toHaveBeenLastCalledWith("");
    });
});
