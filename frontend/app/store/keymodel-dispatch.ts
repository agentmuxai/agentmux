// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { keyPlatform, setKeyContextProvider } from "@/app/keybindings";
import {
    lastResolvedCommand,
    guardRefusal,
    listShortcuts,
    noteResolved,
    paneRefusal,
    planKeyPress,
    runCommand,
    type KeyPressPlan,
    type RunResult,
} from "@/app/keybindings/app-api";
import type { KeyEventLike } from "@/app/keybindings/keys";
import { chordLeaderOf, commandForKey, DOC_TAB_HOSTS, resolveKey, type KeyContext, type ResolvedBinding } from "@/app/keybindings/registry";
import type { AgentResetRequest, AgentSetRequest } from "@/app/keybindings/agent-edit";
import { commandRegistry } from "@/app/store/command-registry";
import type { AgentEditResult } from "@/app/store/keybinding-agent-edit";
import { asAgentsCommand } from "@/app/store/agent-command";
import { atoms, getApi, setControlShiftDelayAtom } from "@/app/store/global";
import { getBlockComponentModel } from "@/app/store/block-component-registry";
import { personActedInPage } from "@/app/store/focusManager";
import { pinnedBlockInFocus } from "@/app/store/pin-focus";
import { keysBlockOf } from "@/app/store/tab-kept-in-front";
import { getLayoutModelForStaticTab } from "@/layout/index";
import { isFailure, type SelectionResult } from "@/app/selection/selection-machine";
import { agentMessageJumpFlags } from "@/app/agent-model/jump-to-message";
import { revealBlock } from "@/app/util/reveal-block";
import { isEditableTarget } from "@/util/focusutil";
import * as keyutil from "@/util/keyutil";
import { CHORD_TIMEOUT } from "@/util/sharedconst";
import { createSignal } from "solid-js";

export type KeyHandler = (event: MuxKeyboardEvent) => boolean;

const [simpleControlShift, setSimpleControlShift] = createSignal(false);
/** What each command in the shortcut table (keybindings/defaults.ts) does
 *  when its key is pressed. Filled by registerGlobalKeys (keymodel.ts); a
 *  command without an entry runs from the command registry. */
export const keyCommands = new Map<string, KeyHandler>();
let globalKeybindingsDisabled = false;

/** `KeyboardEvent.key` of a key that only modifies others. */
const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "AltGraph", "OS", "Super", "Hyper"]);

// track current chord state and timeout (for resetting)
let activeChord: string | null = null;
let chordTimeout: NodeJS.Timeout = null;

function resetChord() {
    activeChord = null;
    if (chordTimeout) {
        clearTimeout(chordTimeout);
        chordTimeout = null;
    }
}

function setActiveChord(activeChordArg: string) {
    if (chordTimeout) {
        clearTimeout(chordTimeout);
    }
    activeChord = activeChordArg;
    chordTimeout = setTimeout(() => resetChord(), CHORD_TIMEOUT);
}

/** A chord's first key was pressed and its second is awaited. */
export function isChordActive(): boolean {
    return activeChord != null;
}

export function keyboardMouseDownHandler(e: MouseEvent) {
    if (!e.ctrlKey || !e.shiftKey) {
        unsetControlShift();
    }
}

function setControlShift() {
    setSimpleControlShift(true);
    setTimeout(() => {
        if (simpleControlShift()) {
            setControlShiftDelayAtom(true);
        }
    }, 400);
}

function unsetControlShift() {
    setSimpleControlShift(false);
    setControlShiftDelayAtom(false);
}

export function disableGlobalKeybindings() {
    globalKeybindingsDisabled = true;
}

export function enableGlobalKeybindings() {
    globalKeybindingsDisabled = false;
}

function shouldDispatchToBlock(e: MuxKeyboardEvent): boolean {
    if (atoms.modalOpen()) {
        return false;
    }
    const activeElem = document.activeElement;
    if (activeElem != null && activeElem instanceof HTMLElement) {
        if (activeElem.tagName == "INPUT" || activeElem.tagName == "TEXTAREA" || activeElem.contentEditable == "true") {
            if (activeElem.classList.contains("dummy-focus") || activeElem.classList.contains("dummy")) {
                return true;
            }
            if (keyutil.isInputEvent(e)) {
                return false;
            }
            return true;
        }
    }
    return true;
}

