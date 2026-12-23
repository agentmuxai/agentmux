// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whisper capture-and-send voice engine.
 *
 * The Web Speech API can't transcribe in CEF (closed-source Google service,
 * Chrome-build-bound), so this engine captures mic audio, cuts it into
 * silence-bounded utterances (a small Web-Audio VAD), and POSTs each clip to
 * `agentmux-srv` (`/api/v1/voice/transcribe`), which calls Whisper and returns
 * text. The API key / model path stays server-side.
 *
 * Two capture modes, chosen by the `voice:engine` setting so each backend gets
 * audio it can decode without a server-side decoder:
 *   - **groq** (default): MediaRecorder → webm/opus (Groq decodes server-side).
 *   - **whisper-local**: Web-Audio PCM → 16 kHz mono WAV (whisper.cpp's
 *     `whisper-cli` reads WAV natively; no ffmpeg needed).
 *
 * Implements the same `VoiceSession` shape as the Web Speech engine so
 * `getVoiceSession()` swaps engines with the rest of the per-pane plumbing
 * (MicButton, red indicator, "Speak to <agent>" ghost text) unchanged.
 *
 * Before it records, a start asks srv whether the engine has what it needs (`/api/v1/voice/status`). With
 * no key or no local whisper the mic used to turn red and stay silent: the refusal came only after the
 * person had spoken, and only as a toast. Now nothing is recorded and the pane says what is missing
 * (`notSetUp`, VoiceSetupNotice.tsx).
 *
 * Spec: docs/specs/SPEC_VOICE_STT_ENGINE_2026_06_20.md · tracking #1591.
 */

import { createSignalAtom, type SignalAtom } from "@/util/util";
import { authHeaders } from "@/app/store/auth-headers";
import { getWebServerEndpoint } from "@/util/endpoints";
import { getSettingsKeyAtom } from "@/app/store/global";
import { computeRms, micLevelOf } from "./audioLevel";
import type { PaneVoiceHandle, VoiceSession, VoiceSetupGap } from "./useVoiceInput";
import { DEFAULT_SEND_PHRASE, createDictationClock, createOrdered, newVad, resetVad, splitSendIt, vadStep, worthSending, type DictationClock } from "./voiceSegmenter";

// Where the audio is cut, and the voice gate, are in voiceSegmenter.ts. LEVEL_POLL_MS samples the analyser in webm
// mode — a periodic read is inherent to Web-Audio level metering, not a hack.
const LEVEL_POLL_MS = 100;
/** Speech bitrate for the compact Opus the webm mode records: a fraction of the browser's default, plenty for words. */
const SPEECH_BITS_PER_SECOND = 24_000;
/** How long a stop click waits for the recorder to hand over its last chunk before it goes on without it. */
const RECORDER_STOP_WAIT_MS = 2_000;
const WAV_SAMPLE_RATE = 16_000; // whisper.cpp requires 16 kHz mono

/** Pick the best MediaRecorder mime the runtime supports (opus preferred). */
export function pickMime(): string {
    const candidates = [
        "audio/webm;codecs=opus",
        "audio/webm",
        "audio/ogg;codecs=opus",
        "audio/mp4",
    ];
    for (const m of candidates) {
        if (typeof MediaRecorder !== "undefined" && MediaRecorder.isTypeSupported(m)) {
            return m;
        }
    }
    return "audio/webm";
}

/** Encode mono Float32 PCM as a 16-bit WAV blob at the given sample rate. */
function encodeWav(samples: Float32Array, sampleRate: number): Blob {
    const buffer = new ArrayBuffer(44 + samples.length * 2);
    const view = new DataView(buffer);
    const writeStr = (off: number, s: string) => {
        for (let i = 0; i < s.length; i++) view.setUint8(off + i, s.charCodeAt(i));
    };
    writeStr(0, "RIFF");
    view.setUint32(4, 36 + samples.length * 2, true);
    writeStr(8, "WAVE");
    writeStr(12, "fmt ");
    view.setUint32(16, 16, true); // PCM fmt chunk size
    view.setUint16(20, 1, true); // PCM
    view.setUint16(22, 1, true); // mono
    view.setUint32(24, sampleRate, true);
    view.setUint32(28, sampleRate * 2, true); // byte rate (mono, 16-bit)
    view.setUint16(32, 2, true); // block align
    view.setUint16(34, 16, true); // bits per sample
    writeStr(36, "data");
    view.setUint32(40, samples.length * 2, true);
    let off = 44;
    for (let i = 0; i < samples.length; i++) {
        const s = Math.max(-1, Math.min(1, samples[i]));
        view.setInt16(off, s < 0 ? s * 0x8000 : s * 0x7fff, true);
        off += 2;
    }
    return new Blob([view], { type: "audio/wav" });
}

