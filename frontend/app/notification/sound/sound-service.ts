// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sound service — the orchestrator.
 *
 * Spec: docs/specs/SPEC_SOUND_NOTIFICATIONS_2026_06_05.md §4.6.
 *
 * Responsibilities:
 *   1. Open the AudioContext once the app has drawn and is idle, never
 *      with sounds off, and resume it on the first user gesture (autoplay
 *      policy). A gesture that arrives first opens it as before.
 *   2. Hold the SoundPlayer and route every sound event through it.
 *   3. Track which agent-pane events translate to which sound IDs
 *      (subscribed via the agent-pane-state-store multicast).
 *   4. Apply settings gating (master enable, per-event enable,
 *      master volume), coalesce, and focus suppression.
 *   5. Honor replay mode so historical events don't play sound.
 *
 * Installed once from app-init via `installSoundService()`.
 */

import { emitActivityFlash } from "@/app/notification/activity-flash";
import { focusManager } from "@/app/store/focusManager";
import { getSettingsKeyAtom } from "@/app/store/global";
import { makeWindowFocusSignal } from "@/app/window/window-focus";
import {
    addEventListener as addPaneListener,
    type AgentPaneEvent,
} from "@/app/store/agent-pane-state-store";
import { createEffect, createRoot } from "solid-js";
import { notify, subscribeSoundEvents, type SoundEvent } from "./sound-events";
import { mayPlayFromBus, SOUNDS, type SoundDef, type SoundId } from "./sounds";
import { SoundPlayer } from "./sound-player";
import { afterGesture } from "./after-gesture";
import { whenIdleAfterFirstPaint } from "./open-when-idle";
import { noteSound } from "./sound-history";
import { audibleFlashDelayMs, flashPatternForCategory, flashPatternForSyllable } from "./flash-patterns";
import { paramsForTool } from "./tool-tones";
import { TOOL_TONE_COALESCE_MS, ToolTonesPlayer } from "./tool-tones-player";
import { WAITING_LOOP_MS, WaitingTonePlayer } from "./waiting-tone-player";
import { APP_KEY_PREFIX } from "@/app/notification/waiting-keys";
import { playShutdownTone } from "./shutdown-tone";
import { soundsOn } from "./sound-master";
import {
    DEFAULT_MASTER_VOLUME,
    DEFAULT_TOOLTONES_VOLUME,
    DEFAULT_WAITING_VOLUME,
} from "./sound-defaults";

let installed = false;
let replayMode = false;
let windowFocusedSignal: (() => boolean) | null = null;
const player = new SoundPlayer();
const toolTones = new ToolTonesPlayer();
const waitingTones = new Map<string, WaitingTonePlayer>(); // blockId → player
const waitingTimeouts = new Map<string, ReturnType<typeof setTimeout>>();
/** A waiting pane's tab flashes once per loop of the tone, while it sounds. */
const waitingFlashes = new Map<string, ReturnType<typeof setInterval>>();
// blockIds whose tone is temporarily faded out because the pane is focused.
// The player stays in waitingTones so it can be restarted when focus leaves.
const suspendedByFocus = new Set<string>();
const lastFiredAt = new Map<SoundId, number>();
// `${blockId}\0${tool}` → when that pane last flashed for that tool.
const lastToolFlashAt = new Map<string, number>();
// Stale keys are only swept once the map grows past this, so the common
// case does no iteration at all.
const TOOL_FLASH_COALESCE_MAX_KEYS = 256;

const WAITING_AUTO_STOP_MS = 5 * 60 * 1000;

/**
 * Toggle replay mode. While true, the bus still receives events but
 * the service drops every play. The session-replay infrastructure
 * (SPEC_AGENT_PANE_SESSION_REPLAY_2026_05_12.md) flips this around
 * its historical dispatches so the user doesn't hear a din of past
 * turn-completions when scrubbing a replay.
 */
export function setReplayMode(value: boolean): void {
    replayMode = value;
}

/** The sound `ev` asks for, unless the bus may not play it (see `mayPlayFromBus`). */
function busSound(ev: SoundEvent): SoundDef | null {
    const def = SOUNDS[ev.id];
    if (!def) return null;
    if (mayPlayFromBus(def, ev)) return def;
    console.warn(`[sound] ${ev.id} refused: an event sound names its pane, and an ask sound comes from the registry`);
    return null;
}

/** Whether sounds are on. The audio device is opened for nothing else, so it is never opened with this off. */
function soundsEnabled(): boolean {
    return soundsOn();
}

