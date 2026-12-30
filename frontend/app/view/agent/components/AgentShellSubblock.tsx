// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentShellSubblock — Phase 0 spike.
 *
 * Mounts a real xterm.js + PTY terminal (Model A: a headless `term`
 * sub-block parented to the agent block) inside the composer details
 * drawer. The sub-block id is persisted on the agent block's meta
 * (`term:shellsubblockid`) so it's created once per pane and reused
 * across drawer open/close — only the xterm renderer is
 * mounted/disposed here (drawer close); the PTY itself is only killed
 * when the pane closes (see agent-view.tsx's pane-level onCleanup,
 * which calls DeleteSubBlockCommand).
 */

import { registerContextMenuRegion } from "@/app/block/context-menu-region";
import { BrainSpinner } from "@/app/element/BrainSpinner";
import { t } from "@/app/i18n/i18n";
import { scaledMs, shouldReduceMotion } from "@/app/motion/motion";
import { DURATION_BASE_MS } from "@/app/motion/tokens";
import { getSettingsPrefixAtom, staticTabId, MOS } from "@/app/store/global";
import { resolveTermScrollback } from "@/app/view/term/termscrollback";
import { resolveTermScrollSensitivity } from "@/app/view/term/termscrollsensitivity";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { BlockService } from "@/app/store/services";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { pushNotification } from "@/app/store/flash-notifications";
import { BlockInputSender } from "@/app/view/term/block-input-sender";
import { TermWrap } from "@/app/view/term/termwrap";
import { registerShellDrawer, shellScreen } from "../flows/shell-sign-in";
import { readText as clipboardReadText, writeText as clipboardWriteText } from "@/util/clipboard";
import { handleShellDrawerKeydown } from "./shell-drawer-keys";
import { buildShellDrawerClipboardItems, type ShellDrawerMenuDeps } from "./shell-drawer-menu";
import { createEffect, createMemo, createSignal, onCleanup, onMount, Show, untrack, type Accessor, type JSX, type Setter } from "solid-js";
import { readZoom } from "@/app/store/zoom-factor";
import { usePaneZoomWheel } from "@/app/store/zoom";
import { Tag } from "@/app/element/ui";
import type { BlockControllerRuntimeStatus } from "@/types/rpc/BlockControllerRuntimeStatus";
import type { SignalAtom } from "@/util/util";
import { deferWhileSizesHeld } from "@/app/platform/pane-size-hold";

// The overlay's `.is-fading` transition (_composer-strip.scss) is `--duration-base`
// scaled by the Animations setting; the unmount timer reads the same scaled value.
const shellLoadingSpinnerFadeMs = () => scaledMs(DURATION_BASE_MS);

interface AgentShellSubblockProps {
    parentBlockId: string;
    cwd: string;
    existingSubBlockId: string | undefined;
    onSubBlockCreated: (subBlockId: string) => void;
    /**
     * Fired once the terminal has finished `init()`, handing the parent a
     * closure that writes pre-formatted (already ANSI-colored, no trailing
     * newline) text directly into the terminal's local render buffer via
     * `Terminal.write`. This never touches the PTY (that's
     * `sendDataHandler`/`blockinput` above, a separate path), so writes here
     * can't be interpreted as shell input. Used to redirect the agent pane's
     * activity-log lines into the shell instead of a separate log panel —
     * see agent-view.tsx's `log` wrapper.
     *
     * Unlike a terminal with exactly one writer (no PTY, no live stream),
     * THIS `Terminal` instance also has a second, independent writer: TermWrap's own `doTerminalWrite`, driven
     * by live PTY output arriving over the WS file-subject. `Terminal.write`
     * is safe to call from multiple sites — xterm.js internally queues and
     * processes writes strictly in call order (single `_innerWrite` in
     * flight at a time), so two overlapping calls never interleave at the
     * byte/escape-sequence level. But nothing coordinates *placement*: a log
     * line can still be queued in between two chunks of live PTY output,
     * landing mid-line (e.g. inside a user's in-progress prompt, or a TUI's
     * in-place redraw) — the closure below forces a leading `\r\n` so the
     * log line always starts its own fresh line regardless of where the
     * cursor happened to be. It intentionally calls `terminal.write`
     * directly rather than routing through TermWrap's `doTerminalWrite`:
     * that helper advances `ptyOffset`/`dataBytesProcessed`, which must only
     * ever track bytes that actually came from the "term" PTY file — this
     * synthetic text isn't part of that file, and inflating those counters
     * would desync the reconnect-offset accounting in
     * SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23.md.
     */
    onTermReady?: (write: (text: string) => void) => void;
    /** Fired on unmount (drawer close) — pairs with `onTermReady` so the
     *  parent can drop its write closure rather than risk calling `.write`
     *  on a disposed `Terminal` (`TermWrap.dispose()` doesn't null it out). */
    onTermDispose?: () => void;
    /**
     * Fired when this shell's PROCESS ended cleanly — the human typed `exit`
     * (SPEC_AGENT_PANE_SHELL_EXIT_COLLAPSES_DRAWER_2026_09_15.md). Distinct
     * from `onTermDispose`, which also fires on ordinary unmount (drawer
     * close, pane dispose) and so cannot carry "the process ended" without
     * becoming ambiguous.
     *
     * Clean exits only (exit code 0), per that spec's §5 open question: a
     * crash or a backend restart produces the same `STATUS_DONE`, and
     * collapsing the drawer there would hide the very output the human needs
     * to read. A non-zero exit leaves the drawer open with its scrollback
     * intact.
     */
    onShellExited?: () => void;
}