let lastHandledEvent: KeyboardEvent | null = null;

/** Focus is somewhere the user types. Not the terminal: its hidden textarea
 *  is focus plumbing, and the terminal has its own context (terminalFocus). */
export function isTypingFocus(el: Element | null = document.activeElement): boolean {
    if (!(el instanceof HTMLElement)) return false;
    if (el.classList.contains("xterm-helper-textarea")) return false;
    if (el.classList.contains("dummy-focus") || el.classList.contains("dummy")) return false;
    return isEditableTarget(el);
}

/** The focused field holds text (an empty one has nothing for a word-or-line key to move or select). */
function fieldHasText(el: Element | null): boolean {
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) return el.value.length > 0;
    return (el?.textContent ?? "").length > 0;
}

/** Focus is in a terminal (its hidden textarea, or anywhere inside xterm). */
function isTerminalFocus(el: Element | null = document.activeElement): boolean {
    return el instanceof HTMLElement && (el.classList.contains("xterm-helper-textarea") || el.closest(".xterm") != null);
}

/** The pane the person is working in: the pinned pane's, else the showing tab's. */
function workedBlockId(): string | undefined {
    return pinnedBlockInFocus() ?? getLayoutModelForStaticTab()?.focusedNode?.()?.data?.blockId;
}

function focusedViewType(): string {
    const blockId = workedBlockId();
    return (blockId && getBlockComponentModel(keysBlockOf(blockId))?.viewModel?.viewType) || "";
}

setKeyContextProvider(() => currentKeyContext());

/** Where focus is, for the shortcut table's `when` clauses. */
function currentKeyContext(): KeyContext {
    const el = document.activeElement;
    const viewType = focusedViewType();
    const textInputFocus = isTypingFocus(el);
    const terminalFocus = isTerminalFocus(el);
    const jump = agentMessageJumpFlags({ viewType, active: el, terminalFocus, textInputFocus });
    return {
        textInputFocus,
        textInputFilled: textInputFocus && fieldHasText(el),
        terminalFocus,
        viewType,
        docTabsHost: DOC_TAB_HOSTS.includes(viewType),
        agentMessageUp: jump.up,
        agentMessageDown: jump.down,
    };
}

function keyEventLike(muxEvent: MuxKeyboardEvent): KeyEventLike {
    const native = (muxEvent as { nativeEvent?: KeyboardEvent }).nativeEvent;
    return {
        key: muxEvent.key,
        code: muxEvent.code,
        ctrlKey: !!muxEvent.control,
        shiftKey: !!muxEvent.shift,
        altKey: !!muxEvent.alt,
        metaKey: !!muxEvent.meta,
        getModifierState: native?.getModifierState?.bind(native),
    };
}

/** The table binding a key press resolves to in `ctx`, without running it. */
export function resolveKeyEvent(muxEvent: MuxKeyboardEvent, ctx: KeyContext): ResolvedBinding | null {
    return resolveKey(keyEventLike(muxEvent), ctx, keyPlatform());
}

/** Runs a command's key handler; false when it didn't apply. */
function runKeyCommand(command: string, muxEvent: MuxKeyboardEvent): boolean {
    const handler = keyCommands.get(command);
    if (handler) return handler(muxEvent) === true;
    return commandRegistry.run(command);
}

