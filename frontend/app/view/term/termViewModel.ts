// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { PaneVoiceHandle } from "@/app/hook/useVoiceInput";
import { t } from "@/app/i18n/i18n";
import { noteResolved, registerPaneCommandRunner, type RunResult } from "@/app/keybindings/app-api";
import { appHandleKeyDown } from "@/app/store/keymodel";
import { isChordActive, resolveKeyEvent } from "@/app/store/keymodel-dispatch";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { themeForSurface } from "@/app/store/surface-theme";
import { RpcApi } from "@/app/store/rpc-api";
import { sendWSCommand } from "@/app/store/ws";
import { makeFeBlockRouteId } from "@/app/store/rpc-router";
import { DefaultRouter, TabRpcClient } from "@/app/store/rpc-util";
import { TermRpcClient } from "@/app/view/term/term-rpc";
import { readText as clipboardReadText, writeText as clipboardWriteText } from "@/util/clipboard";
import {
    atoms,
    getConnStatusAtom,
    getOverrideConfigAtom,
    getSettingsKeyAtom,
    MOS,
} from "@/store/global";
import * as services from "@/store/services";
import * as keyutil from "@/util/keyutil";
import { boundNumber, createSignalAtom, stringToBase64 } from "@/util/util";
import type { SignalAtom } from "@/util/util";
import { createMemo, createSignal, type Accessor } from "solid-js";

// Ticks every 60 s so agentRuntimeLabel memos re-evaluate without waiting for a status event.
// globalThis survives HMR module re-evaluation — prevents duplicate interval leak.
const [nowMinute, setNowMinute] = createSignal(Math.floor(Date.now() / 60_000));
if ((globalThis as any).__nowMinuteInterval != null) clearInterval((globalThis as any).__nowMinuteInterval);
(globalThis as any).__nowMinuteInterval = setInterval(() => setNowMinute(Math.floor(Date.now() / 60_000)), 60_000);
import { resolveTermScrollSensitivity } from "./termscrollsensitivity";
import { computeTheme, DefaultTermTheme, termViewName } from "./termutil";
import { BlockInputSender } from "./block-input-sender";
import { TermWrap } from "./termwrap";
import { basicTermModels, termModels } from "./term-models";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { META_OSC_TITLE } from "@/app/store/meta-keys";

import type { BlockControllerRuntimeStatus } from "@/types/rpc/BlockControllerRuntimeStatus";
import { isNewerControllerStatus } from "./controller-status";
import type { ConnStatus } from "@/types/rpc/ConnStatus";
import { programKeepsRightClick } from "./term-mouse-mode";
/** The header's Start or Restart: a row of the pane's menu. */
function startRestartButton(icon: string, title: string, click: () => void): IconButtonDecl {
    return { elemtype: "iconbutton", icon, click, title };
}

/** What the Start or Restart row says, for a command or a shell in this state; null for a state with no row. */
function startRestartTitle(isCmd: boolean, status: string): string | null {
    if (status == "init") return t(isCmd ? "termView.startCommand" : "termView.startShell");
    if (status == "running") return t(isCmd ? "termView.commandRunning" : "termView.shellRunning");
    if (status == "done") return t(isCmd ? "termView.commandExited" : "termView.shellExited");
    return null;
}

/** The terminal's state behind its native pane tab (`terminalPaneTab`,
 *  term.tsx). */
class TermViewModel {
    viewType: string;
    connected: boolean;
    termRef: { current: TermWrap | null } = { current: null };