const BASE_FONT_SIZE = 13;

/**
 * Waits for an already-in-flight MOS fetch for `oref` to settle (succeed or
 * fail), WITHOUT triggering a new one — see `attachShell` for why a
 * second fetch must be avoided (reagentx P1 on #2522: `subBlockAtom`'s
 * `createMemo` already eagerly fetches this exact oref at component
 * construction). `getMuxObjectLoadingAtom` returns `null` while loading and
 * `false` once settled (regardless of whether the value ended up populated
 * or null) — see its doc comment in mos.ts. Bounded by `timeoutMs` since a
 * genuine network failure can leave the loading atom stuck at "loading"
 * forever (mos.ts's own comment on GetObject rejections other than a
 * definitive "not found").
 */
async function waitForMuxObjectSettled(oref: string, timeoutMs = 2000): Promise<void> {
    const loadingAtom = MOS.getMuxObjectLoadingAtom(oref);
    const start = Date.now();
    while (loadingAtom() === null) {
        if (Date.now() - start >= timeoutMs) return;
        await new Promise<void>((resolve) => setTimeout(resolve, 16));
    }
}

/** What the shell's component and the functions that serve it share. */
interface ShellState {
    props: AgentShellSubblockProps;
    containerRef: HTMLDivElement | undefined;
    termWrap: TermWrap | undefined;
    resizeObserver: ResizeObserver | undefined;
    disposed: boolean;
    // Bumped at the start of every `attachShell` call — an in-flight call
    // whose own generation no longer matches this by the time one of its
    // `await`s resolves knows a NEWER attach has since started (another
    // externally-driven repoint arriving before this one finished) and
    // must abandon itself rather than commit `termWrap`/`resizeObserver`
    // out from under the newer, correct attachment (ReAgent P1 on #3257).
    attachGeneration: number;
    // How this shell's process ended, if we have been told at all — set from
    // the `controllerstatus` subscription below (live OR replayed). `undefined`
    // means "no exit observed", which is NOT the same as "exited cleanly" and
    // must never be treated as permission to delete anything.
    //
    // Tagged with the id it was observed FOR, not just a bare value: this
    // component can now re-attach to a DIFFERENT sub-block mid-mount
    // (ReAgent P1 on #3257), and attachShell's resync-failure catch block
    // below reads this for whatever id JUST failed to resync — a bare
    // value would let a stale exit code from a PREVIOUS sub-block leak
    // into that decision (round 3 of the same review), misattributing it
    // or, worse, deleting a crashed block's only diagnostic record based
    // on an unrelated block's clean exit. Tagging lets the reader verify
    // relevance itself, which is more robust than trying to reset a bare
    // value at exactly the right moment — the ordering between this
    // effect (which can fire a replay synchronously within the SAME
    // initial mount, before attachShell ever runs) and attachShell itself
    // is not something call sites should have to reason about.
    lastObservedExit: { id: string; code: number } | undefined;
    lastSeenExternalId: string | undefined;
    spinnerFadeTimeout: ReturnType<typeof setTimeout> | null;
    subBlockId: Accessor<string | undefined>;
    setSubBlockId: Setter<string | undefined>;
    error: Accessor<string | null>;
    setError: Setter<string | null>;
    zoomSeeded: Accessor<boolean>;
    setZoomSeeded: Setter<boolean>;
    wrapLoaded: Accessor<boolean>;
    setWrapLoaded: Setter<boolean>;
    agentLocked: Accessor<boolean>;
    termFontSize: Accessor<number>;
    termScrollback: Accessor<number>;
    termScrollSensitivity: Accessor<number>;
    spinnerMounted: Accessor<boolean>;
    setSpinnerMounted: Setter<boolean>;
    spinnerFading: Accessor<boolean>;
    setSpinnerFading: Setter<boolean>;
    menuDeps: ShellDrawerMenuDeps;
}

type SubBlockAtom = Accessor<SignalAtom<Block> | null>;

