// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getFileSubject } from "@/app/store/mps";
import { sendWSCommand } from "@/app/store/ws";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { MOS, atoms, fetchMuxFile, getSettingsKeyAtom, openLink, setTermRendererAtom } from "@/app/store/global";
import * as services from "@/app/store/services";
import { PLATFORM, PlatformWindows } from "@/util/platformutil";
import { writeText as clipboardWriteText } from "@/util/clipboard";
import { base64ToArray, fireAndForget } from "@/util/util";
import { SearchAddon } from "@xterm/addon-search";
import { SerializeAddon } from "@xterm/addon-serialize";
import { WebLinksAddon } from "@xterm/addon-web-links";

import { UnicodeGraphemesAddon } from "@xterm/addon-unicode-graphemes";
import { WebglAddon } from "@xterm/addon-webgl";
import * as TermTypes from "@xterm/xterm";
import { Terminal } from "@xterm/xterm";
import { debugLog } from "@/util/debuglog";
import { deferWhileSizesHeld, paneSizesHeld } from "@/app/platform/pane-size-hold";
import { debounce, throttle } from "throttle-debounce";
import { LARGE_BUFFER_COLS_THROTTLE_MS, liveRefit, liveRefits, PTY_RESIZE_DEBOUNCE_MS } from "./term-resize-policy";
import { registerFilePathLinks } from "./filelinkprovider";
import { FitAddon } from "@xterm/addon-fit";
import { registeredAgentsByBlock, unregisterAgent } from "./termagent";
import { handleOsc7Command, handleOsc16162Command, handleOscTitleCommand, handleOscMuxCommand } from "./termosc";
import { handleOsc52Command, terminalHasKeyboard } from "./term-osc52";
import { markStart, markEnd } from "@/perf";
import * as wedge from "./parser-wedge";
import { TermStartWatch } from "./term-start";
import { PredictiveEcho } from "./predictive-echo";
import { resolveTermScrollSensitivity } from "./termscrollsensitivity";
import { installFaintAsColour } from "./termfaint";
import { paintRows, resizeAndPaint } from "./term-paint";
import { resumeOffsetAfterTrim } from "./term-resume-offset";
import { onResync } from "@/app/store/resync";
import { claimTermRenderer, forgetTermRenderer, setTermRendererOf } from "@/app/store/term-renderer";
import { forgetCellSize, noteCellSize } from "./term-cell-size";
import type { WSFileEventData } from "@/types/rpc/WSFileEventData";

const dlog = debugLog("wave:termwrap");

const TermFileName = "term";
const TermCacheFileName = "cache:term:full";
const MinDataProcessedForCache = 100 * 1024;

function detectWebGLSupport(): boolean {
    try {
        const canvas = document.createElement("canvas");
        const ctx = canvas.getContext("webgl");
        return !!ctx;
    } catch (e) {
        return false;
    }
}

const WebGLSupported = detectWebGLSupport();
let loggedWebGL = false;

type TermWrapOptions = {
    keydownHandler?: (e: KeyboardEvent) => boolean;
    useWebGl?: boolean;
    sendDataHandler?: (data: string) => void;
};

/** Until `saysTypingReady`, public/early-boot.js keeps what is typed at the terminal in `elem`, which cannot send it. */
function typingWaits<T extends Element>(elem: T): T {
    elem.setAttribute("data-typing-wait", "");
    return elem;
}

/** The terminal in `elem` sends what is typed into it from now on. */
function saysTypingReady(elem: Element): void {
    elem.removeAttribute("data-typing-wait");
    window.dispatchEvent(new Event("agentmux:typing-ready"));
}

/**
 * TermWrap — xterm.js wrapper with a strict 3-phase lifecycle.
 *
 * Phase 1: CONSTRUCT (sync) — create Terminal, load addons, register OSC handlers.
 *          NO DOM mount, NO data subscription, NO backend communication.
 *
 * Phase 2: INIT (async) — mount to DOM, subscribe to data stream, load initial data,
 *          flush buffered data, THEN resync controller (which spawns the PTY).
 *          This ordering eliminates the race condition where PTY output arrives
 *          before the frontend is ready to receive it.
 *
 * Phase 3: RUNNING — handleResize, receive data, periodic cache.
 */
export class TermWrap {
    blockId: string;
    ptyOffset: number;
    dataBytesProcessed: number;
    terminal: Terminal;
    connectElem: HTMLDivElement;
    fitAddon: FitAddon;
    searchAddon: SearchAddon;
    serializeAddon: SerializeAddon;
    mainFileSubject: SubjectWithRef<WSFileEventData>;
    loaded: boolean;
    // Chunks buffered while !loaded (subscribed but the initial fetch hasn't
    // resolved yet). `offset` is the chunk's start position in the server-side
    // file, when known (see WSFileEventData.offset) — used by flushHeldData to
    // reconcile against what loadInitialTerminalData's fetch already covered,
    // so a chunk landing in that window isn't rendered (and counted into
    // ptyOffset) twice. See SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23.md §2.1.
    heldData: { data: Uint8Array; offset?: number }[];
    /** How far into the stored output what was handed to xterm reaches. `ptyOffset` is the same once xterm has parsed it. */
    streamEnd = 0;
    /** Set while missing output is being fetched: what arrives meanwhile is held. */
    private catchingUp = false;
    /** Asked to catch up while already fetching: that fetch may have read the file before what was missed reached it. */
    private catchUpAgain = false;
    /** The last catch-up read nothing new: a gap still there after a second such is not in the stored output. */
    private fetchedNothing = false;
    /** Set from a parser recovery until the stored output has been read back: the saved screen is not overwritten. */
    private cacheStale = false;
    /** Set when a reload takes so long that the parser may be stuck: keys go to the shell anyway. */
    private keysDuringReload = false;
    /** After a reconnect or dropped events, what was written meanwhile is fetched: a quiet terminal gets no later chunk to show the gap. */
    private readonly stopFollowingResync = onResync(() => void this.catchUp());
    hasResized: boolean;
    // Live-resize state (handleResizeLive, term-resize-policy.ts): the column
    // refit throttle for a long buffer, the pending PTY size message, and the
    // size the PTY last heard so an unchanged size isn't sent again.
    private refitColsThrottled: ReturnType<typeof throttle>;
    private ptySizeTimer: ReturnType<typeof setTimeout> | null = null;
    private lastSentTermSize: TermSize | null = null;
    multiInputCallback: (data: string) => void;
    sendDataHandler: (data: string) => void;
    onSearchResultsDidChange?: (result: { resultIndex: number; resultCount: number }) => void;
    private toDispose: TermTypes.IDisposable[] = [];
    pasteActive: boolean = false;
    lastUpdated: number;
    // Liveness of xterm's parser. An uncaught throw inside `parse()` leaves the
    // terminal mid-state — no render, no input, nothing surfaced. See
    // ./parser-wedge.ts.
    private wedge = wedge.newWedgeState(Date.now());
    private wedgeTimer: ReturnType<typeof setInterval> | null = null;

    // Thaw-cycle handles — cleared in dispose() so callbacks don't fire
    // on a disposed Terminal. dispose() doesn't null `this.terminal`, so
    // a null-check guard alone isn't enough.
    private thawTimeoutId: ReturnType<typeof setTimeout> | null = null;
    private thawStep2TimeoutId: ReturnType<typeof setTimeout> | null = null;
    private disposed: boolean = false;
    /** The next idle save of the terminal's state (`runProcessIdleTimeout`). */
    private idleTimer: ReturnType<typeof setTimeout> | null = null;
    // Tracks the fire-and-forget resyncController("init") call so the
    // post-paint rAF re-fit (below) can wait for the controller to actually
    // exist before sending a corrective resize, instead of racing it — see
    // the comment at the rAF callback for why.
    private initResyncPromise: Promise<void> = Promise.resolve();
    /** Says when a request to start this terminal's process fails or goes unanswered. */
    readonly startWatch = new TermStartWatch();

