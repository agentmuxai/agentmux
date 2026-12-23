// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createRoot, untrack } from "solid-js";
import { createSignalAtom, type SignalAtom } from "@/util/util";
import { getSettingsKeyAtom } from "@/app/store/global";
import { getMuxObjectAtom, makeORef } from "@/app/store/mos";
import { createWhisperVoiceSession } from "./whisperVoiceEngine";

export interface PaneVoiceHandle {
    appendFinal: (text: string) => void;
    setInterim: (text: string) => void;
    /** Sends what is in the pane (the composer's Send). A pane that has it lets the person end a dictation with
     *  "send it"; a pane without it (a terminal) keeps those words as text. */
    submit?: () => void;
    /** The pane says itself, where the person is looking, that voice input is not set up
     *  (`VoiceSession.notSetUp`). A pane without it gets the app's toast. */
    showsSetupNotice?: boolean;
}

/** What the transcription engine still needs before the mic can be used, as srv says it. */
export interface VoiceSetupGap {
    /** The pane whose mic was asked for. */
    blockId: string | null;
    /** `groq-key`, `whisper-cli` or `whisper-model`; `off` when voice input is switched off; `groq-key-refused` once
     *  Groq has refused the key; `groq-rate-limited`, `groq-unavailable` or `groq-network` for a transcription that failed. */
    missing: string;
    /** srv's own sentence for it. */
    detail: string | null;
}

export interface VoiceSession {
    isListening: SignalAtom<boolean>;
    /** blockId of the pane currently receiving voice output (null when no
     *  pane is targeted). Each pane's mic button reads this to determine
     *  whether *it* owns the active session — multi-pane safe. */
    currentTargetId: SignalAtom<string | null>;
    /** Last fatal recognition error code (e.g. "not-allowed",
     *  "audio-capture", "service-not-allowed"), or null when none / cleared.
     *  Mic buttons read this to render a "blocked" affordance; cleared when a
     *  session starts successfully. */
    lastError: SignalAtom<string | null>;
    /** Optional detail string accompanying `lastError` — e.g. the server's
     *  actual error body ("whisper-cli not found at ...") for
     *  `service-not-allowed`, rather than just the coarse category. Additive:
     *  existing consumers (MicButton.tsx's tooltip) only read `lastError` and
     *  are unaffected; the Settings -> Recording "test your microphone" flow
     *  reads this to show the specific failure. Not implemented by every
     *  engine (optional) — the Web Speech engine has no server round-trip to
     *  report a detail for. */
    lastErrorDetail?: SignalAtom<string | null>;
    /** Set when a start was refused because the engine is not set up, with `lastError`
     *  "not-configured": nothing was recorded. Cleared by the next start that records, and by the pane
     *  when the person dismisses its line. Only the Whisper engine asks srv, so only it sets one. */
    notSetUp?: SignalAtom<VoiceSetupGap | null>;
    /** How loud the microphone is now, 0 to 1 (`micLevelOf`), while listening; 0 otherwise. The mic
     *  button shows it, so a mic that hears the person looks different from one that hears nothing. */
    level?: SignalAtom<number>;
    isAvailable: () => boolean;
    toggleListening: () => void;
    registerPane: (blockId: string, handle: PaneVoiceHandle) => void;
}

const RESTART_DELAY_MS = 100;

function createWebSpeechVoiceSession(): VoiceSession {
    const SR = (window as any).SpeechRecognition ?? (window as any).webkitSpeechRecognition;
    const isListening = createSignalAtom(false);
    const currentTargetId = createSignalAtom<string | null>(null);
    const lastError = createSignalAtom<string | null>(null);

    if (!SR) {
        return {
            isListening,
            currentTargetId,
            lastError,
            isAvailable: () => false,
            toggleListening: () => {},
            registerPane: () => {},
        };
    }

    const recognition: SpeechRecognition = new SR();
    recognition.continuous = true;
    recognition.interimResults = true;
    recognition.lang = navigator.language;

    let activeHandle: PaneVoiceHandle | null = null;
    let interimActive = false;

    recognition.onresult = (event: SpeechRecognitionEvent) => {
        let interim = "";
        let finals = "";

        for (let i = event.resultIndex; i < event.results.length; i++) {
            const result = event.results[i];
            if (result.isFinal) {
                finals += result[0].transcript;
            } else {
                interim += result[0].transcript;
            }
        }

        if (finals) {
            activeHandle?.setInterim("");
            interimActive = false;
            activeHandle?.appendFinal(finals);
        }

        if (interim) {
            activeHandle?.setInterim(interim);
            interimActive = true;
        } else if (!finals) {
            activeHandle?.setInterim("");
            interimActive = false;
        }
    };

    recognition.onerror = (event: SpeechRecognitionErrorEvent) => {
        // Fatal errors that should stop the session and surface guidance:
        //   not-allowed         — mic permission denied (OS or CEF layer)
        //   service-not-allowed — recognition service unavailable (the Web
        //                         Speech backend doesn't work in CEF; #1591)
        //   audio-capture       — no microphone device present
        const FATAL = ["not-allowed", "service-not-allowed", "audio-capture"];
        if (FATAL.includes(event.error)) {
            isListening._set(false);
            currentTargetId._set(null);
            lastError._set(event.error);
            window.dispatchEvent(new CustomEvent("voice-input-error", { detail: event.error }));
        }
        // "no-speech" and "aborted" are non-fatal; onend auto-restarts.
    };

    recognition.onend = () => {
        if (isListening()) {
            setTimeout(() => {
                if (isListening()) {
                    try { recognition.start(); } catch { /* already started */ }
                }
            }, RESTART_DELAY_MS);
        }
    };

    const toggleListening = () => {
        if (isListening()) {
            recognition.stop();
            if (interimActive) {
                activeHandle?.setInterim("");
                interimActive = false;
            }
            isListening._set(false);
            // Clear target so per-pane mic buttons reflect "no active
            // session" instead of leaving the previous target's button
            // stuck in active state.
            currentTargetId._set(null);
        } else {
            try {
                recognition.start();
                isListening._set(true);
                // A fresh start clears any prior blocked/error state so the
                // mic button drops its "blocked" affordance on retry.
                lastError._set(null);
            } catch {
                // Race with onend auto-restart — ignore.
            }
        }
    };

    return {
        isListening,
        currentTargetId,
        lastError,
        isAvailable: () => true,
        toggleListening,
        registerPane: (blockId, handle) => {
            activeHandle = handle;
            currentTargetId._set(blockId);
        },
    };
}