/** Why the device was opened, for the one `[perf]` line that says what it cost. */
type OpenWhy = "idle" | "gesture";

/** Whether the page has had a user gesture, after which a suspended context may be resumed. */
function pageHasHadAGesture(): boolean {
    return typeof navigator !== "undefined" && navigator.userActivation?.hasBeenActive === true;
}

/**
 * Open the audio context (the slow part: it blocks the page for as long as the machine's audio stack takes, so the
 * time is written to the log as one `[perf]` line), then hook the tool tones and any waiting players into it and its
 * master gain. With sounds off it does nothing. The context made before any gesture stays suspended until `resume`.
 */
async function primeNow(why: OpenWhy, resume: boolean): Promise<void> {
    if (!soundsEnabled()) return;
    const opening = player.getAudioContext() === null;
    const startedAt = nowMs();
    const primed = player.prime();
    // `prime()` runs up to its first await at once: the constructor, which is the part that blocks.
    if (opening && player.getAudioContext() !== null) {
        console.warn(`[perf] audio-open ${Math.round(nowMs() - startedAt)}ms why=${why}`);
    }
    await primed;
    const ctx = player.getAudioContext();
    const master = player.getMasterGain();
    if (!ctx || !master) return;
    // A context made without a gesture is suspended; the page's gesture lets it run.
    if (resume && ctx.state === "suspended") void ctx.resume?.().catch(() => {});
    if (!toolTones.isAttached()) toolTones.attach(ctx, master);
    // Attach any waiting players that were created before prime.
    for (const wp of waitingTones.values()) {
        if (!wp.isAttached()) wp.attach(ctx, master);
    }
}

/**
 * The first-gesture handler that primes the AudioContext, then hooks the
 * tool-tones chain and any waiting players into it. It disarms itself, so it
 * is built here where it can name itself.
 */
function makePrimeOnce(): (e: Event) => Promise<void> {
    // Prime AudioContext on the first user gesture, exactly once.
    // After priming, hook the tool-tones chain into the same context +
    // master gain so a single OS volume slider controls both subsystems.
    //
    // Deliberately NOT `{ once: true }`: the browser's autoplay policy
    // requires a REAL user gesture to unlock an AudioContext, so a
    // synthetic (non-trusted) event must be ignored rather than consumed --
    // `{ once: true }` would remove the listener on ANY event regardless of
    // what the handler does, permanently losing the ability to prime via
    // that gesture type if the first one to arrive happened to be synthetic
    // (e.g. window/browser-pane-outside-click-bridge.ts's own synthetic
    // pointerdown -- reagentx P1 on PR #2597). Removal is manual instead,
    // gated on isTrusted, so an untrusted event leaves both listeners armed
    // for the next real one.
    //
    // The device is normally open already (`bindIdleOpen`), and this only lets it run. When the gesture comes
    // first, the priming waits until the gesture is over (after-gesture.ts): opening the audio device blocks
    // the page for as long as the machine's audio stack takes (16 s once, on a debug build), and run inside
    // the press it froze the pane drag that press was starting. The page has had its user gesture by then, and
    // that is what the autoplay policy asks for.
    const primeOnce = (e: Event): Promise<void> => {
        if (!e.isTrusted) return Promise.resolve();
        document.removeEventListener("pointerdown", primeOnce, true);
        document.removeEventListener("keydown", primeOnce, true);
        return new Promise<void>((resolve) => {
            afterGesture(e, () => void primeNow("gesture", true).finally(resolve));
        });
    };
    return primeOnce;
}

/**
 * Open the audio device while the page is idle after its first frame, not in the middle of the first press or key.
 * Runs again when sounds are turned on after being off. Nothing is opened while they are off, and the check is made
 * again when the idle time comes, since the settings may not have been in when this was asked.
 */
function bindIdleOpen(): () => void {
    let cancel: (() => void) | null = null;
    createEffect(() => {
        if (!soundsEnabled()) return;
        if (cancel || player.getAudioContext() !== null) return;
        cancel = whenIdleAfterFirstPaint(() => {
            cancel = null;
            void primeNow("idle", pageHasHadAGesture());
        });
    });
    return () => {
        cancel?.();
        cancel = null;
    };
}

/**
 * Reactively thread the master-volume + tool-tones-volume settings
 * into their respective gain nodes. Call inside the install's root.
 */