    // ── Phase 1: CONSTRUCT (sync) ──────────────────────────────────────

    constructor(
        blockId: string,
        connectElem: HTMLDivElement,
        options: TermTypes.ITerminalOptions & TermTypes.ITerminalInitOnlyOptions,
        muxOptions: TermWrapOptions
    ) {
        this.loaded = false;
        this.blockId = blockId;
        claimTermRenderer(blockId, this);
        this.sendDataHandler = muxOptions.sendDataHandler;
        this.ptyOffset = 0;
        this.dataBytesProcessed = 0;
        this.lastUpdated = Date.now();
        this.connectElem = connectElem;
        this.mainFileSubject = null;
        this.heldData = [];
        this.hasResized = false;
        this.refitColsThrottled = throttle(LARGE_BUFFER_COLS_THROTTLE_MS, () => {
            liveRefits.schedule(this, () => {
                if (this.disposed || this.fitHeld()) return;
                const dims = this.proposeFit();
                if (dims) this.applyFit(dims);
                this.schedulePtySize();
            });
        });

        // Create terminal and load addons
        // scrollOnUserInput: false — prevents scroll-to-bottom on keystrokes, letting the user
        //   read scrollback while the PTY is active (xterm.js >= 5.1.0).
        // smoothScrollDuration: 0 — disables animated scrolling, which makes cursor-tracking
        //   viewport jumps (caused by Ink's erase-and-redraw pattern) more disorienting.
        // cursorBlink: false — disable blink by default so the xterm.js requestAnimationFrame
        //   cursor loop doesn't run on non-focused panes. Without this, every visible terminal
        //   pane runs a 60–120 Hz rAF loop solely for cursor blinking, keeping WKWebView's
        //   CoreAnimation observer firing continuously and driving sustained ~190% host CPU
        //   even when no PTY output is arriving. Focus/blur listeners re-enable blink only
        //   for the active pane.
        // term:scrollsensitivity overrides xterm.js's own wheel-scroll multiplier
        // (default 1). This is the only scroll-speed knob in the app — AgentMux
        // never reads the OS "lines per scroll" setting, so this is independent
        // of it. See SPEC_TERMINAL_SCROLL_SENSITIVITY_SETTING_2026_08_31.md.
        // Only the INITIAL value for this Terminal instance — resolved through
        // the same shared function termViewModel.ts/AgentShellSubblock.tsx use
        // to keep it live-updating afterward (termscrollsensitivity.ts's own
        // header comment; REPORT_TERMINAL_SCROLL_SENSITIVITY_NOT_LIVE_2026_09_22.md).
        const scrollSensitivity = resolveTermScrollSensitivity(getSettingsKeyAtom("term:scrollsensitivity")());
        this.terminal = new Terminal({
            ...options,
            cursorBlink: false,
            scrollOnUserInput: false,
            smoothScrollDuration: 0,
            scrollSensitivity,
        });
        // Reverse-wraparound (DECSET ?45): Backspace at column 0 of a soft-wrapped
        // line moves to the END of the previous row, matching real terminals.
        // bash/readline emits a bare BS (0x08) for the cross-wrap delete and relies
        // on the terminal honoring reverse-wrap (xterm-256color has no `bw`). xterm.js
        // defaults this mode OFF — so on a raw PTY (Linux/macOS) backspacing across a
        // wrap is stuck at col 0. (Windows is unaffected: ConPTY re-renders with
        // absolute cursor positioning, so the bare BS never reaches xterm.js.) The
        // enabled branch only wraps when the row is genuinely `isWrapped`, so hard
        // line breaks are never crossed. We assert it here AND re-assert on RIS reset.
        this.terminal.write("\x1b[?45h");
        // A full reset (RIS, `ESC c` — e.g. `reset` / `tput reset`) restores DEC
        // private modes to defaults, turning reverse-wrap back OFF. Re-assert it
        // immediately after, so a reset doesn't silently reintroduce the stuck-
        // backspace bug. Returning false lets xterm run its built-in RIS first;
        // the microtask then re-applies the mode once that synchronous parse ends.
        this.terminal.parser.registerEscHandler({ final: "c" }, () => {
            queueMicrotask(() => this.terminal.write("\x1b[?45h"));
            return false;
        });
        this.fitAddon = new FitAddon();
        this.serializeAddon = new SerializeAddon();
        this.searchAddon = new SearchAddon();
        this.terminal.loadAddon(this.searchAddon);
        this.terminal.loadAddon(this.fitAddon);
        this.terminal.loadAddon(this.serializeAddon);
        this.terminal.loadAddon(new UnicodeGraphemesAddon());
        this.terminal.loadAddon(
            new WebLinksAddon((e, uri) => {
                e.preventDefault();
                fireAndForget(() => openLink(uri));
            })
        );
        const getCwd = (): string | undefined => {
            try {
                const blockData = MOS.getObjectValue<Block>(MOS.makeORef("block", this.blockId));
                return blockData?.meta?.["cmd:cwd"];
            } catch {
                return undefined;
            }
        };
        registerFilePathLinks(this.terminal, getCwd);
        this.loadRendererAddon(muxOptions.useWebGl);

        this.registerOscHandlers();
        this.terminal.attachCustomKeyEventHandler(muxOptions.keydownHandler);

        // Tier-2 scroll fix: block macOS trackpad momentum scroll events.
        // After the user lifts their finger, the OS keeps emitting WheelEvents with small,
        // decaying deltaY values. These compound with Ink's cursor-up sequences (which move
        // the viewport) to produce "rocket scroll". Blocking events with |deltaY| < 4px
        // eliminates the feedback loop without affecting normal wheel or trackpad scrolling.
        this.terminal.attachCustomWheelEventHandler((ev: WheelEvent) => {
            if (ev.ctrlKey || ev.metaKey) return false; // propagate for mod+wheel zoom (⌘ on macOS, Ctrl elsewhere)
            if (Math.abs(ev.deltaY) < 4) return false;
            return true;
        });
    }

    /** The escape sequences AgentMux handles itself: its own commands, the working directory, the title, and the clipboard. */
    private registerOscHandlers() {
        const osc = this.terminal.parser;
        osc.registerOscHandler(9283, (data: string) => handleOscMuxCommand(data, this.blockId, this.loaded));
        osc.registerOscHandler(7, (data: string) => handleOsc7Command(data, this.blockId, this.loaded));
        osc.registerOscHandler(16162, (data: string) => handleOsc16162Command(data, this.blockId, this.loaded, this.terminal));
        osc.registerOscHandler(0, (data: string) => handleOscTitleCommand(data, this.blockId, this.loaded));
        osc.registerOscHandler(2, (data: string) => handleOscTitleCommand(data, this.blockId, this.loaded));
        // OSC 52: a program asks for the clipboard to be written (tmux's copy mode does). Write only, live output only, from
        // the pane the person is typing in (term-osc52.ts). xterm.js does not handle it itself.
        osc.registerOscHandler(52, (data: string) => {
            const focused = terminalHasKeyboard(this.terminal.textarea, document);
            return handleOsc52Command(data, this.loaded, focused, clipboardWriteText, (message) => console.log(message));
        });
    }

    // ── Phase 2: INIT (async) ──────────────────────────────────────────

