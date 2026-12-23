// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Regression test for PR #2751 review (re-review round): getVoiceSession()
 * must return a STABLE object so long-lived callers that cache it once at
 * component setup (MicButton.tsx, AgentFooter.tsx: `const voice =
 * getVoiceSession()` at the top of the component body) still observe an
 * engine change made later via Settings -> Recording's live engine picker.
 * An earlier fix in this same PR rebuilt the underlying session correctly
 * but returned it directly, so only call sites that re-invoke
 * getVoiceSession() fresh on every use (keymodel.ts's global hotkey) actually
 * saw the rebuild — this test exercises the cached-at-setup pattern instead,
 * which is the primary per-pane mic-button path.
 */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSignalAtom } from "@/util/util";

let engineSignal: ReturnType<typeof createSignal<string | null>>;
// `voice:enabled`: undefined on a fresh install (on), false when the person switched voice input off.
let enabledSignal: ReturnType<typeof createSignal<boolean | undefined>>;

vi.mock("@/app/store/global", () => ({
    getSettingsKeyAtom: (key: string) => {
        if (key === "voice:engine") return engineSignal[0];
        if (key === "voice:enabled") return enabledSignal[0];
        return () => null;
    },
}));

// The blocks the window holds: a pane that is closed leaves it.
let blocks: ReturnType<typeof createSignal<Record<string, object | null>>>;
vi.mock("@/app/store/mos", () => ({
    makeORef: (type: string, id: string) => `${type}:${id}`,
    getMuxObjectAtom: (oref: string) => () => blocks[0]()[oref.slice("block:".length)] ?? null,
}));

let nextMockSessionId = 0;
vi.mock("./whisperVoiceEngine", () => ({
    createWhisperVoiceSession: vi.fn(() => {
        const id = ++nextMockSessionId;
        const isListening = createSignalAtom(false);
        const currentTargetId = createSignalAtom<string | null>(null);
        const lastError = createSignalAtom<string | null>(null);
        return {
            __id: id,
            isListening,
            currentTargetId,
            lastError,
            isAvailable: () => true,
            toggleListening: () => isListening._set(!isListening()),
            registerPane: (blockId: string) => currentTargetId._set(blockId),
        };
    }),
    pickMime: () => "audio/webm",
}));

describe("getVoiceSession — cached facade observes a live engine switch", () => {
    beforeEach(() => {
        vi.resetModules();
        engineSignal = createRoot(() => createSignal<string | null>("groq"));
        enabledSignal = createRoot(() => createSignal<boolean | undefined>(undefined));
        blocks = createRoot(() => createSignal<Record<string, object | null>>({}));
    });
    afterEach(() => vi.clearAllMocks());

    it("a session cached once at 'component setup' still reflects a later engine change", async () => {
        const { getVoiceSession } = await import("./useVoiceInput");
        const { createWhisperVoiceSession } = await import("./whisperVoiceEngine");

        // Simulates MicButton.tsx: fetched once, never re-invoked.
        const voice = getVoiceSession();

        voice.registerPane("pane-a", { appendFinal: () => {}, setInterim: () => {} });
        voice.toggleListening();
        expect(createWhisperVoiceSession).toHaveBeenCalledTimes(1); // lazily built on first real use
        expect(voice.isListening()).toBe(true);
        expect(voice.currentTargetId()).toBe("pane-a");

        // The user flips Settings -> Recording's engine picker from groq to
        // whisper-local. No component re-fetches getVoiceSession() — this is
        // exactly the cached-reference scenario the earlier fix missed.
        createRoot(() => engineSignal[1]("whisper-local"));

        // The cached `voice` facade must now be backed by a NEW underlying
        // session, not the stale groq one — checked on next actual use.
        expect(voice.isListening()).toBe(false); // fresh session, nothing listening yet
        expect(voice.currentTargetId()).toBe(null);
        expect(createWhisperVoiceSession).toHaveBeenCalledTimes(2);

        voice.registerPane("pane-b", { appendFinal: () => {}, setInterim: () => {} });
        voice.toggleListening();
        expect(voice.isListening()).toBe(true);
        expect(voice.currentTargetId()).toBe("pane-b");

        // Same call again with no further engine change must NOT rebuild again.
        void getVoiceSession();
        expect(createWhisperVoiceSession).toHaveBeenCalledTimes(2);
    });

    it("returns the exact same object identity across engine changes (safe to cache)", async () => {
        const { getVoiceSession } = await import("./useVoiceInput");
        const first = getVoiceSession();
        createRoot(() => engineSignal[1]("whisper-local"));
        // Re-reading a signal on the SAME facade object is how a real caller
        // would observe the change — re-fetching getVoiceSession() itself
        // must also still be the same object, since some callers do that too.
        const second = getVoiceSession();
        expect(second).toBe(first);
    });
});