function bindVolumeEffects(): void {
    createEffect(() => {
        const vol = getSettingsKeyAtom("notify:sounds:volume")();
        player.setMasterGain(typeof vol === "number" ? vol : DEFAULT_MASTER_VOLUME);
    });
    createEffect(() => {
        const vol = getSettingsKeyAtom("notify:tooltones:volume")();
        toolTones.setVolume(typeof vol === "number" ? vol : DEFAULT_TOOLTONES_VOLUME);
    });
    createEffect(() => {
        const vol = getSettingsKeyAtom("notify:sounds:waiting:volume")();
        const v = typeof vol === "number" ? vol : DEFAULT_WAITING_VOLUME;
        for (const wp of waitingTones.values()) wp.setVolume(v);
    });
}

/**
 * Spec §8: kill all active waiting tones when the master switch or
 * the per-event toggle is turned off mid-loop. Created BEFORE the
 * focus-resume effect so it runs first in the same reactive batch —
 * this prevents a disabled tone from being re-started by the resume
 * path when settings change at the same moment focus leaves the pane.
 */
function bindWaitingOffEffect(): void {
    createEffect(() => {
        const masterOn = soundsOn();
        const perEventEnabled = getSettingsKeyAtom("notify:sound:agent.waiting.for.input")();
        if (!masterOn || perEventEnabled === false) {
            for (const blockId of [...waitingTones.keys()]) {
                stopWaiting(blockId);
            }
        }
    });
}

/**
 * Spec §8: reactively suspend the waiting tone when the source pane
 * gains focus, and resume it when focus moves elsewhere.
 * "Suspend" = fade out but keep the player in waitingTones so it can
 * be restarted from the top when focus leaves.
 */
function bindWaitingFocusEffect(windowFocused: () => boolean): void {
    createEffect(() => reconcileWaitingFocus(windowFocused));
}

function reconcileWaitingFocus(windowFocused: () => boolean): void {
    const focusedId = focusManager.blockFocusAtom();
    const winFocused = windowFocused();
    const suppressRaw = getSettingsKeyAtom("notify:sounds:suppresswhenfocused")();
    const shouldSuppress = suppressRaw !== false;
    const vol = (getSettingsKeyAtom("notify:sounds:waiting:volume")() as number | undefined) ?? DEFAULT_WAITING_VOLUME;

    const toSuspend: string[] = [];
    const toResume: string[] = [];
    for (const blockId of waitingTones.keys()) {
        const suppressed = shouldSuppress && winFocused && (focusedId === blockId || blockId.startsWith(APP_KEY_PREFIX));
        if (suppressed && !suspendedByFocus.has(blockId)) toSuspend.push(blockId);
        else if (!suppressed && suspendedByFocus.has(blockId)) toResume.push(blockId);
    }
    for (const blockId of toSuspend) {
        void waitingTones.get(blockId)!.stop();
        suspendedByFocus.add(blockId);
        stopWaitingFlash(blockId);
    }
    for (const blockId of toResume) {
        suspendedByFocus.delete(blockId);
        waitingTones.get(blockId)?.start(vol);
        startWaitingFlash(blockId);
    }
}

/** The bus listener: one sound event, through every gate, to the player and its visual twin. */
function handleBusEvent(ev: SoundEvent, windowFocused: () => boolean): void {
    if (replayMode) return;
    if (!shouldPlay(ev, windowFocused)) return;
    const def = busSound(ev);
    if (!def) return;
    const now =
        typeof performance !== "undefined" && performance.now
            ? performance.now()
            : Date.now();
    const last = lastFiredAt.get(ev.id) ?? 0;
    if (now - last < (def.coalesceMs ?? 300)) return;
    lastFiredAt.set(ev.id, now);
    let startAt: number | null = null;
    try {
        startAt = playEventSound(def, ev);
        logPlayed(ev.id, startAt !== null);
    } catch (e) {
        console.warn(`[sound] play threw for ${ev.id}`, e);
    }
    // The visual twin, past every gate the sound itself passed (master,
    // per-event, focus suppression, coalesce) and whether or not the
    // player is primed. SPEC_AGENT_ACTIVITY_FLASH_SOUND_SYNC_2026_09_24.md
    // §3.5 (Phase 2).
    if (ev.sourceBlockId && getSettingsKeyAtom("notify:tooltones:flash")() !== false) {
        const ctx = player.getAudioContext();
        emitActivityFlash({
            blockId: ev.sourceBlockId,
            pattern: flashPatternForCategory(def.category),
            delayMs: ctx && typeof startAt === "number" ? audibleFlashDelayMs(ctx, startAt, nowMs()) : 0,
        });
    }
}