type VoiceEngineMode = "webspeech" | "whisper-local" | "groq";

let _session: VoiceSession | null = null;
// Which resolved mode `_session` was actually built for. Must be the FULL
// three-way resolution, not just "webspeech vs. whisper" — createWhisperVoiceSession()
// itself branches on "groq" vs. "whisper-local" internally (a captured-once
// `isLocal` controlling webm vs. 16kHz-WAV capture), so a groq<->whisper-local
// change needs a rebuild too, even though both route through that same
// factory function. Collapsing them to one "whisper" bucket here would miss
// exactly that transition.
let _sessionMode: VoiceEngineMode | null = null;

function resolveVoiceEngineMode(): VoiceEngineMode {
    // Engine selection (SPEC_VOICE_STT_ENGINE_2026_06_20.md §5): the Web Speech
    // recognizer can't transcribe in CEF (closed-source Google service), so it's
    // used ONLY when explicitly opted into via `voice:engine: "webspeech"` AND
    // the API exists (dev / real-Chromium). Otherwise the Whisper
    // capture-and-send engine, which is the default everywhere.
    const engine = getSettingsKeyAtom("voice:engine")();
    const hasWebSpeech =
        typeof window !== "undefined" &&
        !!((window as any).SpeechRecognition ?? (window as any).webkitSpeechRecognition);
    if (engine === "webspeech" && hasWebSpeech) return "webspeech";
    if (engine === "whisper-local") return "whisper-local";
    return "groq";
}

/**
 * Settings -> Recording's engine picker (#2751) made `voice:engine` a live,
 * user-facing switch for the first time — previously it was settings.json-only
 * and effectively required an app restart to notice. Rebuilds the underlying
 * session (stopping any in-progress capture cleanly) when the resolved engine
 * no longer matches what it was built for.
 */
function ensureVoiceSession(): VoiceSession {
    const resolvedMode = resolveVoiceEngineMode();
    if (_session && _sessionMode !== resolvedMode) {
        if (_session.isListening()) _session.toggleListening();
        _session = null;
    }
    if (!_session) {
        _session = resolvedMode === "webspeech" ? createWebSpeechVoiceSession() : createWhisperVoiceSession();
        _sessionMode = resolvedMode;
    }
    return _session;
}

const NULL_STRING_SIGNAL: SignalAtom<string | null> = createSignalAtom<string | null>(null);
const NO_GAP_SIGNAL: SignalAtom<VoiceSetupGap | null> = createSignalAtom<VoiceSetupGap | null>(null);
const NO_LEVEL_SIGNAL: SignalAtom<number> = createSignalAtom(0);

/** A SignalAtom that always reads/writes through to whichever session is
 * CURRENT at call time (via `ensureVoiceSession()`), rather than one fixed
 * session captured at creation. This is what makes the facade below safe for
 * long-lived callers to cache once: `resolveVoiceEngineMode()` reads the live
 * `voice:engine` setting on every read, so any reactive scope that calls a
 * facade signal (e.g. a component's JSX) automatically re-subscribes to
 * whichever underlying session is current, and re-runs when the engine
 * setting itself changes — not just when the old session's own signal fires
 * (which stops happening the moment that session is discarded). */