function createShellState(props: AgentShellSubblockProps): ShellState {
    // Clipboard actions shared by the right-click menu and Ctrl+Shift+V/C.
    // Reads `termWrap` lazily so it follows a re-attach. `agentLocked` is a
    // const declared further down; it is only called at click/keypress time,
    // long after construction.
    const menuDeps: ShellDrawerMenuDeps = {
        getTerminal: () => state.termWrap?.terminal,
        isAgentLocked: () => agentLocked(),
        readClipboard: clipboardReadText,
        writeClipboard: clipboardWriteText,
        notify: pushNotification,
    };

    const [subBlockId, setSubBlockId] = createSignal<string | undefined>(props.existingSubBlockId);
    const [error, setError] = createSignal<string | null>(null);
    // True once we've resolved (or determined we don't need) the persisted
    // term:zoom for this sub-block, and are safe to construct TermWrap with
    // the FINAL font size — see SPEC_AGENT_SHELL_ZOOM_SEED_RACE_2026-08-10.md.
    // Gates both terminal construction and the loading overlay below.
    const [zoomSeeded, setZoomSeeded] = createSignal(false);
    // True once TermWrap.init() has resolved. A reactive replacement for
    // reading termWrap.loaded (a plain class field) directly inside
    // createEffect below — the plain field doesn't subscribe the effect to
    // its later transition, so a font-size correction landing in the narrow
    // window between TermWrap construction and init() resolving could
    // previously be silently dropped forever (same spec, §2.2.6).
    const [wrapLoaded, setWrapLoaded] = createSignal(false);

    // Reactive accessor for the sub-block's OWN meta — the same mux-object
    // atom mechanism TermViewModel's meta comes through (pane-tab-host.tsx's
    // `makePaneTabHostContext`, read by termViewModel.ts's `termZoomAtom`),
    // just targeting this sub-block's id instead of a top-level Terminal pane's.
    // This is what makes zoom a property of the terminal, not the agent pane.
    const subBlockAtom = createMemo(() => {
        const id = subBlockId();
        return id ? MOS.getMuxObjectAtom<Block>(`block:${id}`) : null;
    });

    const termZoom = createMemo(() => readZoom(subBlockAtom()?.()?.meta));

    const agentLocked = createAgentLocked(subBlockAtom);
    const { termFontSize, termScrollback, termScrollSensitivity } = createTermOptions(subBlockAtom, termZoom);

    // Loading-brain overlay, mirroring browser-view.tsx's pattern
    // (SPEC_AGENT_SHELL_ZOOM_SEED_RACE_2026-08-10.md) — masks the drawer
    // from mount until the zoom seed fetch resolves and the terminal is
    // constructed with its FINAL font size, so nothing ever paints at the
    // wrong size in the first place. `zoomSeeded()` is the source of truth;
    // these two signals exist only to hold BrainSpinner mounted for the CSS
    // fade-out duration after seeding finishes (its own contract: caller
    // owns unmounting after the transition ends).
    const [spinnerMounted, setSpinnerMounted] = createSignal(true);
    const [spinnerFading, setSpinnerFading] = createSignal(false);

    const state: ShellState = {
        props,
        containerRef: undefined,
        termWrap: undefined,
        resizeObserver: undefined,
        disposed: false,
        attachGeneration: 0,
        lastObservedExit: undefined,
        lastSeenExternalId: props.existingSubBlockId,
        spinnerFadeTimeout: null,
        subBlockId,
        setSubBlockId,
        error,
        setError,
        zoomSeeded,
        setZoomSeeded,
        wrapLoaded,
        setWrapLoaded,
        agentLocked,
        termFontSize,
        termScrollback,
        termScrollSensitivity,
        spinnerMounted,
        setSpinnerMounted,
        spinnerFading,
        setSpinnerFading,
        menuDeps,
    };
    return state;
}

function createAgentLocked(subBlockAtom: SubBlockAtom): Accessor<boolean> {
    // Agent-lock gating (SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md):
    // while an agent is actively driving THIS shell via PtyShellInput/
    // PtyShellResize, the human's own keystrokes are dropped instead of
    // forwarded — the two typing into the same PTY at once would interleave
    // into garbage. `term:agentlockuntil` is an absolute expiry timestamp
    // (epoch ms) the backend stamps on every successful agent write; gating
    // on it here needs no server push to UN-lock — a quiet agent just lets
    // the timestamp lapse, and `nowTick` (below) re-evaluates this memo on
    // its own schedule so the UI actually notices the moment it does.
    // Deliberately a lease, not an explicit lock/unlock the agent could
    // fail to release (crash, error) — see the backend const's own doc
    // comment (`AGENT_LOCK_WINDOW_MS`) for why.
    const [nowTick, setNowTick] = createSignal(Date.now());
    const tickInterval = setInterval(() => setNowTick(Date.now()), 500);
    onCleanup(() => clearInterval(tickInterval));

    const agentLockedUntil = createMemo(() => {
        const v = subBlockAtom()?.()?.meta?.["term:agentlockuntil"];
        return typeof v === "number" ? v : 0;
    });
    const agentLocked = createMemo(() => agentLockedUntil() > nowTick());
    return agentLocked;
}

function createTermOptions(subBlockAtom: SubBlockAtom, termZoom: Accessor<number>) {
    // No pane-zoom compensation: this component renders OUTSIDE `.agent-view-zoomed`,
    // so it is not scaled by the per-pane `zoom` and has nothing to cancel. The old
    // `/ paneZoom` divisor cancelled the NUMBER but not the GEOMETRY — the element was
    // still CSS-scaled, so an integer font size here became a fractional cell size on
    // screen, clipping the top row and displacing the link layer.
    // See SPEC_AGENT_SHELL_DRAWER_ZOOM_COORDINATE_SPACE_2026_09_20.md.
    const termFontSize = createMemo(() => {
        return Math.max(4, Math.min(64, Math.round(BASE_FONT_SIZE * termZoom())));
    });

    // The drawer used to hardcode `scrollback: 2000`, ignoring `term:scrollback`
    // entirely — so raising the setting deepened terminal panes but not this
    // shell, and a long session silently lost the top of its own history.
    // Resolved through the same helper term.tsx uses so the two can't drift.
    // Passes the sub-block's OWN meta as the second argument, exactly as
    // term.tsx does with `blockData()?.meta` — otherwise a per-block
    // `term:scrollback` override is silently ignored here while working on a
    // terminal pane, which would defeat the point of sharing one resolver. The
    // drawer already honours a per-block override for `term:zoom` off this same
    // atom (see `termZoom` above), so the two keys now behave consistently.
    const termSettingsAtom = getSettingsPrefixAtom("term");
    const termScrollback = createMemo(() => resolveTermScrollback(termSettingsAtom(), subBlockAtom()?.()?.meta));

    // term:scrollsensitivity has no per-block override (unlike scrollback
    // above) — same global-only design as term.tsx's own use of this
    // resolver (termscrollsensitivity.ts's header comment), so only the
    // settings bag is read, no sub-block meta.
    const termScrollSensitivity = createMemo(() =>
        resolveTermScrollSensitivity(termSettingsAtom()["term:scrollsensitivity"])
    );
    return { termFontSize, termScrollback, termScrollSensitivity };
}