/**
 * Install the sound service. Idempotent — subsequent calls no-op.
 * Returns a cleanup function for tests; production code does not
 * uninstall.
 */
export function installSoundService(): () => void {
    if (installed) return () => undefined;
    installed = true;

    const windowFocused = makeWindowFocusSignal();
    windowFocusedSignal = windowFocused;

    const primeOnce = makePrimeOnce();
    document.addEventListener("pointerdown", primeOnce, { capture: true });
    document.addEventListener("keydown", primeOnce, { capture: true });

    let cancelIdleOpen: () => void = () => undefined;
    const volumeDispose = createRoot((dispose) => {
        cancelIdleOpen = bindIdleOpen();
        bindVolumeEffects();
        bindWaitingOffEffect();
        bindWaitingFocusEffect(windowFocused);
        return dispose;
    });

    // Bus → player.
    const busUnsub = subscribeSoundEvents((ev) => handleBusEvent(ev, windowFocused));

    // Reducer events → bus.
    const paneUnsub = addPaneListener((blockId, event) => {
        mapAgentPaneEvent(blockId, event);
    });

    return () => {
        busUnsub();
        paneUnsub();
        cancelIdleOpen();
        volumeDispose();
        document.removeEventListener("pointerdown", primeOnce, true);
        document.removeEventListener("keydown", primeOnce, true);
        installed = false;
    };
}

/**
 * One line per event sound that reached the player, so a report of a loud or doubled tone shows its time, its window
 * and what was sounding with it: `[sound] id=agent.turn.complete window=main voices=2 peak=0.45 played=true`. `peak` is the
 * sum of the sounding tones' levels before the limiter; `played=false` is a tone the cap held back.
 */
function logPlayed(id: SoundId, played: boolean): void {
    if (!player.isPrimed()) return;
    const { voices, peak } = player.lastTake;
    console.info(`[sound] id=${id} window=${windowLabel()} voices=${voices} peak=${peak.toFixed(2)} played=${played}`);
}

function windowLabel(): string {
    try {
        return new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    } catch {
        return "main";
    }
}

/** Plays an event sound and notes it, for the Audit's "who was that", when it was heard (the player is primed). */
function playEventSound(def: SoundDef, ev: SoundEvent): number | null {
    const startAt = player.play(def, ev.override?.gain ?? 1);
    if (startAt !== null && ev.sourceBlockId) noteSound({ blockId: ev.sourceBlockId, event: ev.id, at: Date.now() });
    return startAt;
}

function mapAgentPaneEvent(blockId: string, event: AgentPaneEvent): void {
    switch (event.type) {
        case "tool-started":
            playToolToneIfAllowed(blockId, event.name, event.label, event.full);
            return;
        case "turn-ended":
            if (event.outcome === "completed") {
                notify("agent.turn.complete", { sourceBlockId: blockId });
            } else if (event.outcome === "errored") {
                notify("agent.turn.error", { sourceBlockId: blockId });
            } else if (
                event.outcome === "stopped" ||
                event.outcome === "interrupted"
            ) {
                notify("agent.turn.interrupted", { sourceBlockId: blockId });
            }
            return;
        case "submit-timed-out":
            notify("agent.turn.error", { sourceBlockId: blockId });
            return;
        case "interrupt-timed-out":
            notify("agent.turn.interrupted", { sourceBlockId: blockId });
            return;
        case "pending-accepted":
            if (event.wasPresent) {
                notify("agent.message.accepted", { sourceBlockId: blockId });
            }
            return;
        case "pending-rejected":
            if (event.wasPresent) {
                notify("agent.message.rejected", { sourceBlockId: blockId });
            }
            return;
        case "waiting-for-input":
            startWaiting(blockId);
            return;
        case "waiting-ended":
            stopWaiting(blockId);
            return;
    }
}