    /** A program in the terminal that asked for mouse reports (tmux with `mouse on`) gets the right-click; Shift opens the pane menu. */
    keepsRightClick = (e: MouseEvent): boolean => programKeepsRightClick(this.termRef.current?.terminal?.modes.mouseTrackingMode, e.shiftKey);
    /** The block's meta — the host context's, reactive. */
    meta: Accessor<MetaType | undefined>;
    /** Whether this tab's pane has focus (multi-input follows it). */
    isFocused: Accessor<boolean>;
    termMode: () => string;
    blockId: string;
    viewName: () => string;
    viewText: () => HeaderElem[];
    blockBg: () => MetaType;
    manageConnection: () => boolean;
    connStatus: () => ConnStatus;
    termRpcClient: TermRpcClient;
    fontSizeAtom: () => number;
    termZoomAtom: () => number;
    termThemeNameAtom: () => string;
    termTransparencyAtom: () => number;
    /** The theme's terminal palette follows this: the settled theme while on screen, held while dormant (spec §4.5). */
    surfaceTheme: Accessor<string>;
    scrollSensitivityAtom: () => number;
    endIconButtons: () => IconButtonDecl[];
    shellProcFullStatus: SignalAtom<BlockControllerRuntimeStatus>;
    shellProcStatus: () => string;
    shellProcStatusUnsubFn: () => void;
    isCmdController: () => boolean;
    isRestarting: SignalAtom<boolean>;
    agentRuntimeLabel: () => string | null;
    searchAtoms?: SearchAtoms;
    voiceHandle: () => PaneVoiceHandle;
    private unregisterModel: () => void;
    private unregisterCommands: () => void;
    private ctx: PaneTabHostContext;