describe("voice input switched off (voice:enabled: false) is off for every way of starting it", () => {
    const handle = { appendFinal: () => {}, setInterim: () => {} };
    // The app's toast is asked for with an event on the window, which these tests stand in for.
    const dispatchEvent = vi.fn();
    const toasts = () => dispatchEvent.mock.calls.map(([e]) => [(e as CustomEvent).type, (e as CustomEvent).detail]);
    beforeEach(() => {
        vi.resetModules();
        engineSignal = createRoot(() => createSignal<string | null>("groq"));
        enabledSignal = createRoot(() => createSignal<boolean | undefined>(false));
        dispatchEvent.mockReset();
        vi.stubGlobal("window", { dispatchEvent });
    });
    afterEach(() => {
        vi.clearAllMocks();
        vi.unstubAllGlobals();
    });

    it("the button's start does nothing, and the session says it is not available", async () => {
        const { getVoiceSession, voiceInputOff } = await import("./useVoiceInput");
        const voice = getVoiceSession();
        expect(voiceInputOff()).toBe(true);
        expect(voice.isAvailable()).toBe(false);
        // What MicButton does on a click.
        voice.registerPane("pane-a", handle);
        voice.toggleListening();
        expect(voice.isListening()).toBe(false);

        // Switched back on, the same click starts it.
        enabledSignal[1](true);
        expect(voice.isAvailable()).toBe(true);
        voice.toggleListening();
        expect(voice.isListening()).toBe(true);
    });

    it("the shortcut starts nothing, binds no pane, and says that voice input is off", async () => {
        const { getVoiceSession, toggleVoiceFor } = await import("./useVoiceInput");
        const voice = getVoiceSession();

        // A pane with the line above its composer says it there, with no toast.
        toggleVoiceFor("pane-a", { ...handle, showsSetupNotice: true });
        expect(voice.isListening()).toBe(false);
        expect(voice.currentTargetId()).toBeNull();
        expect(voice.notSetUp?.()).toEqual({ blockId: "pane-a", missing: "off", detail: null });
        expect(toasts()).toEqual([]);

        // Switched back on, the line has nothing left to say.
        enabledSignal[1](true);
        expect(voice.notSetUp?.()).toBeNull();

        // A pane without the line gets the app's toast, and no line is left for another pane to show.
        enabledSignal[1](false);
        toggleVoiceFor("pane-b", handle);
        expect(toasts()).toEqual([["voice-input-error", "voice-off"]]);
        expect(voice.notSetUp?.()).toBeNull();
        expect(voice.isListening()).toBe(false);
    });

    it("switched on, the shortcut starts, moves to another pane, and stops in the pane that has it", async () => {
        enabledSignal[1](undefined);
        const { getVoiceSession, toggleVoiceFor } = await import("./useVoiceInput");
        const voice = getVoiceSession();
        toggleVoiceFor("pane-a", handle);
        expect([voice.isListening(), voice.currentTargetId()]).toEqual([true, "pane-a"]);
        toggleVoiceFor("pane-b", handle);
        expect([voice.isListening(), voice.currentTargetId()]).toEqual([true, "pane-b"]);
        toggleVoiceFor("pane-b", handle);
        expect(voice.isListening()).toBe(false);
    });

    it("switching it off while it listens stops it, and it can't be started again until it is back on", async () => {
        enabledSignal[1](true);
        const { getVoiceSession, toggleVoiceFor } = await import("./useVoiceInput");
        const voice = getVoiceSession();
        toggleVoiceFor("pane-a", handle);
        expect(voice.isListening()).toBe(true);
        enabledSignal[1](false);
        expect(voice.isListening()).toBe(false);
        toggleVoiceFor("pane-a", handle);
        voice.toggleListening();
        expect(voice.isListening()).toBe(false);
    });
});

describe("closing the pane voice input goes into", () => {
    const handle = { appendFinal: () => {}, setInterim: () => {} };
    beforeEach(() => {
        vi.resetModules();
        engineSignal = createRoot(() => createSignal<string | null>("groq"));
        enabledSignal = createRoot(() => createSignal<boolean | undefined>(undefined));
        blocks = createRoot(() => createSignal<Record<string, object | null>>({ "pane-a": {}, "pane-b": {} }));
    });

    it("turns the microphone off", async () => {
        const { toggleVoiceFor, getVoiceSession } = await import("./useVoiceInput");
        toggleVoiceFor("pane-a", handle);
        expect(getVoiceSession().isListening()).toBe(true);
        blocks[1]({ "pane-b": {} });
        expect(getVoiceSession().isListening()).toBe(false);
    });

    it("leaves it on when another pane closes, or when it has moved to a pane that stays", async () => {
        const { toggleVoiceFor, getVoiceSession } = await import("./useVoiceInput");
        toggleVoiceFor("pane-a", handle);
        toggleVoiceFor("pane-b", handle);
        blocks[1]({ "pane-b": {} });
        expect(getVoiceSession().isListening()).toBe(true);
    });
});