function startWaiting(blockId: string): void {
    if (replayMode) return;
    if (!soundsOn()) return;
    if (getSettingsKeyAtom("notify:sound:agent.waiting.for.input")() === false) return;

    // Always create and register the player, even if the pane is currently
    // focused. This lets the reactive focus-resume effect restart the tone
    // when focus moves away — spec §8 "resume on unfocus."
    let wp = waitingTones.get(blockId);
    if (!wp) {
        wp = new WaitingTonePlayer();
        const ctx = player.getAudioContext();
        const master = player.getMasterGain();
        if (ctx && master) wp.attach(ctx, master);
        waitingTones.set(blockId, wp);
    }

    // 5-minute safety cutoff (arm regardless of focus state).
    const existing = waitingTimeouts.get(blockId);
    if (existing !== undefined) clearTimeout(existing);
    waitingTimeouts.set(
        blockId,
        setTimeout(() => stopWaiting(blockId), WAITING_AUTO_STOP_MS),
    );

    const suppressRaw = getSettingsKeyAtom("notify:sounds:suppresswhenfocused")();
    const suppressWhenFocused = suppressRaw !== false;
    if (
        suppressWhenFocused &&
        (focusManager.blockFocusAtom() === blockId || blockId.startsWith(APP_KEY_PREFIX)) &&
        windowFocusedSignal?.()
    ) {
        // Pane is currently focused — mark as suspended so the reactive
        // focus-leave effect can restart the tone when focus moves away.
        suspendedByFocus.add(blockId);
        console.info(`[waiting] tone held window=${windowLabel()} key=${blockId} (the pane or window is in front)`);
        return;
    }

    const vol =
        (getSettingsKeyAtom("notify:sounds:waiting:volume")() as number | undefined) ?? DEFAULT_WAITING_VOLUME;
    wp.start(vol);
    startWaitingFlash(blockId);
    console.info(`[waiting] tone start window=${windowLabel()} key=${blockId} volume=${vol}`);
}

/**
 * The waiting tone's visual twin: the pane's tab (and its window's tab)
 * flashes on each loop of the arpeggio while the tone sounds, under the same
 * flash setting as tool tones
 * (REPORT_AGENT_ATTENTION_CTA_CONTRAST_AND_TONE_2026_10_10.md §2).
 */
function startWaitingFlash(blockId: string): void {
    if (waitingFlashes.has(blockId) || blockId.startsWith(APP_KEY_PREFIX)) return;
    const flash = () => {
        if (getSettingsKeyAtom("notify:tooltones:flash")() === false) return;
        emitActivityFlash({ blockId, pattern: flashPatternForCategory("warning"), delayMs: 0 });
    };
    flash();
    waitingFlashes.set(blockId, setInterval(flash, WAITING_LOOP_MS));
}

function stopWaitingFlash(blockId: string): void {
    const t = waitingFlashes.get(blockId);
    if (t !== undefined) {
        clearInterval(t);
        waitingFlashes.delete(blockId);
    }
}

/**
 * The falling shutdown chime: someone other than the user asked to shut an
 * agent down and the user has 30 s to keep it (SPEC_AGENT_SELF_QUIT §6.5).
 * Under the master switch and its own `notify:sound:agent.shutdown.pending`;
 * not suppressed for a focused pane — the countdown is running either way.
 */
export function playShutdownPendingTone(): boolean {
    if (replayMode) return false;
    if (!soundsOn()) return false;
    if (getSettingsKeyAtom("notify:sound:agent.shutdown.pending")() === false) return false;
    const ctx = player.getAudioContext();
    const master = player.getMasterGain();
    if (!ctx || !master) return false;
    const vol =
        (getSettingsKeyAtom("notify:sounds:waiting:volume")() as number | undefined) ?? DEFAULT_WAITING_VOLUME;
    playShutdownTone(ctx, master, vol);
    return true;
}

function stopWaiting(blockId: string): void {
    const t = waitingTimeouts.get(blockId);
    if (t !== undefined) {
        clearTimeout(t);
        waitingTimeouts.delete(blockId);
    }
    suspendedByFocus.delete(blockId);
    stopWaitingFlash(blockId);
    const wp = waitingTones.get(blockId);
    if (wp) {
        void wp.stop();
        waitingTones.delete(blockId);
        console.info(`[waiting] tone stop window=${windowLabel()} key=${blockId}`);
    }
}

/**
 * Tool-tone playback path. Separate from the SoundEvent bus because
 * the policy is different (on-by-default, scope-based instead of
 * focus-suppressing) and the player is a different chain.
 *
 * Spec: docs/specs/SPEC_AGENT_TOOL_CALL_TONES_2026_06_05.md §6.
 */