    // A native pane tab (Pane Tab contract Phase 2c): built by `create(ctx)`
    // (term.tsx) in its own reactive root, so its memos are plain memos —
    // they used to be parked in the per-block atom cache to
    // outlive effect re-runs host rule 8 has since fixed. Its own block's
    // meta comes from, and goes to, the host context.
    constructor(ctx: PaneTabHostContext) {
        const blockId = ctx.blockId;
        this.ctx = ctx;
        this.viewType = "term";
        this.blockId = blockId;
        this.surfaceTheme = themeForSurface(ctx.visibility);
        this.meta = ctx.meta;
        this.isFocused = ctx.isFocused;
        this.termRpcClient = new TermRpcClient(blockId, this);
        DefaultRouter.registerRoute(makeFeBlockRouteId(blockId), this.termRpcClient);

        this.termMode = createMemo(() => this.meta()?.["term:mode"] ?? "term");

        this.isRestarting = createSignalAtom(false);
        this.viewName = createMemo(() => termViewName(this.meta()));

        this.isCmdController = createMemo(() => this.meta()?.controller == "cmd");

        this.shellProcFullStatus = createSignalAtom<BlockControllerRuntimeStatus>(null);

        this.shellProcStatus = createMemo(() => {
            const fullStatus = this.shellProcFullStatus();
            return fullStatus?.shellprocstatus ?? "init";
        });

        this.agentRuntimeLabel = createMemo(() => {
            nowMinute(); // re-evaluate every 60 s even without a status event
            const fullStatus = this.shellProcFullStatus();
            if (!fullStatus?.is_agent_pane) return null;
            if (fullStatus.shellprocstatus !== "running") return null;
            if (!fullStatus.spawn_ts_ms) return null;
            const elapsedMs = Date.now() - fullStatus.spawn_ts_ms;
            const elapsedHours = elapsedMs / 3_600_000;
            if (elapsedHours < 1) return null;
            const h = Math.floor(elapsedHours);
            const m = Math.floor((elapsedMs % 3_600_000) / 60_000);
            return `${h}h ${m}m`;
        });

        this.viewText = createMemo(() => {
            const rtn: HeaderElem[] = [];
            const isCmd = this.isCmdController();
            if (isCmd) {
                const blockMeta = this.meta();
                let cmdText = blockMeta?.["cmd"];
                let cmdArgs = blockMeta?.["cmd:args"];
                if (cmdArgs != null && Array.isArray(cmdArgs) && cmdArgs.length > 0) {
                    cmdText += " " + cmdArgs.join(" ");
                }
                rtn.push({
                    elemtype: "text",
                    text: cmdText,
                    noGrow: true,
                });
                const isRestarting = this.isRestarting();
                if (isRestarting) {
                    rtn.push({
                        elemtype: "iconbutton",
                        icon: "refresh",
                        iconColor: "var(--success-color)",
                        iconSpin: true,
                        title: t("termView.restartingCommand"),
                        noAction: true,
                    });
                } else {
                    const fullShellProcStatus = this.shellProcFullStatus();
                    if (fullShellProcStatus?.shellprocstatus == "done") {
                        if (fullShellProcStatus?.shellprocexitcode == 0) {
                            rtn.push({
                                elemtype: "iconbutton",
                                icon: "check",
                                iconColor: "var(--success-color)",
                                title: t("termView.commandSucceeded"),
                                noAction: true,
                            });
                        } else {
                            rtn.push({
                                elemtype: "iconbutton",
                                icon: "xmark",
                                iconColor: "var(--error-color)",
                                title: t("termView.exitCode", { code: String(fullShellProcStatus?.shellprocexitcode) }),
                                noAction: true,
                            });
                        }
                    }
                }
            }
            if (!isCmd) {
                const blockMeta = this.meta();
                const activity = blockMeta?.[META_OSC_TITLE] as string | undefined;
                if (activity && activity.length > 0) {
                    rtn.push({
                        elemtype: "text",
                        text: activity,
                        className: "term-activity",
                    });
                }
            }
            return rtn;
        });

        this.manageConnection = createMemo(() => {
            const isCmd = this.isCmdController();
            return !isCmd;
        });

        this.termThemeNameAtom = createMemo<string>(
            () => getOverrideConfigAtom(this.blockId, "term:theme")() ?? DefaultTermTheme
        );

        this.termTransparencyAtom = createMemo<number>(() =>
            boundNumber(getOverrideConfigAtom(this.blockId, "term:transparency")() ?? 0.5, 0, 1)
        );

        // term:scrollsensitivity has no per-block override (unlike
        // transparency/fontSize above) — it's intentionally global-only
        // (SPEC_TERMINAL_SCROLL_SENSITIVITY_SETTING_2026_08_31.md §4.1), so
        // this reads the plain setting, not getOverrideConfigAtom. Resolved
        // through the same shared function termwrap.ts's constructor and
        // AgentShellSubblock.tsx's own atom use, so a configured value means
        // the same thing everywhere (REPORT_TERMINAL_SCROLL_SENSITIVITY_NOT_LIVE_2026_09_22.md).
        this.scrollSensitivityAtom = createMemo<number>(() =>
            resolveTermScrollSensitivity(getSettingsKeyAtom("term:scrollsensitivity")())
        );

        this.blockBg = createMemo(() => {
            const fullConfig = atoms.fullConfigAtom();
            const surfaceTheme = this.surfaceTheme(); // see TermThemeUpdater
            const themeName = this.termThemeNameAtom();
            const termTransparency = this.termTransparencyAtom();
            const [_, bgcolor] = computeTheme(fullConfig, themeName, termTransparency, surfaceTheme);
            if (bgcolor != null) return { bg: bgcolor };
            return null;
        });

        this.connStatus = createMemo(() => {
            const connName = this.meta()?.connection;
            const connAtom = getConnStatusAtom(connName);
            return connAtom();
        });

        this.termZoomAtom = createMemo<number>(() => paneZoom(this.blockId, this.meta()));

        this.fontSizeAtom = createMemo<number>(() => {
            const meta = this.meta();
            const settingsFontSize = getSettingsKeyAtom("term:fontsize")();
            const connName = meta?.connection;
            const fullConfig = atoms.fullConfigAtom();
            const connFontSize = fullConfig?.connections?.[connName]?.["term:fontsize"];
            const baseFontSize = meta?.["term:fontsize"] ?? connFontSize ?? settingsFontSize ?? 15;
            if (typeof baseFontSize !== "number" || isNaN(baseFontSize) || baseFontSize < 4 || baseFontSize > 64) {
                return 15;
            }
            const effectiveFontSize = baseFontSize * this.termZoomAtom();
            return Math.max(4, Math.min(64, Math.round(effectiveFontSize)));
        });

        this.endIconButtons = createMemo(() => {
            const meta = this.meta();
            const shellProcStatus = this.shellProcStatus();
            const connStatus = this.connStatus();
            const isCmd = this.isCmdController();
            if (meta?.["controller"] != "cmd" && shellProcStatus != "done") return [];
            if (connStatus?.status != "connected") return [];
            const title = startRestartTitle(isCmd, shellProcStatus);
            if (title == null) return [];
            const iconName = shellProcStatus == "init" ? "play" : "refresh";
            return [startRestartButton(iconName, title, this.forceRestartController.bind(this))];
        });

        // Voice input handle — streams transcript characters into the
        // PTY via the same blockinput path that keystrokes use, so
        // xterm input modes (echo, line-buffered, etc.) are honored.
        // No interim preview: the terminal has no affordance for it.
        this.voiceHandle = () => ({
            appendFinal: (text: string) => {
                const inputdata64 = stringToBase64(text);
                const cmd: BlockInputWSCommand = {
                    wscommand: "blockinput",
                    blockid: this.blockId,
                    inputdata64,
                };
                sendWSCommand(cmd);
            },
            setInterim: () => { /* terminal has no preview affordance */ },
        });

        const initialShellProcStatus = services.BlockService.GetControllerStatus(blockId);
        initialShellProcStatus.then((rts) => {
            this.updateShellProcStatus(rts);
        });
        this.shellProcStatusUnsubFn = onMuxEvent(WpsEvent.ControllerStatus, (data) => {
                this.updateShellProcStatus(data);
            }, MOS.makeORef("block", blockId));

        // Last, once every field exists: registering notifies readers of
        // this block (the pane chrome's runtime badge, multi-input), which
        // then read those fields (ReAgent P1 on #3807).
        this.unregisterModel = termModels.register(blockId, this);
        // MuxAPI's RunCommand/PressKeys: the same commands as the keys,
        // with a guard on paste (agents are first-class, with protections).
        this.unregisterCommands = registerPaneCommandRunner(
            blockId,
            (command) => (command === "term:paste" ? this.agentPaste() : this.runTermCommand(command)),
            async (command) => (command === "term:paste" ? this.pasteKeyRefusal() : undefined)
        );
    }