/** What one voice session and the functions that serve it share. */
interface WhisperState {
    isListening: SignalAtom<boolean>;
    currentTargetId: SignalAtom<string | null>;
    lastError: SignalAtom<string | null>;
    lastErrorDetail: SignalAtom<string | null>;
    notSetUp: SignalAtom<VoiceSetupGap | null>;
    level: SignalAtom<number>;
    /** A start is asking srv about the engine: a second click does not start another. */
    starting: boolean;
    isLocal: boolean;
    activeHandle: PaneVoiceHandle | null;
    stream: MediaStream | null;
    audioCtx: AudioContext | null;
    mime: string;

    // webm mode
    recorder: MediaRecorder | null;
    analyser: AnalyserNode | null;
    levelTimer: number | null;
    chunks: Blob[];

    // wav mode
    processor: ScriptProcessorNode | null;
    pcm: Float32Array[];

    // shared VAD state (voiceSegmenter.ts `VadState`)
    sawSpeech: boolean;
    voiced: number;
    silenceStart: number;
    segmentStart: number;

    // Chunks are uploaded the moment they are cut, and their text is applied in spoken order whichever answer
    // arrives first: applying answers as they came scrambled the composer (#1623).
    ordered: ReturnType<typeof createOrdered>;
    /** Chunks sent whose text is not in yet: the "…" placeholder shows while there are any. One per dictation, so a
     *  chunk of an earlier dictation that is answered late counts down its own dictation, never the new one. */
    pending: { n: number };
    /** The pane the mic was on when the stop click came: the chunk that click sends is answered after the target is cleared. */
    stoppedTarget: string | null;
    /** The dictation being timed, for its one `[perf] voice` line. */
    clock: DictationClock;
}

/** Sends one chunk now; its text is applied in order, and the dictation's `[perf]` line is logged once the last is in. */
function enqueuePost(s: WhisperState, blob: Blob, audioMs: number) {
    const handle = s.activeHandle;
    if (!handle || blob.size === 0) return;
    const id = s.clock.chunkReady(performance.now(), audioMs, blob.size);
    // Taken when the chunk is cut: by the time it is answered, a stop click has cleared the target.
    const askedFor = s.currentTargetId() ?? s.stoppedTarget;
    const pending = s.pending;
    pending.n++;
    safely(() => showWaiting(handle, true));
    const work = postSegment(s, blob, id, askedFor);
    const clock = s.clock;
    void s.ordered
        .submit(work, (text) => applyText(handle, text))
        .finally(() => {
            clock.chunkApplied(id, performance.now());
            if (--pending.n <= 0) pending.n = 0;
            // The waiting mark is the current dictation's: a late chunk of an earlier one does not clear it.
            if (s.pending.n === 0) safely(() => showWaiting(handle, false));
            logDictation(clock);
        });
}

/** A chunk's words are not in yet (there is no streaming). A terminal has nowhere to say it. */
function showWaiting(handle: PaneVoiceHandle, waiting: boolean) {
    if (handle.setWaiting) handle.setWaiting(waiting);
    else handle.setInterim(waiting ? "…" : "");
}

/** Settings > Recording: saying the phrase sends (on unless switched off), and what the phrase is. */
const sendPhraseOn = () => getSettingsKeyAtom("voice:sendEnabled")() !== false;
const sendPhrase = () => {
    const phrase = getSettingsKeyAtom("voice:sendPhrase")();
    return typeof phrase === "string" && phrase.trim() ? phrase : DEFAULT_SEND_PHRASE;
};