export function appHandleKeyDown(muxEvent: MuxKeyboardEvent): boolean {
    if (globalKeybindingsDisabled) {
        return false;
    }
    const nativeEvent = (muxEvent as any).nativeEvent;
    // A pane or the code editor already handled this key (it called
    // preventDefault). Solid's delegated onKeyDown and this handler both
    // listen on `document`, so a pane's stopPropagation can't stop us; this
    // check is what keeps one key press from also running a global shortcut.
    if (nativeEvent?.defaultPrevented) {
        return false;
    }
    // IME composition owns its keys: a shortcut must not run while text is being composed.
    if (nativeEvent?.isComposing || nativeEvent?.keyCode === 229) {
        return false;
    }
    if (lastHandledEvent != null && nativeEvent != null && lastHandledEvent === nativeEvent) {
        return false;
    }
    lastHandledEvent = nativeEvent;
    const ctx = currentKeyContext();
    const platform = keyPlatform();
    const ev = keyEventLike(muxEvent);
    if (activeChord) {
        // Pressing a modifier on its own (Shift, to type a second step like
        // Shift+↑) isn't the second key: leave the chord waiting.
        if (MODIFIER_KEYS.has(ev.key)) return false;
        // The second key of a chord: run its binding, or consume the key.
        const leader = activeChord;
        resetChord();
        const second = resolveKey(ev, ctx, platform, leader);
        if (second) {
            noteResolved(second.row.command, "global");
            runKeyCommand(second.row.command, muxEvent);
        }
        return true;
    }
    const resolved = resolveKey(ev, ctx, platform);
    if (resolved && !resolved.chordStart) noteResolved(resolved.row.command, "global");
    if (resolved?.chordStart) {
        setActiveChord(chordLeaderOf(ev, platform));
        return true;
    }
    if (resolved && runKeyCommand(resolved.row.command, muxEvent)) {
        return true;
    }
    const blockId = workedBlockId();
    if (blockId != null && shouldDispatchToBlock(muxEvent)) {
        const bcm = getBlockComponentModel(blockId);
        const viewModel = bcm?.viewModel;
        if (viewModel?.keyDownHandler) {
            const handledByBlock = viewModel.keyDownHandler(muxEvent);
            if (handledByBlock) {
                return true;
            }
        }
    }
    return false;
}

/** Runs the app shortcuts the host forwards out of a focused browser pane,
 *  whose keys never reach this document (crates/cef `forward_app_shortcut`,
 *  keys from keybindings/host-keys.json). */
export function registerHostShortcuts() {
    void getApi().listen<{ block_id: string; command: string; key?: string }>("app-shortcut", (payload) => {
        // Same rule as a key pressed in the app (the command palette turns
        // global shortcuts off while it's open).
        if (globalKeybindingsDisabled) return;
        // The host knows only the default keys: run what this key does in the
        // effective table, so the user's unbinds and remaps apply here too.
        const command = payload.key ? commandForKey(payload.key, keyPlatform()) : payload.command;
        if (!command) return;
        personActedInPage();
        // The browser pane holds OS keyboard focus; take it back first, or a
        // command that opens something to type in (the palette) shows while
        // the keys still go to the page. DOM focus alone doesn't move it.
        const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
        void getApi()
            .reclaimWindowFocus(label)
            .catch(() => {})
            .finally(() => runKeyCommand(command, { repeat: false } as MuxKeyboardEvent));
    });
}

/** Shows the numbered pane overlay while Ctrl+Shift is held (after a short
 *  delay, so a quick Ctrl+Shift+key chord doesn't flash it). It used to wait
 *  for a `control-shift-state-update` event from the host that nothing ever
 *  sent, so the overlay never appeared. */
export function registerControlShiftTracking() {
    const update = (e: KeyboardEvent) => {
        if (e.ctrlKey && e.shiftKey && !e.altKey && !e.metaKey) {
            if (!simpleControlShift()) setControlShift();
        } else if (simpleControlShift()) {
            unsetControlShift();
        }
    };
    document.addEventListener("keydown", update, true);
    document.addEventListener("keyup", update, true);
    window.addEventListener("blur", () => unsetControlShift());
}

/** A chord's second key goes to the chord, not to whatever has focus: while a
 *  chord waits, the next key is resolved in the capture phase, before a pane
 *  (the Files list's Shift+↑, an editor's arrows) can take it. */
export function registerChordCapture() {
    document.addEventListener(
        "keydown",
        (e: KeyboardEvent) => {
            if (!activeChord || MODIFIER_KEYS.has(e.key)) return;
            if (appHandleKeyDown(keyutil.adaptFromReactOrNativeKeyEvent(e))) {
                e.preventDefault();
                e.stopPropagation();
            }
        },
        true
    );
}

/** A key event for running a command without a key press (RunCommand). */
const NO_KEY: MuxKeyboardEvent = { type: "keydown", key: "", code: "", repeat: false };