    /**
     * Initialize the terminal with correct ordering to prevent race conditions.
     * Sequence: mount → subscribe → load data → flush held → resync controller.
     */
    async init() {
        // Mount terminal to DOM
        this.terminal.open(typingWaits(this.connectElem));
        this.repaintOnCanvasResize();

        // Enable cursor blink only while this pane is focused.  The textarea is
        // available after open(); focus/blur fire naturally as the user switches panes.
        this.terminal.textarea?.addEventListener("focus", () => {
            this.terminal.options.cursorBlink = true;
        });
        this.terminal.textarea?.addEventListener("blur", () => {
            this.terminal.options.cursorBlink = false;
        });

        // Predictive local echo (spec §6). Sink writes directly to xterm: paint
        // appends a glyph; erase walks the cursor back N cells and clears to EOL
        // (Phase-1 appended-at-cursor model). Gated on term:predictiveecho.
        const predictiveEchoAtom = getSettingsKeyAtom("term:predictiveecho");
        const predictiveThreshold = getSettingsKeyAtom("term:predictiveecho:thresholdms")();
        this.predict = new PredictiveEcho(
            {
                paint: (g) => this.terminal.write(g),
                erase: (n) => this.terminal.write(`\x1b[${n}D\x1b[K`),
            },
            {
                // Enabled by DEFAULT — opt out via term:predictiveecho=false.
                enabled: () => predictiveEchoAtom() !== false,
                // Predict whenever armed by default; set term:predictiveecho:thresholdms
                // to re-enable the RTT gate (0 = always-on once a confirmed echo arms).
                thresholdMs: typeof predictiveThreshold === "number" ? predictiveThreshold : 0,
            },
        );

        this.setupPasteHandler();

        // Register input handlers
        const copyOnSelectAtom = getSettingsKeyAtom("term:copyonselect");
        this.toDispose.push(this.terminal.onData(this.handleTermData.bind(this)));
        this.toDispose.push(this.terminal.onKey(this.onKeyHandler.bind(this)));
        this.toDispose.push(
            this.terminal.onSelectionChange(
                debounce(50, () => {
                    if (!copyOnSelectAtom()) {
                        return;
                    }
                    const selectedText = this.terminal.getSelection();
                    if (selectedText.length > 0) {
                        clipboardWriteText(selectedText).catch((e) => console.log("clipboard write failed", e));
                    }
                })
            )
        );
        if (this.onSearchResultsDidChange != null) {
            this.toDispose.push(this.searchAddon.onDidChangeResults(this.onSearchResultsDidChange.bind(this)));
        }

        // Subscribe to PTY data stream BEFORE any backend communication.
        // This ensures we never miss data from the PTY.
        this.mainFileSubject = getFileSubject(this.blockId, TermFileName);
        this.mainFileSubject.subscribe(this.handleNewFileSubjectData.bind(this));

        // Force-load the configured term font BEFORE the first fit, with a bounded
        // timeout. proposeDimensions() measures rendered cell width from the DOM; if
        // the configured term font (e.g. Hack) hasn't loaded yet, FitAddon uses fallback
        // metrics and computes wrong cols, the PTY is told the wrong size, and TUIs
        // (Ink/Claude Code) emit cursor sequences that don't line up — visible as
        // jumbled glyphs until the next resize.
        //
        // Why `document.fonts.load(spec)` and not `document.fonts.ready`:
        //   - `fonts.ready` only awaits font faces that are ALREADY pending. Web fonts
        //     are loaded lazily — the browser doesn't request the term font's WOFF/WOFF2
        //     until something actually renders a glyph in that family. `terminal.open()`
        //     above mounts the DOM but the font request typically isn't initiated until
        //     `proposeDimensions()` measures a cell. So `await fonts.ready` resolves
        //     vacuously (no pending loads) and `customFit()` then measures with fallback
        //     metrics. This was the hole left by PR #1030's first cut — the same jumbled
        //     glyphs reproduced when opening multiple terminals fast.
        //   - `fonts.load("12px Hack")` actively REQUESTS the font and resolves only
        //     when that specific face is ready. Subsequent terminals coalesce on the
        //     same browser-level cache entry, so opening N panes in parallel waits
        //     once.
        //
        // The timeout is essential: a stalled font load would block
        // sendTermSize()/resyncController("init") and the pane's PTY would never start
        // (`frontend/app-init.ts` wraps the app-level wait in a 2s race for the same
        // reason). The rAF re-fit below catches the case where the font lands just
        // after the timeout.
        //
        // We load the regular + bold + italic variants xterm.js uses, in parallel.
        // Browsers dedupe identical font face requests, so this costs ~one network
        // round-trip total on cold cache.
        const FIT_FONT_TIMEOUT_MS = 1000;
        const fontFamily = this.terminal.options.fontFamily ?? "Hack";
        const fontSize = this.terminal.options.fontSize ?? 12;
        const fontSpec = (variant: string) => `${variant}${fontSize}px "${fontFamily}"`;
        try {
            await Promise.race([
                Promise.all([
                    document.fonts?.load(fontSpec("")) ?? Promise.resolve(),
                    document.fonts?.load(fontSpec("bold ")) ?? Promise.resolve(),
                    document.fonts?.load(fontSpec("italic ")) ?? Promise.resolve(),
                ]),
                new Promise<void>((resolve) => setTimeout(resolve, FIT_FONT_TIMEOUT_MS)),
            ]);
        } catch (_) { /* font API unavailable or face unknown — fall through */ }
        if (this.disposed) return; // closed while the font loaded

        // Fit to the real container geometry BEFORE replaying history.
        //
        // This used to run AFTER loadInitialTerminalData(), which meant every
        // mount replayed the whole session into xterm's default 80x24 grid and
        // then resized to the actual geometry. Measured on a live drawer
        // (docs/reports/REPORT_SHELL_DRAWER_ZOOM_HISTORY_ALIGNMENT_2026_09_19.md
        // §A5): `delta-replay curSize=80x24` followed by a resize that reflowed
        // all 1208 replayed rows, ~95ms of synchronous main-thread work. That
        // cost is linear in scrollback depth, so it scales with the
        // `term:scrollback` setting (up to 50000 rows) and is paid on every
        // remount — reopening the drawer, reconnecting, a pane re-layout.
        //
        // Fitting first also makes the replay itself correct rather than merely
        // recoverable: history is laid out once at the width it will actually be
        // displayed at, instead of being wrapped at 80 cols and re-wrapped. The
        // snapshot path in loadInitialTerminalData() reconciles against
        // `this.terminal.rows/cols`, so it now compares the cache's recorded
        // termsize against the real geometry instead of against the 80x24
        // default — which is what that comparison was always meant to do.
        //
        // Ordering constraints preserved: the font load above must still precede
        // this (proposeDimensions() measures a rendered cell, so a late font swap
        // yields wrong cols), and sendTermSize()/hasResized/resyncController("init")
        // still follow it in the same relative order.
        this.customFit();

        // Load any existing terminal data (cache + main file). Data arriving from
        // the already-active subscription while this is in flight is buffered by
        // handleNewFileSubjectData and released by flushHeldData below.
        try {
            await this.loadInitialTerminalData();
        } finally {
            // Flush any data that arrived during loading, then open the gate
            this.loaded = true;
            this.flushHeldData();
        }
        if (this.disposed) return; // closed during the replay: no resize, no shell

        // NOW tell the backend to start/resync the shell controller.
        // At this point we are fully subscribed, sized, and ready to receive data.
        this.sendTermSize();
        // hasResized must flip before the fire-and-forget resync below: it gates the
        // TermResyncHandler effect, and the terminal is already sized at this point
        // (customFit/sendTermSize above), so a reconnect event arriving mid-spawn must
        // not be dropped. See issue #121.
        this.hasResized = true;
        // fire-and-forget — PTY data subscription is already active. Kept so the rAF
        // re-fit below can wait for the controller to exist before resizing it: the
        // backend drops setblocktermsize entirely (no queue/retry) when the block's
        // controller hasn't been created yet, and resyncController("init") is what
        // creates it.
        this.initResyncPromise = this.resyncController("init").finally(() => saysTypingReady(this.connectElem));

        // Watchdog for a wedged parser. Recovery reuses the same path a crashed
        // controller takes, so this adds a trigger rather than a mechanism.
        this.wedgeTimer = setInterval(() => this.checkParserWedge(), 2000);

        // One re-fit after first paint to catch any remaining layout shift (slow CSS,
        // late style recalculation, font swap that landed after fonts.ready resolved).
        // If dimensions changed, sendTermSize() issues a SIGWINCH to the PTY so the
        // controller redraws against the correct size before producing meaningful output.
        // Waits on initResyncPromise first (only when a resize is actually needed —
        // the common no-change case stays instant): otherwise this can race ahead of
        // the still-in-flight "init" resync and get silently dropped for having no
        // controller yet, leaving the PTY at stale geometry until a manual resize.
        requestAnimationFrame(() => {
            if (!this.terminal) return;
            const oldRows = this.terminal.rows;
            const oldCols = this.terminal.cols;
            this.customFit();
            if (oldRows !== this.terminal.rows || oldCols !== this.terminal.cols) {
                void this.initResyncPromise.then(() => this.sendTermSize());
            }
        });

        if (PLATFORM === PlatformWindows) this.thawPsReadLine();

        this.runProcessIdleTimeout();
    }