/** Puts a chunk's text in the pane; a chunk that ends in "send it" is then sent, when the pane can send. */
function applyText(handle: PaneVoiceHandle, text: string) {
    const said = handle.submit && sendPhraseOn() ? splitSendIt(text, sendPhrase()) : { text, send: false };
    if (said.text.trim()) handle.appendFinal(said.text);
    // Nothing to add: the "…" this chunk showed must not be sent as if it were words.
    else if (said.send) handle.setInterim("");
    if (said.send) handle.submit?.();
}

/** A pane's handle that throws must not stop the capture or the chunks after it. */
function safely(f: () => void) {
    try {
        f();
    } catch {
        /* ignore */
    }
}

/** The dictation's `[perf] voice` line, once it has stopped and every chunk is in. */
function logDictation(clock: DictationClock) {
    const line = clock.line();
    if (line) console.info(line);
}

function fail(s: WhisperState, code: string) {
    s.lastError._set(code);
    window.dispatchEvent(new CustomEvent("voice-input-error", { detail: code }));
    void stopCapture(s);
}

/** Posts one chunk and answers its text (null: nothing came, the error is reported as before). */
async function postSegment(s: WhisperState, blob: Blob, id: number, askedFor: string | null): Promise<string | null> {
    const handle = s.activeHandle;
    if (!handle) return null;
    try {
        const base = getWebServerEndpoint();
        // No `lang`: the app ships English only, so navigator.language says "en" whatever the person speaks.
        const url = `${base}/api/v1/voice/transcribe?mime=${encodeURIComponent(s.mime)}`;
        const resp = await fetch(url, {
            method: "POST",
            headers: authHeaders({ "Content-Type": s.mime }),
            body: blob,
        });
        if (!resp.ok) {
            s.clock.chunkAnswered(id, performance.now());
            // Thread the server's actual error body through as a detail —
            // additive: existing coarse `lastError` categories used by
            // MicButton.tsx's tooltip stay unchanged, this only adds a
            // detail string for surfaces that want it (the Settings ->
            // Recording test-mic panel).
            const said = await readError(resp);
            s.lastErrorDetail._set(said.error);
            // A refusal srv can name (the key was refused, Groq is busy or unreachable) is said by the pane in its own
            // words, as a notice that stays, and the mic stops: not a silent ellipsis that comes back empty.
            const missing = said.code ? GAP_OF_CODE[said.code] : undefined;
            if (missing) {
                reportGap(s, askedFor, !!handle.showsSetupNotice, { missing, detail: said.error });
                void stopCapture(s);
                return null;
            }
            if (resp.status === 501) {
                fail(s, "service-not-allowed"); // backend not configured
            } else {
                s.lastError._set("service-not-allowed");
                window.dispatchEvent(new CustomEvent("voice-input-error", { detail: "service-not-allowed" }));
            }
            return null;
        }
        s.lastErrorDetail._set(null);
        const data = (await resp.json()) as { text?: string; ms?: { engine?: number } };
        s.clock.chunkAnswered(id, performance.now(), data.ms?.engine);
        return (data.text || "").trim() || null;
    } catch (e) {
        s.clock.chunkAnswered(id, performance.now());
        s.lastError._set("service-not-allowed");
        s.lastErrorDetail._set(e instanceof Error ? e.message : null);
        window.dispatchEvent(new CustomEvent("voice-input-error", { detail: "service-not-allowed" }));
        return null;
    }
}

/** Read `{ "error": "...", "code": "..." }` from a non-OK transcribe response, best-effort. */
async function readError(resp: Response): Promise<{ error: string | null; code: string | null }> {
    try {
        const data = (await resp.json()) as { error?: string; code?: string };
        return { error: data.error ?? null, code: data.code ?? null };
    } catch {
        return { error: null, code: null };
    }
}

/** The gap the pane's notice words for each failure code srv names on a transcription (`voice.rs`). */
const GAP_OF_CODE: Record<string, string> = {
    "key-refused": "groq-key-refused",
    "rate-limited": "groq-rate-limited",
    unavailable: "groq-unavailable",
    network: "groq-network",
};