    isBasicTerm(): boolean {
        return this.meta()?.controller !== "cmd";
    }

    /** Writes this terminal's own block meta. */
    setMeta(patch: MetaType): Promise<void> {
        return this.ctx.setMeta(patch);
    }

    /** xterm's own selection, which survives the right-click that clears
     *  the page's (the pane menu's Copy). */
    getSelection(): string {
        return this.termRef.current?.terminal?.getSelection() ?? "";
    }

    paste(text: string) {
        this.termRef.current?.paste(text);
    }

    multiInputHandler(data: string) {
        const tvms = basicTermModels().filter((tvm) => tvm != this);
        if (tvms.length == 0) return;
        for (const tvm of tvms) {
            tvm.sendDataToController(data);
        }
    }

    // Ordered, paced blockinput sender (chunks large pastes, serializes input
    // behind an in-flight chunked paste). Shared with the agent pane's shell
    // drawer — see block-input-sender.ts. Created lazily: blockId is assigned
    // in the constructor, after field initializers have run.
    private _inputSender: BlockInputSender | null = null;

    sendDataToController(data: string) {
        (this._inputSender ??= new BlockInputSender(this.blockId)).send(data);
    }

    triggerRestartAtom() {
        this.isRestarting._set(true);
        setTimeout(() => {
            this.isRestarting._set(false);
        }, 300);
    }

    updateShellProcStatus(fullStatus: BlockControllerRuntimeStatus) {
        if (fullStatus == null) return;
        if (isNewerControllerStatus(this.shellProcFullStatus(), fullStatus)) {
            this.shellProcFullStatus._set(fullStatus);
        }
    }

    dispose() {
        this.unregisterModel();
        this.unregisterCommands();
        DefaultRouter.unregisterRoute(makeFeBlockRouteId(this.blockId));
        if (this.shellProcStatusUnsubFn) {
            this.shellProcStatusUnsubFn();
        }
    }

    giveFocus(): boolean {
        if (this.searchAtoms && this.searchAtoms.isOpen()) {
            console.log("search is open, not giving focus");
            return true;
        }
        let termMode = this.termMode();
        if (termMode == "term") {
            if (this.termRef?.current?.terminal) {
                this.termRef.current.terminal.focus();
                return true;
            }
        }
        return false;
    }