export const AgentShellSubblock = (props: AgentShellSubblockProps): JSX.Element => {
    const s = createShellState(props);
    watchShellExit(s);
    watchLiveFont(s);
    watchLiveScroll(s);
    watchSpinnerFade(s);

    // Ctrl+scroll zooms THIS shell, by its own sub-block's `term:zoom`. The window's
    // handler would find no `data-blockid` on this headless sub-block and zoom the
    // whole agent pane instead.
    usePaneZoomWheel(() => s.containerRef, s.subBlockId, BASE_FONT_SIZE);

    onMount(() => {
        registerShellMenu(s);
        registerForSignIn(s);
        void attachShell(s, s.subBlockId());
    });

    watchExternalSubBlockId(s);
    watchPageReconnect(s);

    onCleanup(() => {
        s.disposed = true;
        s.termWrap?.dispose();
        s.resizeObserver?.disconnect();
        s.props.onTermDispose?.();
    });

    return (
        <div class="agent-shell-subblock" ref={(el) => (s.containerRef = el)}>
            {s.error() && <div class="agent-shell-subblock-error">{t("agentShellSubblock.failed", { error: String(s.error()) })}</div>}
            <Show when={s.spinnerMounted()}>
                <div class="agent-shell-loading-overlay" classList={{ "is-fading": s.spinnerFading() }}>
                    <BrainSpinner />
                </div>
            </Show>
            <Show when={s.agentLocked()}>
                <Tag tone="warn" size="xs" class="agent-shell-agentlock-badge">
                    {t("agentShellSubblock.agentLock")}
                </Tag>
            </Show>
        </div>
    );
};

// Process-exit detection (SPEC_AGENT_PANE_SHELL_EXIT_COLLAPSES_DRAWER_2026_09_15.md).
//
// Subscribes to `controllerstatus` for THIS SUB-BLOCK's id — not the
// parent agent block's, which agent-view.tsx separately subscribes to for
// turn tracking. Without this the drawer never learns its shell died: it
// keeps rendering a dead terminal that silently accepts no input, and the
// human who just typed `exit` has to close the drawer by hand.
//
// Backend close-on-exit cannot do this job. It is deliberately scoped to
// top-level panes (`!is_sub_block`, shell/lifecycle.rs) because its close
// action deletes the block and prunes the tab layout — for a drawer shell
// that leaves the parent's `term:shellsubblockid` dangling and the
// attach-or-create path respawns a replacement, which is the respawn loop
// SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md §11 fixed. So the collapse is
// driven here, from the event the backend already publishes.
//
// Fires at most once per mount: `STATUS_DONE` can be published more than
// once for one block (a status re-publish, a resync), and the parent's
// handler tears down real state — deleting a sub-block twice races the
// second delete against a fresh shell the human may have opened since.
//
// Subscribed from an effect, not `onMount`: a freshly created shell has
// no id at mount (`attachShell` assigns it), so a one-shot mount
// subscription would bind to an empty scope and never fire — the common
// case of opening the drawer for the first time. The effect re-subscribes
// when the id arrives, and its `onCleanup` unsubscribes the previous one.
function watchShellExit(s: ShellState): void {
    createEffect(() => {
        const id = s.subBlockId();
        if (!id) return;
        const handle = createExitHandler(s, id);
        let heard = false; // an event has landed, so an answer asked for is older than it
        let over = false;
        const onStatus = (data: BlockControllerRuntimeStatus) => {
            heard = true;
            handle(data);
        };
        const unsub = onMuxEvent(WpsEvent.ControllerStatus, onStatus, MOS.makeORef("block", id));
        // The saved status is replayed only on a connection's first subscribe to a shell. A drawer closed and opened
        // again hears no "running", and would take the next exit for an old one: ask for it. Only "running" is taken
        // from the answer: an exit recorded from it lets a failed reattach delete the block and its output.
        // Untracked: the call reads the active tab, and a tab switch must not start this watch over.
        untrack(() => BlockService.GetControllerStatus(id))
            .then((status) => {
                if (status?.shellprocstatus === "running" && !heard && !over) handle(status);
            })
            .catch(() => {}); // a failed request: live events still apply
        onCleanup(() => {
            over = true;
            unsub();
        });
    });
}