    // PSReadLine cursor-desync "thaw" — see #1042 /
    // docs/archive/TERM_JUMBLE_STRUCTURED_2026_05_25.md §7a.
    //
    // When a terminal is created without subsequent sibling-pane
    // splits, its only init-time resize is the default-80 → final
    // transition. pwsh's PSReadLine emits its first prompt against
    // the inherited (cols=80) ConPTY environment, then xterm's
    // SIGWINCH from sendTermSize lands as the final cols (e.g. 14).
    // PSReadLine's tracked cursor diverges from xterm's actual
    // cursor — visible as "cursor jumps on Enter," cursor desync,
    // prompt mis-layout. Manual pane resize fixes it because the
    // resulting SIGWINCH triggers PSReadLine to re-sync.
    //
    // Terminals that DID get subsequent resizes (because later
    // panes shrank them) accumulated several corrective SIGWINCH
    // events that re-synced PSReadLine. To get the same outcome
    // unconditionally, replay one synthetic resize cycle ~250ms
    // post-init: that gap is enough for the first prompt to land
    // but short enough to feel immediate.
    //
    // Sends the two SIGWINCH-equivalent notifications directly via
    // sendTermSize(override) WITHOUT ever calling this.terminal.resize() —
    // PSReadLine's resync only needs the BACKEND PTY to see a size change;
    // the frontend's own rendered grid never needs to move at all to
    // achieve that. The original implementation called
    // this.terminal.resize() for both steps, which is real and visible:
    // xterm reallocates its canvas and redraws at the new grid size, a
    // one-frame ~9px width blip confirmed via live CDP trace (every open,
    // ~300-500ms after mount) — see
    // docs/specs/SPEC_AGENT_SHELL_PSREADLINE_THAW_VISIBLE_RESIZE_2026-08-14.md.
    // Still split across two ticks (not just two sendTermSize calls back
    // to back) to preserve the original timing shape the backend/PSReadLine
    // side was tuned against, even though xterm itself no longer coalesces
    // anything here (there's no xterm-side resize to coalesce). Step 2 uses
    // setTimeout, not requestAnimationFrame: rAF callbacks are suspended
    // indefinitely by Chromium while the tab/window isn't visible, which
    // would leave the backend PTY at baseCols+1 with no bound on how long
    // the frontend/backend size disagreement persists — reproducing the
    // exact desync class this thaw exists to prevent, for output produced
    // during that window. setTimeout still fires (throttled, not paused)
    // in background tabs, bounding the mismatch instead. Reagent P1.
    //
    // Gated to Windows (PLATFORM === "win32") because PSReadLine /
    // ConPTY are the affected stack. Non-Windows shells (bash, zsh,
    // fish) handle SIGWINCH cleanly on their own and the extra
    // resize cycle would be needless overhead. Reagent P2.
    //
    // Handles tracked on `this` and cleared in dispose() so the
    // callbacks can't fire on a disposed Terminal. Reagent P1.
    private thawPsReadLine() {
        this.thawTimeoutId = setTimeout(() => {
            this.thawTimeoutId = null;
            if (this.disposed || !this.terminal) return;
            const baseCols = this.terminal.cols;
            const baseRows = this.terminal.rows;
            if (baseCols < 4) return; // too narrow to safely toggle ±1
            try {
                this.sendTermSize({ cols: baseCols + 1, rows: baseRows });
                this.thawStep2TimeoutId = setTimeout(() => {
                    this.thawStep2TimeoutId = null;
                    if (this.disposed || !this.terminal) return;
                    // If a REAL resize happened between step 1 and now (e.g. a
                    // sibling-split firing handleResize), the terminal's actual
                    // grid has already moved on and already sent its own correct
                    // SIGWINCH — sending our stale baseCols/baseRows now would
                    // clobber that with an outdated size. Unlike the previous
                    // (resize-based) version, step 1 never touched
                    // this.terminal.cols/rows at all, so comparing against
                    // baseCols/baseRows directly (not some step-1-mutated target)
                    // is what detects "did anything real happen meanwhile."
                    // Codex P2 on #1043 (same underlying concern, adapted).
                    if (this.terminal.cols !== baseCols || this.terminal.rows !== baseRows) {
                        return;
                    }
                    try {
                        this.sendTermSize({ cols: baseCols, rows: baseRows });
                    } catch (e) {
                        console.warn("[term] PSReadLine-thaw step 2 failed", e);
                    }
                }, 16);
            } catch (e) {
                console.warn("[term] PSReadLine-thaw step 1 failed", e);
            }
        }, 250);
    }

    // ── Phase 3: RUNNING ───────────────────────────────────────────────

    dispose() {
        this.stopFollowingResync();
        if (this.ptySizeTimer != null) this.flushPtySize();
        this.refitColsThrottled?.cancel?.();
        liveRefits.cancel(this);
        this.resizeAfterHold.cancel();
        if (this.wedgeTimer != null) {
            clearInterval(this.wedgeTimer);
            this.wedgeTimer = null;
        }
        if (this.idleTimer != null) clearTimeout(this.idleTimer);
        this.disposed = true;
        this.startWatch.stop();
        forgetTermRenderer(this.blockId, this);
        forgetCellSize(this.blockId);
        // Cancel pending PSReadLine-thaw callbacks so they don't fire
        // on a disposed Terminal. dispose() doesn't null `this.terminal`
        // (xterm.Terminal stays in memory until its own dispose finishes
        // and references are dropped), so the `if (!this.terminal)`
        // guards in the callbacks can't catch this race on their own.
        if (this.thawTimeoutId !== null) {
            clearTimeout(this.thawTimeoutId);
            this.thawTimeoutId = null;
        }
        if (this.thawStep2TimeoutId !== null) {
            clearTimeout(this.thawStep2TimeoutId);
            this.thawStep2TimeoutId = null;
        }
        const agentId = registeredAgentsByBlock.get(this.blockId);
        if (agentId) {
            // block_id alongside the name (identity M2): a name can be held
            // by several live panes, and the server refuses (409) to tear
            // down an ambiguous name without the block — this pane-close
            // path must land on exactly this pane's registration.
            fireAndForget(() => unregisterAgent(agentId, this.blockId));
            registeredAgentsByBlock.delete(this.blockId);
        }
        this.toDispose.forEach((d) => {
            try {
                d.dispose();
            } catch (_) {}
        });
        if (this.mainFileSubject) {
            this.mainFileSubject.release();
        }
        try {
            this.terminal.dispose();
        } catch (e) {
            console.log("[termwrap] error disposing terminal:", e);
        }
        this.releaseWebglContext();
    }