/** Say a gap where the person is looking: the pane's own notice, or the app's toast for a pane without one. */
function reportGap(s: WhisperState, askedFor: string | null, paneHasNotice: boolean, gap: Pick<VoiceSetupGap, "missing" | "detail">) {
    s.lastError._set("not-configured");
    s.lastErrorDetail._set(gap.detail);
    s.notSetUp._set({ blockId: askedFor, ...gap });
    if (!paneHasNotice) {
        window.dispatchEvent(new CustomEvent("voice-input-error", { detail: "not-configured" }));
    }
}

function resetSegment(s: WhisperState) {
    resetVad(s, Date.now());
}

// ── webm mode (MediaRecorder + AnalyserNode VAD) ─────────────────────────

function startRecorder(s: WhisperState) {
    if (!s.stream) return;
    s.chunks = [];
    resetSegment(s);
    s.recorder = new MediaRecorder(s.stream, { mimeType: s.mime, audioBitsPerSecond: SPEECH_BITS_PER_SECOND });
    s.recorder.ondataavailable = (e) => {
        if (e.data && e.data.size > 0) s.chunks.push(e.data);
    };
    s.recorder.onstop = () => {
        const now = Date.now();
        const blob = new Blob(s.chunks, { type: s.mime });
        s.chunks = [];
        if (worthSending(s, now)) enqueuePost(s, blob, now - s.segmentStart);
        // Still listening: the next chunk starts. A stop click is not listening any more, and its last chunk was sent just above.
        if (s.isListening()) startRecorder(s);
    };
    s.recorder.start();
}

function pollLevel(s: WhisperState) {
    if (!s.analyser) return;
    const rms = computeRms(s.analyser);
    s.level._set(micLevelOf(rms));
    if (vadStep(s, rms, Date.now())) {
        if (s.recorder && s.recorder.state !== "inactive") s.recorder.stop();
    }
}

// ── wav mode (ScriptProcessor PCM @ 16 kHz) ──────────────────────────────

function cutWavSegment(s: WhisperState) {
    const now = Date.now();
    const dur = now - s.segmentStart;
    const total = s.pcm.reduce((n, c) => n + c.length, 0);
    const merged = new Float32Array(total);
    let off = 0;
    for (const c of s.pcm) {
        merged.set(c, off);
        off += c.length;
    }
    s.pcm = [];
    if (merged.length > 0 && worthSending(s, now)) {
        enqueuePost(s, encodeWav(merged, WAV_SAMPLE_RATE), dur);
    }
    resetSegment(s);
}

function onAudioProcess(s: WhisperState, e: AudioProcessingEvent) {
    const input = e.inputBuffer.getChannelData(0);
    // Copy (the buffer is reused by the engine).
    s.pcm.push(new Float32Array(input));
    let sum = 0;
    for (let i = 0; i < input.length; i++) sum += input[i] * input[i];
    const rms = Math.sqrt(sum / input.length);
    s.level._set(micLevelOf(rms));
    if (vadStep(s, rms, Date.now())) cutWavSegment(s);
    // Leave outputBuffer silent (don't write it) → no mic echo to speakers.
}

// ── lifecycle ────────────────────────────────────────────────────────────

/**
 * Stops listening. A stop click (`flush`) sends what was said since the last cut and waits for it to be cut before the wait is
 * timed; a stop a failure caused discards it, so a backend that just refused the audio is not sent more.
 */