function createExitHandler(s: ShellState, id: string): (data: BlockControllerRuntimeStatus) => void {
    // Per-subscription, not per-mount: a fresh shell created after this
    // one exits gets its own scope, and must arm independently.
    let sawRunning = false;
    let exitNotified = false;
    return (data) => {
        if (data.shellprocstatus === "running") {
            sawRunning = true;
            return;
        }
        if (data.shellprocstatus !== "done") return;
        // Record HOW it ended before deciding whether to act on it.
        // The attach path below consults this to tell an exit it may
        // safely clean up (clean) from one whose scrollback is the
        // only record of what went wrong (crash) — see its own
        // comment. Set for replayed exits too, which is the whole
        // point: a crash that happened while the drawer was closed is
        // knowable ONLY from the replay.
        s.lastObservedExit = {
            id,
            code: typeof data.shellprocexitcode === "number" ? data.shellprocexitcode : 0,
        };
        // ONLY act on an exit we watched happen.
        //
        // ReAgent P0 on PR #3253: `controllerstatus` is published with
        // `persist: 1` precisely so a subscriber is replayed the
        // CURRENT status on first subscribe to a scope
        // (blockcontroller/mod.rs, mps.rs's `replay_to_route`). So a
        // shell that exited while the drawer was closed — an agent
        // finishing work in the shared shell, the supported case in
        // §3.3 of this feature's spec — delivers its old `done`
        // synchronously the moment this effect subscribes. Acting on
        // it would collapse the drawer the human just opened *to read
        // that output*, and the teardown deletes the sub-block, taking
        // its persisted `term` file with it. Not hidden — gone.
        //
        // A replayed exit is distinguishable from a live one by what
        // came before it: a live exit is always preceded by the
        // `running` status this shell published while it was alive
        // (replayed too, for a shell that IS alive). No `running`
        // means the shell was already over before we got here, which
        // is the attach path's problem — it resyncs with `norespawn`
        // and falls through to creating a genuinely fresh shell.
        if (!sawRunning) return;
        // `shellprocexitcode` is `#[serde(default)]` on the wire, so a
        // clean exit can arrive as 0 or be omitted entirely — both
        // mean "exited 0". Anything else is a crash/failure and keeps
        // the drawer open so its output stays readable.
        const code = typeof data.shellprocexitcode === "number" ? data.shellprocexitcode : 0;
        if (code !== 0) return;
        if (exitNotified) return;
        exitNotified = true;
        s.props.onShellExited?.();
    };
}

// Apply zoom-driven font-size changes to the live terminal in place —
// mirrors `TerminalView`'s font effect in term.tsx. Only for LIVE updates
// (Ctrl+Wheel while the shell is already open, or a meta push from
// elsewhere); the initial mount's font size is seeded correctly before TermWrap is even
// constructed (see `attachShell`), so this effect's first
// real-work firing is normally a no-op re-application of the same value.
function watchLiveFont(s: ShellState): void {
    createEffect(() => {
        const fs = s.termFontSize();
        // Read unconditionally (not inside the `if`) so SolidJS subscribes
        // to this signal on the effect's very first run, when termWrap is
        // still undefined and `termWrap?.terminal && ...` would otherwise
        // short-circuit before wrapLoaded() is ever read — which silently
        // drops the subscription and reintroduces the exact bug this signal
        // was added to fix (reagentx P2 on #2522: setWrapLoaded(true) later
        // wouldn't re-trigger this effect at all, since it was never
        // actually subscribed to wrapLoaded in the first place).
        const loaded = s.wrapLoaded();
        if (s.termWrap?.terminal && loaded) {
            s.termWrap.terminal.options.fontSize = fs;
            s.termWrap.handleResize();
        }
    });
}

// Apply scroll-sensitivity AND scrollback-depth changes to the live
// terminal in place — both were previously only read at TermWrap
// construction, so changing either had no effect until the shell was
// closed and reopened. Grouped in one effect (not folded into the
// font-size effect above): neither affects cell geometry, so nothing
// here needs handleResize(). (theme/fontFamily/bracketed-paste — the
// other settings audited alongside these for term.tsx — are
// deliberately NOT added here: the drawer never resolved any of the
// three at construction either, unlike scrollback, so wiring them now
// would be new feature support, not a live-update fix — see
// SPEC_SETTINGS_LIVE_COMMIT_AND_TERMINAL_APPLY_GAPS_2026_09_22.md §6.2.)
// See also REPORT_TERMINAL_SCROLL_SENSITIVITY_NOT_LIVE_2026_09_22.md.
function watchLiveScroll(s: ShellState): void {
    createEffect(() => {
        const ss = s.termScrollSensitivity();
        const sb = s.termScrollback();
        // Same unconditional-read reasoning as the font-size effect above —
        // subscribes to wrapLoaded() on this effect's own first run too.
        const loaded = s.wrapLoaded();
        if (s.termWrap?.terminal && loaded) {
            s.termWrap.terminal.options.scrollSensitivity = ss;
            s.termWrap.terminal.options.scrollback = sb;
        }
    });
}

function watchSpinnerFade(s: ShellState): void {
    createEffect(() => {
        if (!s.zoomSeeded()) {
            if (s.spinnerFadeTimeout) {
                clearTimeout(s.spinnerFadeTimeout);
                s.spinnerFadeTimeout = null;
            }
            s.setSpinnerFading(false);
            s.setSpinnerMounted(true);
            return;
        }
        if (!s.spinnerMounted()) return;
        // When the motion policy reduces `transition`, BrainSpinner
        // shows/hides instantly (no CSS transition), so holding the node
        // mounted for the normal fade duration would just be a pointless
        // delay — unmount now.
        if (shouldReduceMotion("transition")) {
            s.setSpinnerMounted(false);
            return;
        }
        s.setSpinnerFading(true);
        s.spinnerFadeTimeout = setTimeout(() => {
            s.spinnerFadeTimeout = null;
            s.setSpinnerFading(false);
            s.setSpinnerMounted(false);
        }, shellLoadingSpinnerFadeMs());
    });
    onCleanup(() => {
        if (s.spinnerFadeTimeout) clearTimeout(s.spinnerFadeTimeout);
    });
}