    /**
     * Release this terminal's WebGL context now. xterm's WebGL addon removes its
     * canvas on dispose but never loses the context, so the GPU process keeps the
     * context (and its glyph atlas textures) until the canvas is garbage-collected,
     * and the page's limit of 16 live contexts counts it meanwhile. The addon's
     * listeners are gone by now, so this fires no context-loss fallback.
     */
    private releaseWebglContext() {
        const canvas = this.glCanvas;
        this.glCanvas = null;
        if (!canvas || !this.webglRequested || this.webglFellBack) return;
        try {
            const gl = (canvas.getContext("webgl2") ?? canvas.getContext("webgl")) as WebGLRenderingContext | null;
            if (gl && !gl.isContextLost()) gl.getExtension("WEBGL_lose_context")?.loseContext();
        } catch {
            // Best effort: the context is released when the canvas is collected anyway.
        }
    }

    // Predictive local echo: paints a just-typed printable char in the keydown
    // frame, reconciled against the authoritative PTY echo. Null until init().
    // Spec: docs/specs/SPEC_TERMINAL_PREDICTIVE_LOCAL_ECHO_2026_05_31.md.
    private predict: PredictiveEcho | null = null;

    handleTermData(data: string) {
        if (!this.loaded && !this.keysDuringReload) {
            return;
        }
        markStart('term-keypress');
        if (this.pasteActive) {
            this.pasteActive = false;
            if (this.multiInputCallback) {
                this.multiInputCallback(data);
            }
        }
        this.sendDataHandler?.(data);
        // Flush predictions when the cursor is at or past the last terminal
        // column. The rollback sequence (CSI n D + CSI K) only works within
        // the current row — any painted glyph that would wrap onto the next
        // line can't be reliably erased, violating the convergence invariant.
        // Resetting here keeps predictions within the safe single-row window;
        // re-arming happens normally on the next confirmed echo after the wrap.
        // (reagent P2 / codex P1 on #1223.)
        if (this.predict?.isArmed || this.predict?.pending) {
            const cx = this.terminal?.buffer?.active?.cursorX ?? 0;
            const cols = this.terminal?.cols ?? 80;
            if (cx >= cols - 1) {
                this.predict.reset();
            }
        }
        // Optimistically paint the keystroke (no-op unless term:predictiveecho is
        // on AND the echo round-trip is above threshold AND we're armed).
        this.predict?.onInput(data);
        markEnd('term-keypress', 'sent');
    }

    /** An agent's paste: into this terminal only. Its guard looked at no other, so multi-input gets nothing. */
    pasteHere(text: string) {
        this.pasteActive = false;
        this.terminal.paste(text);
    }

    /** A paste by a key or the menu. No DOM paste event comes with it, so it is marked here: with
     *  multi-input on, the other terminals get the same bytes xterm hands `handleTermData`. */
    paste(text: string) {
        this.pasteActive = true;
        try {
            this.terminal.paste(text);
        } finally {
            this.pasteActive = false;
        }
    }

    onKeyHandler(data: { key: string; domEvent: KeyboardEvent }) {
        if (this.multiInputCallback) {
            this.multiInputCallback(data.key);
        }
        // Scroll to bottom on printable input (letter, digit, space, punctuation).
        // scrollOnUserInput: false is kept off because it also fires on arrow keys,
        // Ctrl combos, and function keys — those shouldn't yank the viewport.
        const e = data.domEvent;
        if (data.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) {
            this.terminal.scrollToBottom();
        }
    }

    handleNewFileSubjectData(msg: WSFileEventData) {
        if (msg.fileop == "truncate") {
            this.terminal.clear();
            this.heldData = [];
            this.ptyOffset = 0;
            this.streamEnd = 0;
        } else if (msg.fileop == "append") {
            const decodedData = base64ToArray(msg.data64);
            if (this.loaded && !this.catchingUp) {
                // Write straight to xterm.js — its built-in RenderDebouncer is the
                // single frame-coalescer (one render per animation frame). We no
                // longer run our own RAF coalescer on top (the "double rAF" removed
                // in SPEC_TERM_DOUBLE_RAF_TEAROUT). The ≤32B echo perf mark is
                // started here and closed in doTerminalWrite's write callback.
                if (decodedData.length <= 32) markStart('term-echo-render');
                this.writeAt(decodedData, msg.offset);
            } else {
                this.heldData.push({ data: decodedData, offset: msg.offset });
            }
        } else {
            console.log("bad fileop for terminal", msg);
            return;
        }
    }

    // PTY output is written straight to xterm.js (doTerminalWrite). xterm's own
    // RenderDebouncer is the single frame-coalescer — one render per animation
    // frame, with dirty rows merged. We previously ran our OWN RAF write-coalescer
    // on top of that (Stage-1 rAF: scheduleRafWrite/armRaf), a second frame gate
    // that beat against xterm's rAF and caused uneven typing frame-pacing. Removed
    // in SPEC_TERM_DOUBLE_RAF_TEAROUT_2026_05_30.
    //
    // The Stage-1 rAF originally fixed a Windows-10 DWM scroll-flash with Ink TUIs
    // (cursor-up + content arriving as separate WS messages presented as two
    // frames; PR #208) — invisible on Windows 11, where the compositor coalesces
    // within vsync. xterm's debouncer renders only once per frame, so the
    // intermediate up/down viewport state should not paint separately even on
    // Win10; that must be re-verified on real Windows 10 (see the spec). If the
    // flash regresses, the fix is backend-side read coalescing (merge consecutive
    // PTY reads into one WS message in agentmux-srv), NOT a second frontend rAF.
    doTerminalWrite(data: string | Uint8Array, setPtyOffset?: number): Promise<void> {
        const originalLen = data.length;
        this.streamEnd = setPtyOffset ?? this.streamEnd + originalLen;
        const isSmall = originalLen <= 32;
        // When predictive echo is on, reconcile this authoritative chunk against
        // outstanding predictions (spec §6.3): consume already-painted echoes,
        // roll back on divergence, write only what the user can't already see.
        // ptyOffset still advances by the FULL chunk — these are real PTY bytes.
        let resolve: () => void = null;
        let prtn = new Promise<void>((presolve, _) => {
            resolve = presolve;
        });
        wedge.onWrite(this.wedge, Date.now());
        const settle = () => {
            wedge.onSettle(this.wedge, Date.now());
            if (setPtyOffset != null) {
                this.ptyOffset = setPtyOffset;
            } else {
                this.ptyOffset += originalLen;
                this.dataBytesProcessed += originalLen;
            }
            this.lastUpdated = Date.now();
            if (isSmall) markEnd('term-echo-render', 'rendered');
            resolve();
        };

        if (this.predict && data instanceof Uint8Array) {
            if (this.predict.isEnabled()) {
                // Skip reconcile entirely when fully dormant (reagent #1223 P2).
                if (this.predict.pending > 0 || this.predict.isArmed) {
                    // reconcile operates on raw bytes — the queue only holds single
                    // ASCII chars, so byte comparison is exact. `rest` is the
                    // unconsumed tail returned as the ORIGINAL Uint8Array so
                    // multibyte UTF-8 sequences split across WS chunks are NEVER
                    // decoded, preserving all non-ASCII output (codex P2 on #1223).
                    const { auth, rest } = this.predict.reconcile(data);
                    this.predict.sweep();
                    const hasAuth = auth.length > 0;
                    const hasRest = rest.length > 0;
                    if (!hasAuth && !hasRest) {
                        settle(); // fully consumed by prediction
                    } else if (hasAuth && !hasRest) {
                        this.terminal.write(auth, settle);
                    } else if (!hasAuth && hasRest) {
                        this.terminal.write(rest, settle);
                    } else {
                        // Write observations first, then the unconsumed tail.
                        // settle fires after the second write.
                        this.terminal.write(auth, () => this.terminal.write(rest, settle));
                    }
                    return prtn;
                }
            } else if (this.predict.pending > 0) {
                this.predict.reset(); // roll back on disable (codex #1223 P2)
            }
        }
        // Default / pass-through path.
        this.terminal.write(data, settle);
        return prtn;
    }