/**
 * Focuses a pane for MuxAPI, as a click would: layout focus and the
 * caret. `blockId` may be any pane in this window, in any tab, or one of a
 * pane's tabs: the window switches to that tab, the pane shows that tab, and
 * a minimized or hidden pane is brought back (revealBlock; the kinks
 * plan's D1, A2). It never reaches another window. False when it could not be
 * shown: no tab of this window holds `blockId`, or it did not come to the
 * front (`focusPaneResult` says which).
 */
export async function focusPaneForApi(blockId: string): Promise<boolean> {
    return (await focusPaneResult(blockId)).ok;
}

/** `focusPaneForApi`, with why it failed. */
function focusPaneResult(blockId: string): Promise<SelectionResult> {
    return revealBlock(blockId, { source: "api", localOnly: true });
}

/** What a PressKeys caller is told when `target` could not be focused. */
function focusRefusal(target: string, result: SelectionResult & { ok: false }): string {
    if (result.reason === "not-found" || result.reason === "gone") return `pane ${target} is not in this window`;
    if (result.reason === "superseded") return `pane ${target} was not focused: another pane was chosen meanwhile`;
    return `pane ${target} did not come to the front (${result.reason}${result.detail ? `: ${result.detail}` : ""})`;
}

/** Whether the caret is in `blockId`'s pane: in any element of that block, since a pane tab's content sits in its own block. */
export function caretInBlock(blockId: string): boolean {
    const caret = document.activeElement;
    if (!caret) return false;
    return [...document.querySelectorAll("[data-blockid]")].some((el) => el.getAttribute("data-blockid") === blockId && el.contains(caret));
}

/** Resolves once the caret is in `blockId`, or false after `ms`: focus can land a few frames late (giveBlockFocus retries). */
async function caretArrives(blockId: string, ms = 500): Promise<boolean> {
    for (const until = Date.now() + ms; ; ) {
        if (caretInBlock(blockId)) return true;
        if (Date.now() >= until) return false;
        await new Promise((r) => setTimeout(r, 16));
    }
}

/**
 * Publishes the shortcut table to the host as `window.__agentmux_shortcuts`,
 * for MuxAPI's ListShortcuts, RunCommand and PressKeys
 * (keybindings/app-api.ts). The host reaches it only in the window that
 * holds the calling agent's pane.
 */
/** Why a command or key is held back while a prompt for the person is on screen, and what the agent does instead. */
export const OPERATOR_PROMPT_OPEN =
    "a prompt addressed to the person is open here (an answer, an approval or a grant): only they can answer it, so ask them; keys and commands are held back from this pane until it is closed";

/** Why a key is held back while the keyboard is in a control of the person's own (the start screen's box). */
export const PERSONS_OWN_KEYS =
    "the keyboard is in something only the person may use: name your own pane as the target, or ask them";

/** Whether a key pressed now would land in such a control: marked operator-only, and no prompt over the panes. */
const caretInPersonsControl = (): boolean => !!document.activeElement?.closest("[data-operator-only][data-operator-item]");

/**
 * An approval or grant addressed to the person is showing (`Modal` `operatorOnly`, a request marked `operatorOnly`)
 * in pane `blockId`, or over the window or a tab, which cover every pane. One open in another pane is no reason to
 * hold this pane's commands back. With no pane given, any prompt counts. An element marked `data-operator-item` as well
 * is the person's own control (the status bar's Vault badge and its list), not a prompt over the panes: agents still
 * cannot read or click it, but it holds nothing back.
 */
export function operatorPromptOpen(blockId?: string | null): boolean {
    for (const el of document.querySelectorAll("[data-operator-only]:not([data-operator-item])")) {
        const host = el.closest("[data-blockid]");
        if (!host || !blockId || host.getAttribute("data-blockid") === blockId) return true;
    }
    return false;
}

/** Escape stays open to the shortcut API, which closes what is open, except where it would answer for the person. */
const CANCEL_COMMAND = "app:escape";
const isCancelKey = (keys: string): boolean => keys.trim().toLowerCase() === "escape";

/**
 * Whether Escape would answer a prompt for the person instead of only closing something: focus is inside a prompt marked
 * `data-operator-only`, or a card marked `data-operator-answers` (a question or a permission, whose Escape declines it)
 * is open in pane `blockId` (any pane when none is given).
 */