function playToolToneIfAllowed(blockId: string, tool: string, label?: string, full?: string): void {
    if (replayMode) return;
    // v1 master kill-switch silences tool tones too (shared chain).
    if (!soundsOn()) return;
    // Tool-tones enable; absence = default on.
    if (getSettingsKeyAtom("notify:tooltones:enabled")() === false) return;
    const scope = getSettingsKeyAtom("notify:tooltones:scope")() ?? "all";
    if (scope === "focused") {
        const windowFocused = makeWindowFocusSignal();
        if (
            focusManager.blockFocusAtom() !== blockId ||
            !windowFocused()
        ) {
            return;
        }
    }
    // "window" mode (v1.5) falls through to "all" for now; see spec §8.5.
    const ctx = player.getAudioContext();
    let startAt: number | null = null;
    if (ctx && toolTones.isAttached()) {
        try {
            startAt = toolTones.play(ctx, tool);
            // The tone is keyed by the tool; the note says what the call was about, in the short words the pane uses,
            // and keeps its words whole for the readout's tooltip.
            noteSound({ blockId, event: "tool", tool: label ?? tool, full, at: Date.now() });
        } catch (e) {
            console.warn(`[sound] tool-tone play threw for ${tool}`, e);
        }
    }
    // The visual twin fires after the policy gates whether or not audio
    // played, so it works before priming and at volume 0
    // (SPEC_AGENT_ACTIVITY_TAB_FLASH_2026_09_23.md §2.2). When there is a
    // tone to hear — this call's own, or the one it was coalesced into — the
    // flash waits for it to become audible
    // (SPEC_AGENT_ACTIVITY_FLASH_SOUND_SYNC_2026_09_24.md §3.6).
    if (getSettingsKeyAtom("notify:tooltones:flash")() === false) return;
    const now = nowMs();
    if (!claimToolFlash(blockId, tool, now)) return;
    const delayMs = ctx && typeof startAt === "number" ? audibleFlashDelayMs(ctx, startAt, now) : 0;
    emitActivityFlash({ blockId, pattern: flashPatternForSyllable(paramsForTool(tool)), delayMs });
}

/**
 * Mirror the tone's coalesce for the flash, per pane: a second fire of the
 * same tool from the same pane within the tone's window is one strike, not
 * two. Keyed by pane rather than by tool alone (as the audio is) because
 * every pane has its own targets: two panes running Read at once make one
 * audible syllable, and both of them made it.
 */
function claimToolFlash(blockId: string, tool: string, now: number): boolean {
    const key = `${blockId}\u0000${tool}`;
    const last = lastToolFlashAt.get(key);
    if (last !== undefined && now - last < TOOL_TONE_COALESCE_MS) return false;
    lastToolFlashAt.set(key, now);
    if (lastToolFlashAt.size > TOOL_FLASH_COALESCE_MAX_KEYS) {
        for (const [k, at] of lastToolFlashAt) {
            if (now - at >= TOOL_TONE_COALESCE_MS) lastToolFlashAt.delete(k);
        }
    }
    return true;
}

function nowMs(): number {
    return typeof performance !== "undefined" && performance.now ? performance.now() : Date.now();
}

function shouldPlay(ev: SoundEvent, windowFocused: () => boolean): boolean {
    if (!soundsOn()) return false;
    const def = SOUNDS[ev.id];
    if (!def) return false;
    const perEvent = getSettingsKeyAtom(def.settingKey)();
    if (perEvent === false) return false;

    const suppressRaw = getSettingsKeyAtom(
        "notify:sounds:suppresswhenfocused",
    )();
    const suppressWhenFocused = suppressRaw !== false; // default true
    if (
        suppressWhenFocused &&
        ev.sourceBlockId &&
        focusManager.blockFocusAtom() === ev.sourceBlockId &&
        windowFocused()
    ) {
        return false;
    }
    return true;
}

// ── Test helpers (NEVER call from production) ─────────────────────────

export function __resetSoundService(): void {
    player.__reset();
    installed = false;
    replayMode = false;
    windowFocusedSignal = null;
    lastFiredAt.clear();
    lastToolFlashAt.clear();
    toolTones.__resetCoalesce();
    for (const t of waitingTimeouts.values()) clearTimeout(t);
    waitingTimeouts.clear();
    for (const t of waitingFlashes.values()) clearInterval(t);
    waitingFlashes.clear();
    waitingTones.clear();
    suspendedByFocus.clear();
}

export function __getWaitingTones(): Map<string, WaitingTonePlayer> {
    return waitingTones;
}

export function __getSoundPlayer(): SoundPlayer {
    return player;
}

export function __getToolTonesPlayer(): ToolTonesPlayer {
    return toolTones;
}