    /** Refit now and tell the PTY now. For discrete changes: zoom, font size, init. */
    handleResize() {
        const oldRows = this.terminal.rows;
        const oldCols = this.terminal.cols;
        this.customFit();
        if (oldRows !== this.terminal.rows || oldCols !== this.terminal.cols) {
            this.flushPtySize();
        }
        dlog("resize", `${this.terminal.rows}x${this.terminal.cols}`, `${oldRows}x${oldCols}`);
    }

    /**
     * Follow a live resize (ResizeObserver during a window or splitter drag):
     * refit the grid this frame, or a later one when other terminals already
     * used this frame's refits (`liveRefits`) — a column change on a long buffer
     * through a ~100 ms throttle — and tell the PTY once the size settles
     * (term-resize-policy.ts; SPEC_WINDOW_RESIZE_NO_PAINT_DELAY_2026_09_24.md §4.1).
     */
    handleResizeLive() {
        if (this.disposed) return;
        liveRefits.schedule(this, this.refitLive);
        this.schedulePtySize();
    }

    /** The resize a held fit owes: one, when the hold ends. */
    private resizeAfterHold = deferWhileSizesHeld(() => this.handleResizeLive());

    /**
     * Whether a fit must wait: during a pane drag's live reflow the pane has the size of a drop that may never
     * be made (pane-size-hold.ts). The observers already wait; this stops a fit that was queued just before the
     * drag from measuring in it. It is owed again when the hold ends.
     */
    private fitHeld(): boolean {
        if (!paneSizesHeld()) return false;
        this.resizeAfterHold();
        return true;
    }

    /** One live refit, run by `liveRefits` this frame or a later one, measured then. */
    private refitLive = () => {
        if (this.disposed || this.fitHeld()) return;
        const dims = this.proposeFit();
        if (!dims) return;
        const current = { cols: this.terminal.cols, rows: this.terminal.rows };
        const mode = liveRefit(dims, current, this.terminal.buffer.normal.length);
        if (mode === "now") this.applyFit(dims);
        else if (mode === "throttle") this.refitColsThrottled();
        if (mode !== "none") this.schedulePtySize();
    };

    /** Send the PTY its size once the resize settles (trailing). */
    private schedulePtySize() {
        if (this.ptySizeTimer != null) clearTimeout(this.ptySizeTimer);
        this.ptySizeTimer = setTimeout(() => {
            this.ptySizeTimer = null;
            this.flushPtySize();
        }, PTY_RESIZE_DEBOUNCE_MS);
    }

    /**
     * Send the PTY its current size now, if it differs from what it last heard.
     * Nothing goes out before init(): it sends the first size itself, and the
     * backend drops a size for a block with no controller yet.
     */
    private flushPtySize() {
        if (this.ptySizeTimer != null) {
            clearTimeout(this.ptySizeTimer);
            this.ptySizeTimer = null;
        }
        if (!this.hasResized) return;
        const size = { rows: this.terminal.rows, cols: this.terminal.cols };
        if (this.lastSentTermSize?.rows === size.rows && this.lastSentTermSize?.cols === size.cols) return;
        this.sendTermSize();
    }

    // ── Private helpers ────────────────────────────────────────────────

    private customFit() {
        const dims = this.proposeFit();
        if (dims) this.applyFit(dims);
    }

    /** The grid size that fits the container now, or null when it can't be measured. */
    private proposeFit(): { cols: number; rows: number } | null {
        const dims = this.fitAddon.proposeDimensions();
        // proposeDimensions can return {cols: NaN, rows: NaN} when the DOM cell measurement
        // fails (font not loaded, hidden container, zero pixel dimensions). The truthy check
        // alone doesn't catch this because the object exists — NaN < N is always false,
        // so it propagates through to terminal.resize() and corrupts the rendered grid.
        if (!dims || !Number.isFinite(dims.cols) || !Number.isFinite(dims.rows)) return null;
        const core = (this.terminal as any)._core;
        const cellWidth: number = core?._renderService?.dimensions?.css?.cell?.width ?? 0;
        noteCellSize(this.blockId, cellWidth, core?._renderService?.dimensions?.css?.cell?.height ?? 0);
        if (cellWidth > 0 && this.connectElem) {
            // FitAddon unconditionally subtracts a 14px scrollbar gutter from the available
            // width (`scrollback > 0 ? overviewRuler.width || 14 : 0`), leaving a permanent
            // dead lane to the right of the text
            // (docs/analysis/ANALYSIS_TERM_SCROLLBAR_GAP_ROOTCAUSE_2026_06_10.md). xterm 6's
            // scrollbar is a transform-driven OVERLAY (.xterm-scrollable-element > .scrollbar)
            // that floats over the content and reserves no layout, so that gutter is pure
            // waste. Recompute cols from the full container width to reclaim it. The overlay
            // scrollbar fades in over the rightmost column when there's scrollback and is
            // lifted above the link layer in term.scss so it stays clickable.
            const cs = getComputedStyle(this.connectElem); // perf:allow-layout-read — customFit runs on resize/init/refit, never the keystroke path
            const padX = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
            const availPx = this.connectElem.clientWidth - padX; // perf:allow-layout-read — resize/fit path, not per-keystroke
            dims.cols = Math.max(2, Math.floor(availPx / cellWidth));
        }
        return { cols: dims.cols, rows: dims.rows };
    }

    /** Resize the grid to `dims` if it differs, and paint it in the same frame (term-paint.ts). */
    private applyFit(dims: { cols: number; rows: number }) {
        if (resizeAndPaint(this.terminal, dims)) this.notePainted();
    }

    /** The WebGL context was lost and this terminal now draws with the DOM renderer. */
    private webglFellBack = false;
    /** The WebGL addon was loaded; open() creates its renderer, or fails to. */
    private webglRequested = false;

    /**
     * Record WebGL only once open() has created its canvas: the addon is loaded
     * before open(), and a WebGL2 renderer that fails to start there leaves the
     * terminal on the DOM renderer.
     */
    private recordRendererAfterOpen(canvas: HTMLCanvasElement | null | undefined) {
        if (!this.webglRequested) return;
        if (canvas) setTermRendererOf(this.blockId, { kind: "webgl", owner: this });
        else setTermRendererOf(this.blockId, { kind: "dom", why: "WebGL couldn't start for this terminal", owner: this });
    }

    /** The WebGL canvas, and its size when it was last painted here. */
    private glCanvas: HTMLCanvasElement | null = null;
    private paintedSize = { width: 0, height: 0 };

    private notePainted() {
        if (this.glCanvas) this.paintedSize = { width: this.glCanvas.width, height: this.glCanvas.height };
    }