export function escapeWouldAnswer(blockId?: string | null): boolean {
    if (document.activeElement?.closest("[data-operator-only]:not([data-operator-item])")) return true;
    for (const el of document.querySelectorAll("[data-operator-answers]")) {
        const host = el.closest("[data-blockid]");
        if (!host || !blockId || host.getAttribute("data-blockid") === blockId) return true;
    }
    return false;
}

export function installShortcutApi() {
    const focusedBlockId = (): string | null => getLayoutModelForStaticTab().focusedNode?.()?.data?.blockId ?? null;
    const deps = () => ({
        platform: keyPlatform(),
        focusedBlockId,
        focusBlock: focusPaneForApi,
        runGlobal: (command: string): boolean => asAgentsCommand(() => runKeyCommand(command, NO_KEY)),
    });
    (window as unknown as { __agentmux_shortcuts: unknown }).__agentmux_shortcuts = {
        list: () => listShortcuts(keyPlatform()),
        run: (command: string, target?: string): RunResult | Promise<RunResult> => {
            const heldBack = () => {
                const inPane = target || focusedBlockId();
                const open = command === CANCEL_COMMAND ? escapeWouldAnswer(inPane) : operatorPromptOpen(inPane);
                return open ? OPERATOR_PROMPT_OPEN : undefined;
            };
            const held = heldBack();
            return held ? { ran: false, reason: held } : runCommand(command, target || undefined, { ...deps(), heldBack: () => heldBack() ?? guardRefusal(command) });
        },
        // PressKeys: what to send, after focusing `target`. The host then
        // sends the events and reads `last()`.
        plan: async (keys: string, target?: string): Promise<KeyPressPlan | { reason: string }> => {
            const heldBack = () => {
                const inPane = target ?? focusedBlockId();
                return isCancelKey(keys) ? escapeWouldAnswer(inPane) : operatorPromptOpen(inPane);
            };
            if (heldBack()) return { reason: OPERATOR_PROMPT_OPEN };
            if (target) {
                const focused = await focusPaneResult(target);
                if (isFailure(focused)) return { reason: focusRefusal(target, focused) };
            }
            // A key goes where the caret is: refuse rather than press it into another pane.
            if (target && !(await caretArrives(target))) return { reason: `pane ${target} didn't take keyboard focus` };
            const plan = planKeyPress(keys, keyPlatform());
            // The pane's own guard (the terminal's paste guard) sees the key too.
            const refused = "commands" in plan ? await paneRefusal(target ?? focusedBlockId(), plan.commands) : undefined;
            if (refused) return { reason: refused };
            const guarded = "commands" in plan ? plan.commands.map(guardRefusal).find(Boolean) : undefined;
            if (guarded) return { reason: guarded };
            // Looked at last, once any target has the caret.
            if (caretInPersonsControl()) return { reason: PERSONS_OWN_KEYS };
            // Asked again after the waits above: a prompt can have opened during them, and the keys are sent next.
            return heldBack() ? { reason: OPERATOR_PROMPT_OPEN } : plan;
        },
        // SetShortcut and ResetShortcuts: an agent's change to the person's keys, which they are told of and can undo.
        // The store that writes and tells the person loads when an agent first asks, not with every key handler.
        set: async (req: AgentSetRequest, agent: string): Promise<AgentEditResult | { changed: false; reason: string }> =>
            operatorPromptOpen(focusedBlockId()) ? { changed: false, reason: OPERATOR_PROMPT_OPEN } : (await import("@/app/store/keybinding-agent-edit")).agentSetShortcut(req, agent),
        reset: async (req: AgentResetRequest, agent: string): Promise<AgentEditResult | { changed: false; reason: string }> =>
            operatorPromptOpen(focusedBlockId()) ? { changed: false, reason: OPERATOR_PROMPT_OPEN } : (await import("@/app/store/keybinding-agent-edit")).agentResetShortcuts(req, agent),
        focus: (blockId: string): Promise<boolean> => focusPaneForApi(blockId),
        focused: focusedBlockId,
        last: () => lastResolvedCommand(),
    };
}