async function stopCapture(s: WhisperState, flush = false) {
    const stoppedAt = performance.now();
    s.stoppedTarget = s.currentTargetId();
    s.isListening._set(false);
    s.currentTargetId._set(null);
    s.level._set(0);
    if (s.levelTimer != null) {
        clearInterval(s.levelTimer);
        s.levelTimer = null;
    }
    // What was said since the last cut is sent, not dropped: the person who clicks stop right after speaking
    // gets those words. (`onstop` sends the chunk and does not restart, as the mic is no longer listening.)
    const rec = s.recorder;
    s.recorder = null;
    if (rec && rec.state !== "inactive") {
        let cut: Promise<void> = Promise.resolve();
        try {
            if (flush) {
                // The recorder's last chunk is cut asynchronously: it is registered with the clock before the wait is timed.
                const sent = new Promise<void>((resolve) => {
                    const send = rec.onstop;
                    rec.onstop = (e: Event) => {
                        try {
                            send?.call(rec, e);
                        } finally {
                            resolve();
                        }
                    };
                });
                let timer: ReturnType<typeof setTimeout> | undefined;
                const gaveUp = new Promise<void>((resolve) => (timer = setTimeout(resolve, RECORDER_STOP_WAIT_MS)));
                cut = Promise.race([sent, gaveUp]).finally(() => clearTimeout(timer));
            } else {
                rec.onstop = null as any; // a failure stops the capture: the open chunk is not sent
            }
            rec.stop();
        } catch {
            cut = Promise.resolve();
        }
        await cut;
    }
    if (s.processor) {
        try {
            s.processor.onaudioprocess = null as any;
            s.processor.disconnect();
            if (flush && s.sawSpeech) cutWavSegment(s);
        } catch {
            /* ignore */
        }
        s.processor = null;
    }
    s.analyser = null;
    // Taken before anything is awaited: chunks are answered at the same time now, and two failures that stop the capture
    // together must close the audio context and the microphone once.
    const audioCtx = s.audioCtx;
    s.audioCtx = null;
    if (audioCtx) {
        try { await audioCtx.close(); } catch { /* ignore */ }
    }
    const stream = s.stream;
    s.stream = null;
    stream?.getTracks().forEach((t) => t.stop());
    // Nothing left to wait for: the waiting mark goes. Chunks still on their way clear it when the last is in.
    if (s.pending.n === 0) safely(() => s.activeHandle && showWaiting(s.activeHandle, false));
    // The wait is timed from the click; with nothing left to wait for, the line is logged now.
    s.clock.stopped(stoppedAt);
    logDictation(s.clock);
}

async function startCapture(s: WhisperState) {
    try {
        // voice:inputDeviceId (Settings -> Recording device picker):
        // absent/"default" keeps the original unconstrained behavior.
        const deviceId = getSettingsKeyAtom("voice:inputDeviceId")();
        // The browser's own echo cancellation, noise suppression and gain control are asked for by name, not left to the
        // runtime's default: they are what keeps a television in the room below the voice gate (voiceSegmenter.ts).
        const audioConstraint: MediaTrackConstraints = {
            echoCancellation: true,
            noiseSuppression: true,
            autoGainControl: true,
            ...(deviceId && deviceId !== "default" ? { deviceId: { exact: deviceId } } : {}),
        };
        s.stream = await navigator.mediaDevices.getUserMedia({ audio: audioConstraint });
    } catch (e: any) {
        const name = e?.name || "";
        if (name === "NotAllowedError" || name === "SecurityError") fail(s, "not-allowed");
        else if (name === "NotFoundError" || name === "OverconstrainedError") fail(s, "audio-capture");
        else fail(s, "service-not-allowed");
        return;
    }
    s.lastError._set(null);
    s.notSetUp._set(null);
    s.clock = createDictationClock();
    s.ordered = createOrdered();
    s.pending = { n: 0 };
    s.stoppedTarget = null;
    s.isListening._set(true);

    // Building the audio graph can throw — e.g. a runtime that rejects the
    // forced 16 kHz AudioContext rate. Catch it so the mic stream is closed
    // and isListening doesn't get stuck true (fail → stopCapture).
    try {
        if (s.isLocal) {
            s.mime = "audio/wav";
            // Force 16 kHz so captured PCM is whisper-ready (no resampling).
            s.audioCtx = new AudioContext({ sampleRate: WAV_SAMPLE_RATE });
            const src = s.audioCtx.createMediaStreamSource(s.stream);
            s.processor = s.audioCtx.createScriptProcessor(4096, 1, 1);
            s.processor.onaudioprocess = (e) => onAudioProcess(s, e);
            src.connect(s.processor);
            s.processor.connect(s.audioCtx.destination); // required for onaudioprocess to fire
            s.pcm = [];
            resetSegment(s);
        } else {
            s.mime = pickMime();
            s.audioCtx = new AudioContext();
            const src = s.audioCtx.createMediaStreamSource(s.stream);
            s.analyser = s.audioCtx.createAnalyser();
            s.analyser.fftSize = 2048;
            src.connect(s.analyser);
            startRecorder(s);
            s.levelTimer = window.setInterval(() => pollLevel(s), LEVEL_POLL_MS);
        }
    } catch {
        fail(s, "service-not-allowed");
    }
}