    /**
     * xterm's WebGL renderer also resizes its canvas from its own
     * ResizeObserver, when the canvas's device-pixel size comes out different
     * from what it set (fractional cell sizes at a 125% display scale), and
     * that too empties the canvas and leaves the repaint to the next frame.
     * This observer, registered after xterm's, runs right after it in the same
     * frame and paints the rows before the frame is shown.
     */
    private repaintOnCanvasResize() {
        const canvas = this.terminal.element?.querySelector<HTMLCanvasElement>("canvas:not(.xterm-link-layer)");
        this.recordRendererAfterOpen(canvas);
        if (!canvas || typeof ResizeObserver === "undefined") return;
        this.glCanvas = canvas;
        this.paintedSize = { width: canvas.width, height: canvas.height };
        const observer = new ResizeObserver(() => {
            if (this.disposed) return;
            if (canvas.width === this.paintedSize.width && canvas.height === this.paintedSize.height) return;
            paintRows(this.terminal);
            this.notePainted();
        });
        // WebKit throws on the device-pixel box; the plain box still reports a resize.
        try {
            observer.observe(canvas, { box: "device-pixel-content-box" });
        } catch {
            observer.observe(canvas);
        }
        this.toDispose.push({ dispose: () => observer.disconnect() });
        this.hideCanvasWhileContextLost(canvas);
    }

    /**
     * While the canvas's WebGL context is lost, show the pane's own background
     * instead of the dead canvas. The page's limit of 16 contexts evicts the
     * oldest when terminals open quickly past it, and xterm waits 3 s for a
     * restore before this terminal falls back to the DOM renderer
     * (RCA_TERMINAL_WEBGL_CONTEXT_CAP_RELOAD_LOOP_2026_10_13.md); those panes
     * showed white meanwhile.
     */
    private hideCanvasWhileContextLost(canvas: HTMLCanvasElement) {
        const onLost = () => {
            canvas.style.visibility = "hidden";
            setTermRendererOf(this.blockId, { kind: "lost", why: "its WebGL context was lost; waiting 3 s for it back, then DOM", owner: this });
        };
        const onRestored = () => {
            // After the DOM fallback the canvas is detached; a late restore
            // must not claim the terminal is back on WebGL.
            if (this.webglFellBack) return;
            canvas.style.visibility = "";
            setTermRendererOf(this.blockId, { kind: "webgl", owner: this });
        };
        canvas.addEventListener("webglcontextlost", onLost);
        canvas.addEventListener("webglcontextrestored", onRestored);
        this.toDispose.push({
            dispose: () => {
                canvas.removeEventListener("webglcontextlost", onLost);
                canvas.removeEventListener("webglcontextrestored", onRestored);
            },
        });
    }

    private loadRendererAddon(useWebGl: boolean) {
        // Faint (SGR 2) text is a plain colour, not the flag the WebGL renderer draws on a black band (termfaint.ts).
        installFaintAsColour(this.terminal);
        // Linux used to default away from WebGL here (WebKitGTK-era workaround, back
        // when the Linux build ran on a WebKitGTK webview). That's moot post-CEF —
        // there is no WebKitGTK in this app anymore — and the real Linux GPU-backend
        // problem it was papering over (ANGLE defaulting to software Vulkan on VMware
        // guests) is now fixed properly at the host level via capability-probed ANGLE
        // backend selection (PR #1394, docs/specs/SPEC_LINUX_GPU_BACKEND_PRECEDENCE_2026_06_13.md).
        // WebGL is now the default on every platform; term:disablewebgl remains the
        // manual escape hatch (handled by the `else` branch below on any platform).
        if (WebGLSupported && useWebGl) {
            try {
                const webglAddon = new WebglAddon();
                this.toDispose.push(
                    webglAddon.onContextLoss(() => {
                        this.webglFellBack = true;
                        webglAddon.dispose();
                        console.warn("WebGL context lost, falling back to DOM renderer");
                        setTermRendererAtom("dom"); // GPU context lost → DOM fallback
                        setTermRendererOf(this.blockId, {
                            kind: "dom",
                            why: "its WebGL context was lost and not restored (too many terminals, or a GPU reset)",
                            owner: this,
                        });
                        // DOM renderer is active by default when no addon is loaded
                    })
                );
                this.terminal.loadAddon(webglAddon);
                setTermRendererAtom("webgl");
                // xterm creates the WebGL renderer in open(); recordRendererAfterOpen
                // says whether it did.
                this.webglRequested = true;
                if (!loggedWebGL) {
                    console.log("loaded webgl renderer!");
                    loggedWebGL = true;
                }
            } catch (e) {
                console.warn("WebGL renderer unavailable, using DOM renderer:", e);
                setTermRendererAtom("dom");
                setTermRendererOf(this.blockId, { kind: "dom", why: "WebGL couldn't start for this terminal", owner: this });
                if (!loggedWebGL) {
                    console.log("loaded DOM renderer (webgl fallback)!");
                    loggedWebGL = true;
                }
            }
        } else {
            // WebGL unsupported (GPU disabled) or disabled by setting — DOM renderer.
            setTermRendererAtom("dom");
            setTermRendererOf(this.blockId, {
                kind: "dom",
                why: useWebGl ? "WebGL isn't available on this machine" : "WebGL is turned off (term:disablewebgl)",
                owner: this,
            });
        }
    }

    private setupPasteHandler() {
        let pasteEventHandler = () => {
            this.pasteActive = true;
            setTimeout(() => {
                this.pasteActive = false;
            }, 30);
        };
        pasteEventHandler = pasteEventHandler.bind(this);
        this.connectElem.addEventListener("paste", pasteEventHandler, true);
        this.toDispose.push({
            dispose: () => {
                this.connectElem.removeEventListener("paste", pasteEventHandler, true);
            },
        });
    }

    /**
     * Writes a chunk that starts at `offset` in the stored output, leaving out what is already on screen. A chunk that
     * starts further on means output never reached this window: it is held while the gap is fetched. With `fill`
     * false (the fetch was just made) it is written as it is.
     */
    private writeAt(data: Uint8Array, offset: number | undefined, fill = true) {
        if (offset == null) {
            // Not in the stored output: shown, without counting toward how far into it the screen reaches.
            this.doTerminalWrite(data, this.streamEnd);
        } else if (offset === this.streamEnd) {
            this.doTerminalWrite(data, null);
        } else if (offset < this.streamEnd) {
            if (offset + data.length > this.streamEnd) this.doTerminalWrite(data.subarray(this.streamEnd - offset), null);
        } else if (fill) {
            this.heldData.push({ data, offset });
            void this.catchUp();
        } else {
            this.doTerminalWrite(data, offset + data.length);
        }
    }

    private flushHeldData(fill = true) {
        const held = this.heldData;
        this.heldData = [];
        for (const { data, offset } of held) {
            // A gap found part way starts a fetch: what follows waits for it.
            if (this.catchingUp) this.heldData.push({ data, offset });
            else this.writeAt(data, offset, fill);
        }
    }

    /**
     * Fetches what the stored output holds past what this terminal was given: what was written while the connection was
     * down, or dropped for a window that fell behind.
     */
    async catchUp(): Promise<void> {
        if (!this.loaded) return;
        if (this.catchingUp) {
            this.catchUpAgain = true;
            return;
        }
        this.catchingUp = true;
        const began = this.streamEnd;
        let fetched = false;
        try {
            do {
                this.catchUpAgain = false;
                const from = this.streamEnd;
                const { data, dataOffset } = await fetchMuxFile(this.blockId, TermFileName, from);
                if (data?.byteLength) {
                    const start = dataOffset ?? from;
                    // Past what was asked for when the stored output dropped its head.
                    if (start > this.streamEnd) this.doTerminalWrite(data, start + data.byteLength);
                    else this.writeAt(data, start, false);
                }
            } while (this.catchUpAgain);
            fetched = true;
        } catch (e) {
            console.warn("[term] could not fetch missed output", this.blockId, e);
        } finally {
            this.catchingUp = false;
            const nothing = fetched && this.streamEnd === began;
            // A held chunk past a gap asks for another fetch, which may have been read before the gap was stored.
            const again = fetched && !(nothing && this.fetchedNothing);
            this.fetchedNothing = nothing;
            this.flushHeldData(again);
        }
    }