    handleTerminalKeydown(event: KeyboardEvent): boolean {
        const muxEvent = keyutil.adaptFromReactOrNativeKeyEvent(event);
        if (muxEvent.type != "keydown") return true;
        if (keyutil.checkKeyPressed(muxEvent, "Shift:Enter")) {
            const shiftEnterNewlineAtom = getOverrideConfigAtom(this.blockId, "term:shiftenternewline");
            const shiftEnterNewlineEnabled = shiftEnterNewlineAtom() ?? false;
            if (shiftEnterNewlineEnabled) {
                this.sendDataToController("\u001b\n");
                event.preventDefault();
                event.stopPropagation();
                return false;
            }
        }
        const shellProcStatus = this.shellProcStatus();
        // Enter is Retry's key: the terminal keeps Tab, so the button is out of the keyboard's reach. Only with no
        // shell running, so nothing typed is taken from one.
        const term = this.termRef.current;
        const startFailed = term?.startWatch?.problem?.kind === "failed";
        if (startFailed && shellProcStatus != "running" && keyutil.checkKeyPressed(muxEvent, "Enter")) {
            void term.resyncController("retry");
            event.preventDefault();
            return false;
        }
        if (shellProcStatus == "done" && keyutil.checkKeyPressed(muxEvent, "Enter")) {
            this.forceRestartController();
            return false;
        }
        // The shortcut table decides (keybindings/defaults.ts): a terminal
        // takes only its skip-list bindings and its own copy / paste / clear;
        // every other key goes to the shell. A pending chord's second key
        // goes to the dispatcher.
        const resolved = resolveKeyEvent(muxEvent, {
            terminalFocus: true,
            textInputFocus: false,
            textInputFilled: false,
            viewType: "term",
            docTabsHost: false,
            agentMessageUp: false,
            agentMessageDown: false,
        });
        const consume = () => {
            event.preventDefault();
            event.stopPropagation();
            return false;
        };
        const command = resolved?.row.command;
        if (command && this.runTermCommand(command)) {
            noteResolved(command, "term");
            return consume();
        }
        if ((resolved != null || isChordActive()) && appHandleKeyDown(muxEvent)) {
            return consume();
        }
        // The shell's key. xterm still handles it (return true);
        // stopPropagation keeps the app's document listener off it.
        event.stopPropagation();
        return true;
    }

    /**
     * Why an agent may not paste now, or undefined. A line break in the
     * clipboard runs that line unless the shell turned on bracketed paste, and
     * an agent can't see what's on the clipboard the way a user can.
     */
    async pasteRefusal(): Promise<string | undefined> {
        const terminal = this.termRef.current?.terminal;
        if (!terminal) return "the terminal isn't ready";
        if (terminal.modes.bracketedPasteMode) return undefined;
        const text = await clipboardReadText().catch(() => "");
        return /[\r\n]/.test(text)
            ? "the clipboard has a line break and this shell hasn't turned on bracketed paste, so pasting would run that line; paste one line, or run the commands with the Shell tool"
            : undefined;
    }

    /** Why an agent may not press the paste key: the key pastes as the person's does, into every terminal. */
    async pasteKeyRefusal(): Promise<string | undefined> {
        if (this.termRef.current?.multiInputCallback) {
            return "multi-input is on, so the paste key would paste into every terminal; UI's command action with term:paste pastes into this one only";
        }
        return this.pasteRefusal();
    }

    async agentPaste(): Promise<RunResult> {
        const why = await this.pasteRefusal();
        if (why) return { ran: false, reason: `term:paste: ${why}` };
        clipboardReadText()
            .then((text) => this.termRef.current?.pasteHere(text))
            .catch((e) => console.log("clipboard read failed", e));
        return { ran: true };
    }

    /** The terminal's own commands, run by its keys and by MuxAPI's RunCommand. */
    runTermCommand(command: string): boolean {
        switch (command) {
            case "term:copy": {
                const sel = this.termRef.current?.terminal.getSelection();
                clipboardWriteText(sel).catch((e) => console.log("clipboard write failed", e));
                return true;
            }
            case "term:paste":
                clipboardReadText()
                    .then((text) => {
                        this.termRef.current?.paste(text);
                    })
                    .catch((e) => console.log("clipboard read failed", e));
                return true;
            case "term:clear":
                this.termRef.current?.terminal?.clear();
                return true;
        }
        return false;
    }

    forceRestartController() {
        if (this.isRestarting()) return;
        this.triggerRestartAtom();
        const termsize = {
            rows: this.termRef.current?.terminal?.rows,
            cols: this.termRef.current?.terminal?.cols,
        };
        const send = () =>
            RpcApi.ControllerResyncCommand(TabRpcClient, {
                tabid: atoms.staticTabId(),
                blockid: this.blockId,
                forcerestart: true,
                rtopts: { termsize: termsize },
            });
        // Through the terminal's start watch, so a restart from here replaces or clears its start notice too.
        const watch = this.termRef.current?.startWatch;
        const prtn = watch ? watch.run(send) : send();
        prtn.catch((e) => console.log("error controller resync (force restart)", e));
    }
}

export { TermViewModel };