// Right-click in the terminal: the drawer's own Copy/Paste, and no
// Split / agent-pane view items — those act on the
// whole agent pane and make no sense from a terminal. Magnify, Close
// and Inspect stay. See shell-drawer-menu.ts and
// SPEC_AGENT_SHELL_DRAWER_CONTEXT_MENU_PASTE_AND_REGIONS_2026_09_25.md.
// Registered on the terminal surface only — the info panel above and
// the resize handle keep the default menu.
function registerShellMenu(s: ShellState): void {
    if (s.containerRef) {
        onCleanup(
            registerContextMenuRegion(s.containerRef, {
                omit: ["viewItems", "clipboard", "split"],
                items: () => buildShellDrawerClipboardItems(s.menuDeps),
            })
        );
    }
}

// The pane's sign-in buttons type a container agent's sign-in command into this shell (flows/shell-sign-in.ts).
function registerForSignIn(s: ShellState): void {
    onCleanup(
        registerShellDrawer(s.props.parentBlockId, {
            screen: () => shellScreen(s.termWrap?.terminal),
            type: (text) => {
                const id = s.subBlockId();
                // No shell to take it, or the agent is driving this one.
                if (!id || !s.termWrap || s.lastObservedExit?.id === id || s.agentLocked()) return false;
                new BlockInputSender(id).send(text);
                return true;
            },
        })
    );
}

// Re-attach when the parent's `term:shellsubblockid` meta repoints at a
// DIFFERENT sub-block while this component stays mounted (the drawer
// was never closed) — e.g. the previous shell's process exited and the
// backend's "attach or create" logic created a replacement
// (SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md §11's respawn path).
// `onMount`'s own `attachShell` call only ever runs once, for whatever
// id was current AT MOUNT TIME — without this, the drawer stays bound
// to the now-dead sub-block forever, rendering its last frame with no
// live process behind it. Found live 2026-09-16 investigating a
// corrupted vim pane
// (docs/reports/REPORT_VIM_TERMINAL_PANE_HANG_INVESTIGATION_2026_09_16.md).
function watchExternalSubBlockId(s: ShellState): void {
    createEffect(() => {
        const nextId = s.props.existingSubBlockId;
        if (nextId === s.lastSeenExternalId) return;
        s.lastSeenExternalId = nextId;
        // Undefined means the pointer was cleared, not repointed — nothing
        // to attach to. Equal to what's already attached means this is the
        // prop catching up to our OWN just-created id (onSubBlockCreated →
        // parent persists meta → re-render), not an external change;
        // attachShell already handled that id when we created it.
        if (!nextId || nextId === s.subBlockId()) return;
        replaceShell(s, nextId);
    });
}

// The page has its connection back, maybe to a server that started meanwhile: the shell is gone then, and the terminal
// would take keys that reach nothing. Asked for again, it starts when its sub-block is still known; when it is not, a new
// one is made. Any other refusal changes nothing: a shell that ended leaves its last output to read.
function watchPageReconnect(s: ShellState): void {
    onCleanup(
        onReconnectRefresh(() => {
            const id = s.subBlockId();
            // Still attaching: that asks for the shell itself.
            if (!id || !s.termWrap) return;
            const attached = s.attachGeneration;
            RpcApi.ControllerResyncCommand(TabRpcClient, resyncRequest(id)).catch((e) => {
                if (s.disposed || s.attachGeneration !== attached) return;
                if (String(e?.message ?? e).endsWith("not found")) replaceShell(s, undefined);
            });
        })
    );
}

/** Lets go of the terminal on screen and attaches to `nextId`, or to a new shell without one. */
function replaceShell(s: ShellState, nextId: string | undefined): void {
    s.termWrap?.dispose();
    s.termWrap = undefined;
    s.resizeObserver?.disconnect();
    s.resizeObserver = undefined;
    s.setWrapLoaded(false);
    s.setZoomSeeded(false);
    s.setError(null);
    void attachShell(s, nextId);
}