    /**
     * `override`, when given, tells the backend PTY a size WITHOUT touching this
     * terminal's own rendered grid — used by the PSReadLine thaw above to deliver a
     * synthetic SIGWINCH pair with no visible resize (SPEC_AGENT_SHELL_PSREADLINE_THAW_VISIBLE_RESIZE_2026-08-14.md).
     * Every other call site omits it and keeps sending the terminal's actual current size.
     */
    private sendTermSize(override?: TermSize) {
        const termSize: TermSize = override ?? { rows: this.terminal.rows, cols: this.terminal.cols };
        this.lastSentTermSize = termSize;
        const wsCommand: SetBlockTermSizeWSCommand = {
            wscommand: "setblocktermsize",
            blockid: this.blockId,
            termsize: termSize,
        };
        sendWSCommand(wsCommand);
    }

    /**
     * Recover a terminal whose parser stopped consuming.
     *
     * An uncaught exception inside xterm's `parse()` aborts it mid-chunk and
     * leaves the pane dead — no render, no input, no error shown. A minifier bug
     * in xterm 6.0.0's DECRQM handler did exactly that
     * (docs/retro/retro-xterm-requestmode-minify-freeze-2026-09-17.md). That one
     * is fixed; this covers the class.
     *
     * `terminal.reset()` clears the parser's half-finished state, the resync sees
     * that the process still runs, and the stored output is read again, so the
     * scrollback comes back. Logged loudly: a pane that silently recovers still
     * hides a bug.
     */
    private checkParserWedge() {
        const now = Date.now();
        if (!wedge.shouldRecover(this.wedge, now)) return;
        console.error(
            `[term] parser wedged for block ${this.blockId} — ` +
            `${this.wedge.pending} write(s) unacknowledged for ` +
            `${now - this.wedge.lastSettleTs}ms. Resetting and resyncing.`
        );
        wedge.markRecovered(this.wedge, now);
        try {
            this.terminal.reset();
        } catch (e) {
            console.error("[term] reset during wedge recovery failed", e);
        }
        this.resyncController("parser-wedge").catch((e) =>
            console.error("[term] resync during wedge recovery failed", e)
        );
        void this.reloadAfterWedge();
    }

    /**
     * Reads the stored output into the reset screen. What arrives meanwhile is held. When the reload sticks the parser
     * too, the next recovery lands here again: it keeps the reset screen and leaves the saved screen as it was.
     */
    private async reloadAfterWedge(): Promise<void> {
        const recovery = this.wedge.lastRecoveryTs;
        if (!this.cacheStale) {
            this.cacheStale = true;
            this.loaded = false;
            this.ptyOffset = 0;
            this.streamEnd = 0;
            try {
                // A parser that stays stuck never finishes this: keys must not wait for it. Output stays held, so
                // what a slow reload writes still lands before what came after.
                const unblock = setTimeout(() => (this.keysDuringReload = true), wedge.WEDGE_TIMEOUT_MS);
                await this.loadInitialTerminalData().finally(() => clearTimeout(unblock));
                // A reload that was given up on says nothing about the screen now.
                if (this.wedge.lastRecoveryTs !== recovery) return;
                this.cacheStale = false;
            } catch (e) {
                console.error("[term] reload during wedge recovery failed", this.blockId, e);
            }
        }
        this.loaded = true;
        this.keysDuringReload = false;
        this.flushHeldData();
    }

    /** Asks srv for this pane's process: one that is not there is started, a running one is left alone. An ended one is
     *  started again too, unless `norespawn`. */
    async resyncController(reason: string, opts?: { norespawn: boolean }) {
        dlog("resync controller", this.blockId, reason);
        const tabId = atoms.staticTabId();
        const rtOpts: RuntimeOpts = { termsize: { rows: this.terminal.rows, cols: this.terminal.cols } };
        try {
            const send = () =>
                RpcApi.ControllerResyncCommand(TabRpcClient, {
                    tabid: tabId,
                    blockid: this.blockId,
                    rtopts: rtOpts,
                    ...opts,
                });
            await this.startWatch.run(send, opts?.norespawn);
        } catch (e) {
            console.log(`error controller resync (${reason})`, this.blockId, e);
        }
    }

    private async loadInitialTerminalData(): Promise<void> {
        let startTs = Date.now();
        const { data: cacheData, fileInfo: cacheFile } = await fetchMuxFile(this.blockId, TermCacheFileName);
        let ptyOffset = 0;
        if (cacheFile != null) {
            ptyOffset = cacheFile.meta["ptyoffset"] ?? 0;
            if (cacheData.byteLength > 0) {
                const curTermSize: TermSize = { rows: this.terminal.rows, cols: this.terminal.cols };
                const fileTermSize: TermSize = cacheFile.meta["termsize"];
                let didResize = false;
                if (
                    fileTermSize != null &&
                    (fileTermSize.rows != curTermSize.rows || fileTermSize.cols != curTermSize.cols)
                ) {
                    console.log("terminal restore size mismatch, temp resize", fileTermSize, curTermSize);
                    this.terminal.resize(fileTermSize.cols, fileTermSize.rows);
                    didResize = true;
                }
                this.doTerminalWrite(cacheData, ptyOffset);
                if (didResize) {
                    this.terminal.resize(curTermSize.cols, curTermSize.rows);
                }
            }
        }
        const { data: mainData, fileInfo: mainFile, dataOffset: mainOffset } = await fetchMuxFile(this.blockId, TermFileName, ptyOffset);
        console.log(
            `terminal loaded cachefile:${cacheData?.byteLength ?? 0} main:${mainData?.byteLength ?? 0} bytes, ${Date.now() - startTs}ms`
        );
        if (mainFile != null) {
            // These raw delta bytes carry no recorded width, so they are replayed at
            // the terminal's current geometry. init() now fits the terminal BEFORE
            // calling this, so "current" is the real container size rather than
            // xterm's 80x24 default — see the ordering comment in init().
            // The stored output is capped: when its head was dropped the body starts
            // past the offset asked for, and the end it reaches is still absolute.
            await this.doTerminalWrite(mainData, resumeOffsetAfterTrim(ptyOffset, mainOffset, mainData.byteLength));
        }
    }

    processAndCacheData() {
        if (this.cacheStale || this.dataBytesProcessed < MinDataProcessedForCache) {
            return;
        }
        const serializedOutput = this.serializeAddon.serialize();
        const termSize: TermSize = { rows: this.terminal.rows, cols: this.terminal.cols };
        console.log("idle timeout term", this.dataBytesProcessed, serializedOutput.length, termSize);
        fireAndForget(() =>
            services.BlockService.SaveTerminalState(this.blockId, serializedOutput, "full", this.ptyOffset, termSize)
        );
        this.dataBytesProcessed = 0;
    }

    private runProcessIdleTimeout() {
        const save = () => {
            if (this.disposed) return;
            this.processAndCacheData();
            this.runProcessIdleTimeout();
        };
        this.idleTimer = setTimeout(() => {
            if (typeof window.requestIdleCallback === "function") window.requestIdleCallback(save);
            else save();
        }, 5000);
    }
}