/**
 * What srv says the chosen engine still needs, or null: it is ready, or the question got no answer (an
 * older srv, a failed request). With no answer the capture goes ahead, and a refusal is reported as it
 * was before, after the first utterance.
 */
async function readSetupGap(): Promise<Pick<VoiceSetupGap, "missing" | "detail"> | null> {
    try {
        const resp = await fetch(`${getWebServerEndpoint()}/api/v1/voice/status`, { headers: authHeaders() });
        if (!resp.ok) return null;
        const data = (await resp.json()) as { ready?: boolean; missing?: string | null; error?: string | null };
        if (data.ready !== false) return null;
        return { missing: data.missing ?? "engine", detail: data.error ?? null };
    } catch {
        return null;
    }
}

async function start(s: WhisperState) {
    const askedFor = s.currentTargetId();
    const gap = await readSetupGap();
    if (!gap) return startCapture(s);
    // Nothing is recorded. The pane that was asked says what is missing; one that cannot gets the toast.
    reportGap(s, askedFor, !!s.activeHandle?.showsSetupNotice, gap);
    s.currentTargetId._set(null);
}

function toggleListening(s: WhisperState) {
    if (s.isListening()) {
        void stopCapture(s, true);
        return;
    }
    if (s.starting) return;
    s.starting = true;
    void start(s).finally(() => (s.starting = false));
}

export function createWhisperVoiceSession(): VoiceSession {
    const isListening = createSignalAtom(false);
    const currentTargetId = createSignalAtom<string | null>(null);
    const lastError = createSignalAtom<string | null>(null);
    const lastErrorDetail = createSignalAtom<string | null>(null);
    const notSetUp = createSignalAtom<VoiceSetupGap | null>(null);
    const level = createSignalAtom(0);

    // Capture mode is fixed for the session: whisper-local → WAV, else webm.
    const isLocal = getSettingsKeyAtom("voice:engine")() === "whisper-local";

    // Both modes need getUserMedia + AudioContext; the webm (groq) path also
    // needs MediaRecorder. Gate on exactly what the chosen mode uses so a
    // runtime missing a primitive degrades gracefully instead of throwing.
    const available =
        typeof navigator !== "undefined" &&
        !!navigator.mediaDevices?.getUserMedia &&
        typeof AudioContext !== "undefined" &&
        (isLocal || typeof MediaRecorder !== "undefined");

    if (!available) {
        return {
            isListening,
            currentTargetId,
            lastError,
            lastErrorDetail,
            isAvailable: () => false,
            toggleListening: () => {},
            registerPane: () => {},
        };
    }

    const s: WhisperState = {
        isListening,
        currentTargetId,
        lastError,
        lastErrorDetail,
        notSetUp,
        level,
        starting: false,
        isLocal,
        activeHandle: null,
        stream: null,
        audioCtx: null,
        mime: "audio/webm",
        recorder: null,
        analyser: null,
        levelTimer: null,
        chunks: [],
        processor: null,
        pcm: [],
        ...newVad(0),
        ordered: createOrdered(),
        pending: { n: 0 },
        stoppedTarget: null,
        clock: createDictationClock(),
    };

    return {
        isListening,
        currentTargetId,
        lastError,
        lastErrorDetail,
        notSetUp,
        level,
        isAvailable: () => true,
        toggleListening: () => toggleListening(s),
        registerPane: (blockId, handle) => {
            s.activeHandle = handle;
            currentTargetId._set(blockId);
        },
    };
}