async function attachShell(s: ShellState, candidateId: string | undefined) {
    const myGeneration = ++s.attachGeneration;
    const isStale = () => s.disposed || myGeneration !== s.attachGeneration;
    try {
        let id = candidateId;
        let isExistingBlock = false;
        if (id) {
            try {
                await RpcApi.ControllerResyncCommand(TabRpcClient, resyncRequest(id));
                isExistingBlock = true;
            } catch (e) {
                console.warn(
                    "AgentShellSubblock: existing sub-block is stale or already exited, creating a fresh one:",
                    e
                );
                dropDeadBlock(s, id);
                id = undefined;
            }
            // Bail BEFORE touching any signal: a stale attempt (a newer
            // repoint already started while this resync was in flight)
            // must not even briefly reassign subBlockId back toward its
            // own dead id — it would corrupt subBlockAtom/termZoom/
            // agentLocked for the currently-live attachment even though
            // this attempt goes on to correctly bail before constructing
            // a TermWrap (ReAgent P1 on #3257).
            if (isStale()) return;
        }
        if (!id) {
            const oref = await RpcApi.CreateSubBlockCommand(TabRpcClient, {
                parentblockid: s.props.parentBlockId,
                blockdef: {
                    meta: {
                        view: "term",
                        controller: "shell",
                        "cmd:cwd": s.props.cwd,
                    },
                },
            });
            id = adoptCreatedSubBlock(s, oref, isStale);
            if (!id) return;
        } else {
            bindReusedSubBlock(s, id);
        }

        // Seed the persisted zoom BEFORE constructing TermWrap, so the
        // very first paint already uses the correct font size instead
        // of the BASE_FONT_SIZE default followed by a visible
        // correction jerk — see
        // docs/specs/SPEC_AGENT_SHELL_ZOOM_SEED_RACE_2026-08-10.md. A
        // freshly created sub-block has no persisted term:zoom yet
        // (the already-correct default of 1.0 applies), so only the
        // reused-existing-block path needs to wait for anything.
        //
        // Deliberately does NOT call MOS.reloadMuxObject here: the
        // `subBlockAtom` memo in `createShellState` already triggered a fetch for
        // this exact oref as a side effect of being constructed
        // (MOS.getMuxObjectAtom → getMuxObjectValue eagerly fetches
        // on first read, and that memo runs synchronously at
        // component construction, before `attachShell` even
        // starts). Calling reloadMuxObject here would force a
        // SECOND, redundant GetObject round-trip for the same object
        // on every reused-sub-block drawer open (reagentx P1 on
        // #2522). Instead, just wait for that already-in-flight
        // fetch to settle, bounded by a timeout so a genuine network
        // failure (which can leave the loading atom stuck, per
        // mos.ts's own comment on GetObject rejections) can't hang
        // shell startup indefinitely — falls back to whatever
        // termFontSize() currently computes (default zoom) if it
        // times out; the live-update effect (`watchLiveFont`) corrects it later
        // if a subsequent fetch/push succeeds.
        if (isExistingBlock) {
            await waitForMuxObjectSettled(MOS.makeORef("block", id));
        }
        if (isStale()) return;
        s.setZoomSeeded(true);

        if (isStale() || !s.containerRef) return;
        const wrap = createTermWrap(s, id, s.containerRef);
        await wrap.init();
        if (isStale()) {
            // Abandoned: either unmounted mid-init, or a NEWER attach
            // (another repoint) has since started and will commit its
            // own TermWrap. Dispose this one rather than leaving it
            // (and its PTY/WS subscription) leaked and orphaned, or —
            // worse — committing it to `termWrap` out from under the
            // newer, correct attachment (ReAgent P1 on #3257).
            wrap.dispose();
            return;
        }
        commitTermWrap(s, wrap);
    } catch (e) {
        reportAttachFailure(s, e, isStale);
    }
}

// Reusing a sub-block id persisted on the parent's meta from a
// prior mount — but a sub-block, unlike its parent agent block,
// does not survive a full app restart (it's gone from the object
// store entirely, not just missing its in-memory controller).
// Verify it's still real before trusting it: resync throws
// "block <id> not found" for a stale reference. Reconnecting to
// a dead id otherwise renders whatever history is left (once
// persisted) with no live process behind it — the terminal
// looks normal but silently accepts no input. Confirmed live
// via CDP against a session that had been through several dev
// rebuild restarts.
//
// `norespawn` covers the OTHER way this id can be dead: the
// shell exited while the drawer was closed (the human
// `exit`ed and reopened, or an agent sharing this shell
// exited it), so the live exit subscription (`watchShellExit`) — which
// only exists while mounted — never saw it. Without the
// flag, resync's default is to silently REVIVE a
// STATUS_DONE controller in place, appending a fresh
// startup banner to this block's append-only `term` file
// on every reopen: the respawn-loop symptom
// SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md fixed on the
// PtyShellCreate side (§7). With it, an exited shell
// surfaces as an error and takes the same fall-through as
// a vanished one — a genuinely fresh shell, clean
// scrollback — and the dead block is deleted rather than
// left orphaned. Codex P2 on PR #3253.
function resyncRequest(id: string) {
    return {
        tabid: staticTabId(),
        blockid: id,
        forcerestart: false,
        norespawn: true,
    };
}

function dropDeadBlock(s: ShellState, id: string): void {
    // Delete the dead block ONLY on a positively-known
    // CLEAN exit.
    //
    // ReAgent P0 (round 2) on PR #3253: deleting on any
    // resync failure destroys the block's persisted `term`
    // file — and for a shell that CRASHED while the drawer
    // was closed, that file is the only record of what went
    // wrong. The live-exit listener (`watchShellExit`) already refuses to
    // collapse on a non-zero exit for exactly this reason
    // (spec §5); doing it here anyway would reproduce the
    // same "not hidden — gone" data loss through the attach
    // path instead of the collapse path.
    //
    // `undefined` (no exit observed for THIS id — a
    // genuinely vanished block, a status we were never
    // told, or one only ever observed for a DIFFERENT
    // sub-block this component was previously bound to,
    // per `lastObservedExit`'s own id tag) is NOT treated
    // as clean: skipping the delete costs at worst a dead
    // block lingering until the pane closes, while getting
    // it wrong costs the user their diagnostics. A vanished
    // block needs no delete anyway — it is already gone.
    const exitCodeForThisId = s.lastObservedExit?.id === id ? s.lastObservedExit.code : undefined;
    if (exitCodeForThisId === 0) {
        void RpcApi.DeleteSubBlockCommand(TabRpcClient, { blockid: id }).catch(() => {});
    } else {
        console.warn(
            `AgentShellSubblock: leaving sub-block ${id} in place (exit code ` +
                `${exitCodeForThisId ?? "unknown"}) — its scrollback may be the ` +
                `only record of why the shell ended`
        );
    }
}