function facadeSignal<T>(pick: (s: VoiceSession) => SignalAtom<T> | undefined, fallback: SignalAtom<T>): SignalAtom<T> {
    const read = (() => (pick(ensureVoiceSession()) ?? fallback)()) as SignalAtom<T>;
    (read as any)._set = (v: T) => (pick(ensureVoiceSession()) ?? fallback)._set(v);
    return read;
}

let _facade: VoiceSession | null = null;

/** Voice input is switched off (`voice:enabled: false`, Settings > Recording). Off is off for every way of starting
 *  it: the button, the shortcut, and anything added later, because they all start it through `getVoiceSession()`. */
export function voiceInputOff(): boolean {
    return getSettingsKeyAtom("voice:enabled")() === false;
}

/** `VoiceSetupGap.missing` when what is missing is the switch itself. */
const VOICE_OFF_GAP = "off";

/** A start was asked for while voice input is off. A pane with the line above its composer says it there, and it
 *  stays until it is dismissed or voice input is back on; any other pane gets the app's toast. */
function sayVoiceIsOff(blockId: string, handle: PaneVoiceHandle): void {
    if (handle.showsSetupNotice) getVoiceSession().notSetUp?._set({ blockId, missing: VOICE_OFF_GAP, detail: null });
    else window.dispatchEvent(new CustomEvent("voice-input-error", { detail: "voice-off" }));
}

/**
 * A press of a pane's microphone by the keyboard shortcut (`pane:voice`): starts voice input into that pane, stops it
 * when that pane has it, or moves it there when another pane has it, as a click on the pane's button does. Switched
 * off, nothing starts and the person is told so (the button is not there to say it); nothing happens when voice
 * input can't run here; a stop always goes through.
 */
export function toggleVoiceFor(blockId: string, handle: PaneVoiceHandle): void {
    const voice = getVoiceSession();
    const wasListening = voice.isListening();
    if (!wasListening && voiceInputOff()) return sayVoiceIsOff(blockId, handle);
    if (!wasListening && !voice.isAvailable()) return;
    const wasMine = wasListening && voice.currentTargetId() === blockId;
    // The pane is bound first: the session reads its handle on every result, so a press in another pane retargets.
    voice.registerPane(blockId, handle);
    if (!wasListening || wasMine) voice.toggleListening();
}

/** The pane being spoken into is closed: nothing left shows that the microphone is on, so it stops. A tab switch or a
 *  move keeps the block, so it doesn't count. */
function stopWhenItsPaneCloses(voice: VoiceSession): void {
    let present: string | null = null;
    createEffect(() => {
        const id = voice.isListening() ? voice.currentTargetId() : null;
        if (!id) {
            present = null;
            return;
        }
        if (getMuxObjectAtom(makeORef("block", id))()) present = id;
        else if (present === id) untrack(() => voice.toggleListening());
    });
}

/**
 * Returns a STABLE facade object (same identity forever) so long-lived
 * callers that cache the return value once at component setup — MicButton.tsx,
 * AgentFooter.tsx, both `const voice = getVoiceSession()` at the top of the
 * component body, not re-invoked per render — still always operate on
 * whichever underlying session is current. An earlier version of this fix
 * (this same PR) rebuilt the underlying session correctly but returned it
 * directly, so only call sites that invoke `getVoiceSession()` fresh on every
 * use (keymodel.ts's global hotkey handler) actually observed the rebuild;
 * the primary per-pane mic-button path did not. Found in PR #2751 re-review.
 */
export function getVoiceSession(): VoiceSession {
    if (_facade) return _facade;
    _facade = {
        isListening: facadeSignal((s) => s.isListening, createSignalAtom(false)),
        currentTargetId: facadeSignal((s) => s.currentTargetId, createSignalAtom<string | null>(null)),
        lastError: facadeSignal((s) => s.lastError, NULL_STRING_SIGNAL),
        lastErrorDetail: facadeSignal((s) => s.lastErrorDetail, NULL_STRING_SIGNAL),
        notSetUp: facadeSignal((s) => s.notSetUp, NO_GAP_SIGNAL),
        level: facadeSignal((s) => s.level, NO_LEVEL_SIGNAL),
        isAvailable: () => !voiceInputOff() && ensureVoiceSession().isAvailable(),
        toggleListening: () => {
            const session = ensureVoiceSession();
            // Switched off, nothing starts it. A session that is listening can always be stopped.
            if (voiceInputOff() && !session.isListening()) return;
            session.toggleListening();
        },
        registerPane: (blockId, handle) => ensureVoiceSession().registerPane(blockId, handle),
    };
    // Switched off while it listens: it stops, and the microphone is let go. Switched back on, a line that said it
    // was off has nothing left to say.
    createRoot(() =>
        createEffect(() => {
            if (voiceInputOff()) {
                if (_session?.isListening()) _session.toggleListening();
                return;
            }
            const gap = _session?.notSetUp ?? NO_GAP_SIGNAL;
            if (untrack(gap)?.missing === VOICE_OFF_GAP) gap._set(null);
        })
    );
    createRoot(() => stopWhenItsPaneCloses(_facade!));
    return _facade;
}