function adoptCreatedSubBlock(s: ShellState, oref: string, isStale: () => boolean): string | undefined {
    // ORef wire format is always "<otype>:<oid>" (mos.ts makeORef) —
    // oid is a UUID, never contains a colon, so a single split is safe.
    const id = oref.slice(oref.indexOf(":") + 1);
    if (isStale()) {
        // A newer attach already started while this create call
        // was in flight. This id was never recorded anywhere —
        // setSubBlockId/onSubBlockCreated haven't run for it, so
        // it never reaches term:shellsubblockid — meaning
        // nothing else, including agent-view.tsx's own
        // pane-close cleanup (which only knows about whatever
        // that meta currently points at), can ever find it to
        // clean up. Delete it ourselves or its backend PTY
        // process leaks for the rest of the app's life
        // (ReAgent P1 on #3257, round 2).
        void RpcApi.DeleteSubBlockCommand(TabRpcClient, { blockid: id });
        return undefined;
    }
    // Set BEFORE onSubBlockCreated, not after: the parent can
    // (and in the real app does) synchronously feed this id
    // straight back as a new `existingSubBlockId` prop value —
    // that re-triggers the re-attach effect (`watchExternalSubBlockId`), whose
    // "is this just our own echo?" guard compares the new prop
    // against subBlockId(). If subBlockId() were still stale at
    // that moment, the echo would look like an EXTERNAL repoint
    // and trigger a redundant, self-inflicted re-attach.
    s.setSubBlockId(id);
    s.props.onSubBlockCreated(id);
    return id;
}

function bindReusedSubBlock(s: ShellState, id: string): void {
    // Reuse-existing-id path: `id` was resolved via resync
    // above, not just-created, so there's no risk of racing our
    // own echo — but this component's OWN reactive state
    // (subBlockAtom/termZoom/agentLocked, and
    // handleCtrlWheel's zoom-write) all key off this signal,
    // not the local `id` variable. Leaving it stuck on the OLD
    // id after a reused-id re-attach silently breaks all of
    // them against the wrong block (ReAgent P1 on #3257).
    s.setSubBlockId(id);
}

function createTermWrap(s: ShellState, id: string, container: HTMLDivElement): TermWrap {
    // Ordered, chunked blockinput sender — the same one terminal panes
    // use, so a large paste is paced instead of one oversized frame.
    const inputSender = new BlockInputSender(id);
    const wrap = new TermWrap(
        id,
        container,
        {
            fontSize: s.termFontSize(),
            fontFamily: "Hack",
            allowTransparency: false,
            scrollback: s.termScrollback(),
            allowProposedApi: true,
        },
        {
            useWebGl: true,
            // Ctrl+Shift+V / Ctrl+Shift+C, as in terminal panes. Without
            // this Ctrl+Shift+V fell through to the app-level voice-input
            // hotkey and started dictation instead of pasting.
            keydownHandler: (e: KeyboardEvent) => handleShellDrawerKeydown(e, s.menuDeps),
            // blockinput, not the controllerinput RPC, so consecutive
            // keystrokes stay in TCP order; large pastes are chunked
            // (BlockInputSender, shared with TermViewModel).
            sendDataHandler: (data: string) => {
                // Dropped, not queued: while the agent holds the
                // lock, this shell's PTY is being actively driven
                // by PtyShellInput — forwarding the human's
                // keystrokes too would interleave both into the
                // same input stream. See `agentLocked` above.
                if (s.agentLocked()) return;
                inputSender.send(data);
            },
        }
    );
    return wrap;
}

function commitTermWrap(s: ShellState, wrap: TermWrap): void {
    s.termWrap = wrap;
    s.setWrapLoaded(true);
    s.props.onTermReady?.((text: string) => {
        // Leading \r\n forces this line to start fresh regardless of
        // where the cursor was left by concurrently-arriving live PTY
        // output — see the onTermReady doc comment above.
        s.termWrap?.terminal.write(`\r\n${text}\r\n`);
    });

    // Reflow the PTY grid whenever the container is resized — drag-
    // resizing the details drawer (ResizableDetailsDrawer), the pane
    // itself, or the window. Without this the container can change
    // size (e.g. via the drawer's drag handle) with the terminal
    // never re-fitting to it. Mirrors term.tsx's rszObs pattern.
    // Plain DOM API, not a Solid primitive, so it's safe to set up
    // here post-await; teardown is registered synchronously in the component
    // via the `resizeObserver` state field, not a second onCleanup.
    if (s.containerRef) {
        // Not during a pane drag's live reflow (pane-size-hold.ts). A run left waiting when this shell goes
        // away finds no `termWrap`, or a disposed one, and does nothing.
        s.resizeObserver = new ResizeObserver(deferWhileSizesHeld(() => s.termWrap?.handleResizeLive()));
        s.resizeObserver.observe(s.containerRef);
    }
}

function reportAttachFailure(s: ShellState, e: unknown, isStale: () => boolean): void {
    // Without this, a rejection here (e.g. createsubblock failing)
    // was an unhandled promise rejection and the drawer silently
    // never rendered a terminal — no user-facing error at all.
    console.error("AgentShellSubblock: failed to start shell:", e);
    // A stale attempt's failure isn't this pane's problem any more
    // — a newer attach has already superseded it (or the component
    // unmounted), so surfacing its error would show a stale/wrong
    // message over whatever the newer attempt is doing.
    if (!isStale()) {
        s.setError(e instanceof Error ? e.message : String(e));
        // Clear the loading overlay even on failure — otherwise a
        // rejection before setZoomSeeded(true) (e.g. resync/create
        // both failing) leaves the BrainSpinner overlay covering
        // the error message forever.
        s.setZoomSeeded(true);
    }
}
