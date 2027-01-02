// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SolidJS migration: all Jotai/React types replaced with SolidJS equivalents.

import type { PaneVoiceHandle } from "@/app/hook/useVoiceInput";
import type { HostKey } from "@/app/keybindings/host-keys";
import type { MenuKey } from "@/app/keybindings/menu-keys";
import type { HealthPayload } from "@/app/store/health-signals";
import type { NodeModel } from "@/layout/index";
import type { SignalAtom } from "@/util/util";
import type { Placement } from "@floating-ui/dom";
import type { Accessor, JSX } from "solid-js";

declare global {
    /** What the host's `focus_window` did (`ui_tasks/focus.rs`). `found` false: no window has that label.
     *  `restored`: it was minimized. `moved`: it was off every display and was brought onto one.
     *  `timed_out`: the host did not answer in time and nothing is known. */
    type FocusWindowResult = {
        found: boolean;
        raised: boolean;
        restored: boolean;
        moved: boolean;
        foreground: boolean;
        timed_out?: boolean;
        held_main_shown?: boolean;
    };

    /** This build's version (package.json), set by vite.config.ts `define`. */
    const __AGENTMUX_VERSION__: string;

    // All atoms are now SolidJS Accessors (call as function to read reactive value).
    // For writable atoms use SignalAtom (also callable, plus ._set()).
    type GlobalAtomsType = {
        clientId: Accessor<string>;
        client: Accessor<Client>;
        uiContext: Accessor<UIContext>;
        muxWindow: Accessor<MuxWindow>;
        workspace: Accessor<Workspace>;
        fullConfigAtom: Accessor<FullConfigType>;
        settingsAtom: Accessor<SettingsType>;
        hasCustomAIPresetsAtom: Accessor<boolean>;
        tabAtom: Accessor<Tab>;
        staticTabId: Accessor<string>;
        activeTabId: Accessor<string>;
        isFullScreen: Accessor<boolean>;
        controlShiftDelayAtom: Accessor<boolean>;
        updaterStatusAtom: Accessor<UpdaterStatus>;
        typeAheadModalAtom: Accessor<TypeAheadModalType>;
        modalOpen: Accessor<boolean>;
        allConnStatus: Accessor<import("@/types/rpc/ConnStatus").ConnStatus[]>;
        flashErrors: Accessor<FlashErrorType[]>;
        notifications: Accessor<NotificationType[]>;
        notificationPopoverMode: Accessor<boolean>;
        reinitVersion: Accessor<number>;
        isTermMultiInput: Accessor<boolean>;
        backendStatusAtom: Accessor<"connecting" | "running" | "crashed">;
        lanInstancesAtom: Accessor<import("@/types/rpc/LanInstance").LanInstance[]>;
    };

    type WritableMuxObjectAtom<T extends MuxObj> = SignalAtom<T>;

    type ThrottledValueAtom<T> = SignalAtom<T>;

    type AtomWithThrottle<T> = {
        currentValueAtom: Accessor<T>;
        throttledValueAtom: ThrottledValueAtom<T>;
    };

    type DebouncedValueAtom<T> = SignalAtom<T>;

    type AtomWithDebounce<T> = {
        currentValueAtom: Accessor<T>;
        debouncedValueAtom: DebouncedValueAtom<T>;
    };

    type TabLayoutData = {
        /** The currently-rendered block for this leaf. Always kept in sync
         *  with `activeBlockId` when `blockStack` is non-empty. */
        blockId: string;
        /** In-pane tabs (SPEC_PANE_TAB_STRIP_AGENT_TERMINAL_2026_07_20.md
         *  §4.3): every blockId hosted by this leaf, ordered; absent/empty
         *  means "no stack, just `blockId`" — 100% back-compat with every
         *  layout written before this field existed. */
        blockStack?: string[];
        /** The active member of `blockStack`. Unused when `blockStack` is
         *  absent/empty. */
        activeBlockId?: string;
    };

    type AgentMuxInitOpts = {
        tabId: string;
        clientId: string;
        windowId: string;
        activate: boolean;
        primaryTabStartup?: boolean;
    };

    /**
     * What the host the frontend is running in can do. The CEF desktop host
     * can do all of it; any other host (a test harness, a plain browser)
     * reports what it lacks, and UI for a missing capability hides itself
     * instead of calling a host command that isn't there.
     * docs/specs/SPEC_HOST_API_SEAM_2026_09_26.md
     */
    type HostCaps = {
        /** More than one native window: open/focus/list windows. */
        multiWindow: boolean;
        /** Tear a tab or pane off into its own native window; cross-window drag. */
        tearOff: boolean;
        /** Browser panes (native CEF child browsers). */
        nativeBrowserPane: boolean;
        /** Browser panes whose page runs in a browser on the server and is streamed (the web UI of a headless server). */
        streamedBrowserPane: boolean;
        /** Native open/save file dialogs, and showing a file in the system's file manager. */
        nativeDialogs: boolean;
        /** In-app update check and install. */
        updater: boolean;
        /** Start at login (OS login entry). */
        autostart: boolean;
        /** System tray icon and menu. */
        tray: boolean;
        /** Detect and install provider CLIs on this machine. */
        localCliInstall: boolean;
        /** Run a provider CLI's login itself (`runCliLogin`).
         *  Without it, logins run through srv (`auth.*`):
         *  docs/specs/SPEC_PROVIDER_LOGIN_THROUGH_SRV_2026_10_09.md. */
        hostLogin: boolean;
        /** Window transparency and opacity. */
        windowTransparency: boolean;
        /** Custom title bar and window controls (minimize/maximize/close, drag). */
        nativeWindowChrome: boolean;
        /** Files dragged in from the OS arrive with real local paths. */
        nativeFileDrop: boolean;
        /** Keep a floating pane above every window of this instance (the header tack).
         *  SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27. */
        floatingAlwaysOnTop: boolean;
        /** The host measures the machine and pushes the performance signals itself (`health-signal`,
         *  `getHealthSignals`: low RAM, low page file, low disk space). Without it the page works the low-disk
         *  notice out from the system info it already receives (statusbar/low-disk.ts). */
        hostHealthSignals: boolean;
    };

    /** Host-mediated approvals (the approval windows) and the Vault's file steps. */
    type ApprovalHostApi = {
        decideCredential(approvalId: string, approve: boolean): Promise<void>;
        /** Questions still open for a pane, drawn if the view mounts after the event. */
        pendingCredential?(blockId: string): Promise<unknown>;
        /** SSH questions still open in panes, drawn by a window that loads while one waits. */
        pendingSsh?(): Promise<unknown>;
        /** Answer an SSH approval: consent, or ssh's own prompt (`text` for a secret one). */
        decideSsh(approvalId: string, approve: boolean, text: string, checkbox: boolean): Promise<void>;
        /** Answer a browser pane's banner: a hand-off (`done`) or an approval
         *  (`approve`), or `cancel`. Relayed by the host, which srv trusts and
         *  agents can't impersonate. SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.6.
         *  `handoff` is how a hand-off's Done was given (seconds since the card
         *  appeared, whether the page had changed): relayed so the agent is told. */
        decideBrowserAttention(
            blockId: string,
            id: string,
            decision: "done" | "approve" | "approve_always" | "approve_ask" | "cancel" | "give_back",
            handoff?: { seconds: number; changed: boolean },
        ): Promise<void>;
        /** The person's Bypass (`on`) or End bypass in an agent-driven browser
         *  pane's header. `agent` and `origins` are what the confirmation
         *  showed: srv grants only if they still hold, else rejects with why.
         *  Relayed by the host, which srv trusts and agents can't impersonate.
         *  SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §5. */
        setBrowserBypass?(
            blockId: string,
            args: { on: boolean; minutes?: number; agent?: string; origins?: string[] },
        ): Promise<void>;
        /** The person's Pause (`paused`) or Resume in an agent-driven browser
         *  pane's header. Relayed by the host, which srv trusts and agents
         *  can't impersonate, so no agent can resume itself. */
        setBrowserPaused?(blockId: string, paused: boolean): Promise<void>;
        /** Answer a widget's install prompt: approve exactly the package version
         *  (`hash`) the user was shown, or cancel. Relayed by the host, which srv
         *  trusts and agents can't impersonate. SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8.3. */
        /** `shown` is the kind and permissions the prompt listed; an approval without them is refused. */
        decideWidget(id: string, hash: string, approve: boolean, signer?: string, shown?: { kind: string; permissions: string[] }): Promise<void>;
        /** Answer a pack's question: install exactly the version (`hash`) and signer the person was shown, or cancel. */
        decidePack(id: string, question: string, hash: string, approve: boolean, signer?: string): Promise<void>;
        /** Remove an installed pack, keeping or deleting what its panes saved. */
        removePack(id: string, deleteData: boolean): Promise<void>;
        /** Answer an agent's request to upgrade AgentMux: Upgrade now (for
         *  exactly the `version` the prompt showed) or Later. Relayed by the
         *  host, which srv trusts and agents can't impersonate.
         *  SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md §5.1. */
        decideUpgrade?(id: string, version: string, accept: boolean): Promise<void>;
        /** The user's answer to an agent's request to drive a native app: `timed`, `session` or `deny`. */
        decideDesktop?(id: string, choice: "timed" | "session" | "deny"): Promise<void>;
        /** The user's Stop for the agent in this pane: its desktop grants end. */
        stopDesktop?(blockId: string): Promise<void>;
        /** Prove this window's websocket connection is the operator's: hand the
         *  host the `nonce` srv issued over it (`operator.challenge`), and the
         *  host vouches for it with its own token, which agents never see.
         *  Operator-only RPCs are refused until then. */
        attestOperator?(nonce: string): Promise<void>;
        /** The version panel's Download, Upgrade & restart (`now`: Restart now)
         *  and Cancel. Relayed by the host, which srv trusts and agents can't
         *  impersonate; answers srv's update status after the action. */
        appUpdate?(action: "download" | "restart" | "cancel" | "dismiss_notice", now?: boolean): Promise<unknown>;
        /** A Microsoft Store install: ask the Store to download the update (nothing is installed or asked of the person);
         *  `fallback` means open the Store page instead; `downloaded` means it is here and `storeUpdateRestart` installs it.
         *  While it runs the host sends `store-update-progress` events (`AppApi.listen`). */
        storeUpdate?(): Promise<{ outcome: "downloaded" | "installed" | "canceled" | "none" | "fallback"; message: string }>;
        /** A Microsoft Store install with a downloaded update: install it now. The host raises this window, arranges AgentMux
         *  to be opened again, then asks the Store (silently when the Store allows it, else through the Store's own window,
         *  while this call stays open and the host sends `store-update-progress` events with phase `asking`). Normally the
         *  call never returns: Windows closes AgentMux for the swap. Only a click in this app's own window reaches it.
         *  `ok` false says why nothing was closed; `canceled` means the person said no in the Store's window. */
        storeUpdateRestart?(): Promise<{ ok: boolean; canceled?: boolean; message: string }>;
        /** Who a Store restart interrupts: the agents in the middle of a turn (by name) and how many agents there are. */
        storeUpdateWorking?(): Promise<{ working: string[]; agents: number }>;
        /** Bring this window to the front, so the Store's own prompt (owned by it) comes forward with it. */
        storeUpdateRaise?(): Promise<boolean>;
        /** A Microsoft Store install: whether the Store itself lists an update (nothing is installed); `version` is the Store package's version when it does (empty if unreadable); `no_answer` means it never answered, `unknown` says why it couldn't be asked. */
        storeUpdateCheck?(): Promise<{ state: "available" | "none" | "no_answer" | "unknown"; message: string; version?: string }>;
        /** What the Store's last install left: the app came back `updated`, or `stayed` on the version the Store closed it on. */
        storeUpdateCameBack?(): Promise<{ state: "none" | "updated" | "stayed"; from: string; target: string; reopen_failed?: boolean }>;
        /** Forget the key a widget publisher is pinned to (Settings → Widgets),
         *  relayed by the host like an approval: forgetting lets another key pin
         *  that publisher. SPEC_WIDGET_SHARING_2026_10_10.md §2.3. */
        forgetWidgetKey?(publisher: string): Promise<void>;
        /** Remembered browser sign-ins for Settings. With `forget`, clear that one and return what remains.
         *  The host asks; the password is not in the answer. Absent where the host has no browser sign-ins. */
        rememberedSignins?(args: {
            forget?: boolean;
            profile?: string;
            origin?: string;
            realm?: string;
            proxy?: boolean;
        }): Promise<{
            signins?: { profile: string; origin: string; realm: string; proxy: boolean; masked_username: string }[];
        }>;
        /** One of the Vault pane's operations (`list`, `create`, `update`,
         *  `delete`, `decline_request`, `activity`, `kept`), relayed by the
         *  host, which srv trusts and agents can't impersonate. Answers srv's
         *  `data`. SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.4. */
        vault?(op: string, args?: Record<string, unknown>): Promise<unknown>;
        /** The DeepSeek key from a page with no host: sent as `vault.deepseek_key` over the page's own connection, which
         *  srv takes only from the person's window. It creates that one entry (the DeepSeek API key's, and no
         *  other), answers or declines the agent's request for it, and reads that request back when it is waiting.
         *  Never an entry, and never a value. Absent in the desktop app, where `vault` does everything. Task #49948. */
        vaultKey?(args: { op?: "save" | "decline" | "request"; key?: string; request_id?: string }): Promise<{ id?: string; declined?: boolean; requests?: unknown }>;
        /** A Google account panel's operation (`account`, `set`), relayed to srv as the host so no agent can grant itself access. */
        google?(op: string, args?: Record<string, unknown>): Promise<unknown>;
        /** One of the pairing panels' actions (list, ask, accept, code, share, unpair, ...), made by the person: the host relays it to srv, which
         *  refuses it from an agent. SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md 4.4. */
        lanPairing?(args: Record<string, unknown>): Promise<unknown>;
        /** Show one Vault value: the host has the OS (Windows Hello) confirm the
         *  person, then fetches it from srv. Rejects "cancelled" if they dismiss it. */
        vaultReveal?(args: { id: string; part: string; label: string }): Promise<unknown>;
        /** Copy one Vault value on the host (it never reaches the page) and clear
         *  the clipboard 30 s later. Answers `{ clears_in_secs }`. */
        vaultCopy?(args: { id: string; part: string; label: string }): Promise<unknown>;
        /** The first step of Reveal and Copy: the host asks the system to confirm the person (Windows, macOS), or
         *  answers what the Vault's own panel asks (Linux). Answers `{ way, confirmed, set?, wait_secs? }`. */
        vaultConfirmBegin?(args: { id: string; part: string; action: "revealed" | "copied" | "exported"; label: string }): Promise<unknown>;
        /** The panel's answer (the Vault passphrase, typed twice when it is being set). Answers `{ confirmed, wrong?, free?, wait_secs? }`. */
        vaultConfirmAnswer?(args: { id: string; part: string; action: "revealed" | "copied" | "exported"; passphrase: string; repeat?: string }): Promise<unknown>;
        /** What confirms the person on this computer, for Settings and the pane's note. */
        vaultConfirmStatus?(): Promise<unknown>;
        /** Settings' Change passphrase and Forgot it. */
        vaultConfirmPassphrase?(args: { op: "change" | "forgot" | "forgot_cancel" | "reset"; old?: string; new?: string; repeat?: string }): Promise<unknown>;
        /** Export the Vault to a `.vault` file: the host asks where to save, then srv
         *  writes it encrypted to `passphrase`. Answers `{ count, file_name }`, or
         *  `{ cancelled: true }`. `links_only` writes a `.vault` file of the linked entries
         *  alone, with no value in it. */
        vaultExport?(args: { ids?: string[]; passphrase?: string; default_name?: string; format?: "vault" | "kdbx" | "csv" | "json"; links_only?: boolean; pick_id?: string; confirmed?: boolean; cancel?: boolean }): Promise<unknown>;
        /** Back up the Vault key to a `.vaultkey` file: with no `pick_id` the host asks where to
         *  save and answers the place; with one and the passphrase srv writes the backup there. */
        vaultKeyBackup?(args: { passphrase?: string; default_name?: string; pick_id?: string; cancel?: boolean }): Promise<unknown>;
        /** Restore the Vault key from a `.vaultkey` backup: with no `pick_id` the host asks which
         *  file; with one and the passphrase srv checks it against the sealed data and installs it. */
        vaultKeyRestore?(args: { pick_id?: string; passphrase?: string; cancel?: boolean }): Promise<unknown>;
        /** Import from a `.vault` file: with no `pick_id` the host asks which file;
         *  with one it reads the same file again with `passphrase`. */
        vaultImport?(args: { pick_id?: string; passphrase?: string; mapping?: unknown; choose_key_file?: boolean; clear_key_file?: boolean }): Promise<unknown>;
        /** Delete the file picked for an import, after the person pressed Delete the file. */
        vaultImportDelete?(args: { pick_id: string }): Promise<unknown>;
    };

    /** A rectangle in CSS pixels. */
    type HostRect = { x: number; y: number; width: number; height: number };

    /**
     * Browser panes: native browsers the host draws over a placeholder in the
     * page. Only meaningful when `HostCaps.nativeBrowserPane` is true.
     * Events (`browser-pane-*`, `pane-media-*`) arrive through `AppApi.listen`.
     */
    /** One address bar suggestion (crates/cef browser_panes/autocomplete.rs). */
    type BrowserAutocompleteMatch = {
        contents: string;
        description: string;
        /** Where choosing it goes: a page, or a search results URL. */
        url: string;
        fill_into_edit: string;
        /** Appended after the typed text when this is the default match. */
        inline_autocompletion: string;
        /** Chrome's match type, e.g. `history-url`, `search-suggest`. */
        type: string;
        provider: string;
        relevance: number;
        allowed_to_be_default: boolean;
    };

    type BrowserAutocompleteResult = { supported: boolean; matches: BrowserAutocompleteMatch[] };

    /** What the host's input owner says about a window: whether it is active,
     *  and who has its keyboard (`null`: not known yet). */
    type InputOwnerReport = {
        active: boolean;
        keys: "app" | "pane" | "elsewhere" | null;
        block_id: string | null;
        /** Reports are numbered in the order the host made them. */
        n: number;
    };

    /** What the hibernation check does about the page's `beforeunload`: look for a listener only (the
     *  default, runs nothing), ask the listeners unless the page's other facts decide (`unless_decided`:
     *  runs the page's handlers), or look for nothing (`skip`: `beforeunload` is then false). */
    type BrowserHandlerRuns = "listener" | "unless_decided" | "skip";
    /** A page's state for the hibernation check: `live: false` when it has no page. */
    type BrowserHibernationCheck = {
        live: boolean;
        media?: boolean;
        edited?: boolean;
        beforeunload?: boolean;
        /** `beforeunload` is true because it could not be told (a failed call, an unreadable frame), not because a handler prompts. */
        beforeunload_unsure?: boolean;
        /** Closing the pane would show the page's "Leave site?": a listener, on a page the person used. */
        leave_prompt?: boolean;
        devtools?: boolean;
    };

    type BrowserPaneHostApi = {
        /** `opts.allowedOrigins`: the pane's site list (`browser:allowed_origins`), so the
         *  host has it before the first load (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md §6).
         *  `opts.identity`: the jar it browses as (`browser:identity`,
         *  SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §6). */
        create(
            blockId: string,
            url: string,
            windowLabel: string,
            rect: HostRect,
            opts?: { allowedOrigins?: string[]; identity?: string }
        ): Promise<void>;
        resize(blockId: string, rect: HostRect): Promise<void>;
        /**
         * Move several of this window's panes in one step; resolves once they have moved.
         * `order` lets the host drop a pane's rect that a newer batch already replaced.
         */
        setRects(
            windowLabel: string,
            rects: ({ blockId: string } & HostRect)[],
            order?: { epoch: number; seq: number },
        ): Promise<void>;
        close(blockId: string, windowLabel: string): Promise<void>;
        navigate(blockId: string, url: string): Promise<void>;
        /** Chrome's address bar suggestions for `text` in the pane's profile
         *  (browser_panes/autocomplete.rs). Absent on hosts without native panes;
         *  `supported: false` on a libcef without the API. `searchSuggestions`:
         *  also ask the default search engine (`browser:searchsuggestions`). */
        autocomplete?(blockId: string, text: string, searchSuggestions: boolean): Promise<BrowserAutocompleteResult>;
        /** What the pane's page is doing that a hibernation would lose
         *  (browser_api/hibernation.rs). Absent on hosts without it. */
        hibernationCheck?(blockId: string, beforeunload?: BrowserHandlerRuns): Promise<BrowserHibernationCheck>;
        /** Discard the pane's page in place, ask whether it is, or load it
         *  again (browser_panes/discard.rs). `supported: false` on a libcef
         *  without the Discard API: the caller closes and recreates instead. */
        discard?(blockId: string, op: "discard" | "is_discarded" | "load"): Promise<{ supported: boolean; ok: boolean }>;
        /** Freeze the pane's page (no script, no timers) or let it run again
         *  (browser_api/hibernation.rs). False when it has no page. */
        setFrozen?(blockId: string, frozen: boolean): Promise<boolean>;
        /** The host's memory pressure level (memory_pressure.rs). */
        memoryPressure?(): Promise<"normal" | "warn" | "critical">;
        /** The memory (bytes) each of these browser panes holds in renderers of its own, by block id; a pane
         *  with no figure is missing. All panes when none are named. Empty where the host can't tell (Linux). */
        paneMemory?(blockIds?: string[]): Promise<Record<string, number>>;
        /** Bring a popup window a pane's page opened (`popup-…`) to the front. */
        showPopup(popupId: string): Promise<void>;
        /** Close a popup window a pane's page opened. */
        closePopup(popupId: string): Promise<void>;
        /** Take a popup window an agent took over back from that agent; the window stays open. */
        takeBackPopup(popupId: string): Promise<void>;
        goBack(blockId: string): Promise<void>;
        goForward(blockId: string): Promise<void>;
        reload(blockId: string): Promise<void>;
        /** Stop the page's load (the toolbar's Reload turns into Stop while it loads). */
        stop(blockId: string): Promise<void>;
        /** Search the pane's page for `text` (Ctrl/Cmd+F): the host highlights the matches and answers with
         *  `browser-pane-find-result` events (count, current match). `findNext`: step to the next or previous
         *  match of the same text (`forward`); otherwise a new search from the top. Empty text ends the search. */
        find(blockId: string, text: string, opts?: { forward?: boolean; matchCase?: boolean; findNext?: boolean }): Promise<void>;
        /** End the search in the pane's page; `clearSelection` drops the current match's selection too. */
        stopFind(blockId: string, clearSelection?: boolean): Promise<void>;
        /** Stop a running download of the pane (the strip's Cancel); an id the host no longer holds does nothing. */
        cancelDownload(blockId: string, downloadId: number): Promise<void>;
        /** Save a link or an image of the page (the right-click menu): starts a download of `url` through the pane's
         *  download handler. The host refuses an address that isn't http, https, blob or data. */
        startDownload(blockId: string, url: string): Promise<void>;
        focus(blockId: string): Promise<void>;
        cut(blockId: string): Promise<void>;
        copy(blockId: string): Promise<void>;
        paste(blockId: string): Promise<void>;
        print(blockId: string): Promise<void>;
        viewSource(blockId: string): Promise<void>;
        inspectElement(blockId: string, x: number, y: number): Promise<void>;
        /** A still of the page, e.g. to show while the native pane is hidden. An aborted `signal` ends the request. */
        screenshot(
            blockId: string,
            opts: { format: "jpeg" | "png"; quality?: number; signal?: AbortSignal },
        ): Promise<{ png_base64: string }>;
        /** Answer an HTTP auth challenge (`browser-pane-auth-request`). */
        authSubmit(requestId: string, username: string, password: string): Promise<void>;
        authCancel(requestId: string): Promise<void>;
        authSave(creds: {
            blockId: string;
            origin: string;
            realm: string;
            isProxy: boolean;
            username: string;
            password: string;
        }): Promise<void>;
        /** Regions of this window where app UI overlaps native panes, so the host clips them. */
        setOverlayClip(rects: { x: number; y: number; w: number; h: number; passive?: boolean }[], windowLabel: string): Promise<void>;
        /** Show (an object) or remove (null) the pane's size badge, drawn inside its page (Views panes on Windows). */
        setBadge?(blockId: string, badge: { text: string; color: string; background: string; border: string } | null): Promise<void>;
        /** Answer a camera/microphone request (`pane-media-permission-request`). */
        respondMediaPermission(requestId: number, allow: boolean): Promise<void>;
        /** The camera/microphone requests of this window's panes that still wait for an answer, oldest first. */
        mediaQuestions(): Promise<PaneMediaQuestion[]>;
        /** What this window's panes capture now (`pane-media-capture-changed` says what changes). */
        mediaCaptures(): Promise<PaneMediaCapture[]>;
        /** Stop a pane's camera/microphone capture: `live` when it had a page to reload, `capturing` while it isn't over. */
        revokeMedia(blockId: string): Promise<{ live: boolean; capturing: boolean }>;
    };

    /** A page's request for the camera, the microphone or the screen (`media_prompt.rs`). */
    type PaneMediaQuestion = {
        requestId: number;
        blockId: string;
        origin: string;
        /** `cef_media_access_permission_types_t`. */
        requested: number;
        /** When the host denies it on its own. */
        expiresInMs: number;
    };

    /** What a browser pane captures. All false once it captures nothing. */
    type PaneMediaCapture = {
        blockId: string;
        hasVideo: boolean;
        hasAudio: boolean;
        /** Which of the two the video, and the sound, is or may be. */
        camera: boolean;
        screen: boolean;
        microphone: boolean;
        systemAudio: boolean;
        /** The site that was allowed, empty when it isn't known. */
        origin: string;
    };

    /**
     * Native windows: drag, maximize, position, floating panes and redock.
     * Only meaningful with `HostCaps.nativeWindowChrome` / `tearOff` /
     * `multiWindow`. Events (`windowresize:*`, `tearoff:*`, `tabdrag:*`)
     * arrive through `AppApi.listen`.
     */
    type WindowHostApi = {
        /** Hand a mouse-down on the title area to the OS as a window drag. */
        startDrag(windowLabel: string): Promise<void>;
        /** Toggle maximize. Without a label the host targets "main". */
        maximize(windowLabel?: string): Promise<void>;
        getPosition(windowLabel: string): Promise<{ x: number; y: number }>;
        setPosition(windowLabel: string, x: number, y: number): Promise<void>;
        /** In device pixels on Windows, with `border`: what Windows draws over each edge of the window. */
        getRect(windowLabel: string): Promise<HostRect & { border?: number }>;
        setRect(windowLabel: string, rect: HostRect): Promise<void>;
        /** The cursor in screen coordinates. */
        getCursorScreenPoint(): Promise<{ x: number; y: number }>;
        /** Host-side pane state, for tear-off diagnostics. */
        getPaneDebugState(): Promise<Record<string, unknown>>;
        /** This window's whole viewport as a base64 JPEG, unclipped (a tear-off snapshot's source). */
        captureViewport(windowLabel: string, quality?: number): Promise<{ jpeg_base64: string }>;
        /** The host takes this window's whole viewport and keeps it, answering its id once the window is pictured: the
         *  pane's cut of it is asked for after (`cutKeptViewport`). Windows only (the tear-off picture). */
        keepViewport(windowLabel: string, quality?: number, native?: boolean): Promise<{ pictureId: number; path?: "native" | "page" }>;
        /** Spike (#48707, dev only): the host copies this window natively, logs how long it took and drops the copy;
         *  with `compare` it also takes the CDP screenshot and logs how much of the two agree. Windows only. */
        nativePictureProbe(windowLabel: string, compare: boolean): Promise<{ ok: boolean }>;
        /** The pane at `rect` (CSS px of the window, which is `viewportWidth` wide) cut out of the kept picture
         *  `pictureId` by the host, as a base64 JPEG; null when none of it is in the picture. A picture is cut once. */
        cutKeptViewport(
            pictureId: number,
            rect: { left: number; top: number; width: number; height: number },
            viewportWidth: number
        ): Promise<{ jpeg_base64: string | null }>;
        /** This window is about to reload to free its renderer's memory: the host measures it
         *  and keeps a picture of it to cover the reload (SPEC_RENDERER_RECYCLE_WHEN_IDLE §3). */
        recycleBegin(windowLabel: string, reason: string): Promise<{ before_mb: number | null }>;
        /** The page declined the host's `recycle:request` (the governor), and why. */
        recycleDeclined(windowLabel: string, reason: string): Promise<void>;
        /** A recycle `recycleBegin` started won't reload after all: drop its picture. */
        recycleCancel(windowLabel: string): Promise<void>;
        /** While booting: the cover picture of the recycle that reloaded this window, if one did. */
        takeReloadSnapshot(windowLabel: string): Promise<{ jpeg_base64: string | null }>;
        /** A floating pane may be wanted soon: make the host's spare window for it. */
        wantPaneSpare(): Promise<void>;
        /** Tear a pane off into its own floating window (payload: pane_id, workspace_id, x, y, …). */
        openFloatingPane(args: Record<string, unknown>): Promise<{ window_label: string }>;
        /** Whether the window is maximized (a floater's own maximize on Windows, the OS's elsewhere);
         *  null when the host can't tell (no such window, or no answer in time). */
        isMaximized(windowLabel: string): Promise<boolean | null>;
        toggleFloatingMaximize(windowLabel: string, blockId: string): Promise<void>;
        /** Tack / untack a floating pane: "Always on top" within this instance.
         *  The host also records `pane:floating_ontop` on the block. */
        setFloatingAlwaysOnTop(windowLabel: string, blockId: string, on: boolean): Promise<void>;
        /** A tab- or window-level modal is open in this window (or not any more): tacked floaters step down under it. */
        setModalOpen(windowLabel: string, open: boolean): Promise<void>;
        /** macOS: where the window's tabs are in its page of this size, each as left, top, width, height in CSS pixels. A
         *  press on one reaches the page also when the window is not in front. */
        setTabAreas(
            windowLabel: string,
            areas: { width: number; height: number; tabs: [number, number, number, number][] }
        ): Promise<void>;
        /** Where a floating pane dragged over `windowLabel` would re-dock. */
        getFloatingRedockTarget(windowLabel: string): Promise<{ block_id?: string; dir?: number }>;
        updateFloatingRedockHover(args: {
            source_label: string;
            x: number;
            y: number;
        }): Promise<{ target_label?: string | null }>;
        clearFloatingRedockHover(): Promise<void>;
        /** Record (or clear, with nulls) where this window's re-dock ghost would drop a floating pane. */
        setFloatingRedockTarget(windowLabel: string, blockId: string | null, dir: number | null): Promise<void>;
        /**
         * The window under a dragged floater makes the floater see-through while it shows a drop, and gives it back
         * after (the host keeps what the floater had). `windowLabel` is the window showing the drop: a window that
         * asks for it back after another took the drop is ignored.
         */
        setFloaterFade(floaterLabel: string, windowLabel: string, faded: boolean): Promise<void>;
        /** A pre-warmed pool window is listening and ready to be promoted. */
        poolWindowReady(windowLabel: string): Promise<void>;
        /** A pre-warmed pane-pool window is listening and ready to be promoted. */
        panePoolWindowReady(windowLabel: string): Promise<void>;
        resolveWindowAtCursor(args: {
            x: number;
            y: number;
            exclude_label: string;
        }): Promise<{ label: string | null; window_id: string | null }>;
    };

    /** Whether the host can manage an OS login entry, and whether one is registered. A launcher that reports it
     *  (SPEC_START_WITH_OS_2026_09_25.md §3.8) also says how the entry stands and which channel owns it. */
    type AutostartStatus = {
        available: boolean;
        enabled: boolean;
        state?: "off" | "on" | "broken" | "needs_approval";
        /** What the entry runs, when readable. */
        target?: string | null;
        /** The channel that wrote the entry; null for none, or one from before ownership was recorded. */
        ownerChannel?: string | null;
        thisChannel?: string;
        /** The entry is another channel's (or nobody's) and this build can take it over. */
        movable?: boolean;
        /** The Store package's startup task as Windows says it now; absent anywhere that is not a packaged install. */
        package?: "enabled" | "disabled" | "disabled_by_user" | "disabled_by_policy" | "enabled_by_policy";
    };

    /** A window opened at a user's click, to be pointed at a URL later (`AppApi.reserveExternalWindow`). */
    type ExternalWindow = {
        /**
         * Shows `url` (http or https) in the window, cut off from this page first. A promise when the host can't tell
         * yet whether the window opened: it rejects if it did not.
         */
        navigate(url: string): void | Promise<void>;
        /** Closes it, when the URL never came. */
        close(): void;
    };

    /** Whether this browser may show notifications; "unsupported": it can't show any from a tab. */
    type SystemNotificationsState = "unsupported" | "default" | "granted" | "denied";

    /**
     * A host that shows notifications itself: AgentMux Web, through the browser. The desktop's are shown by its
     * launcher, so its host has none of this.
     */
    type SystemNotificationsHostApi = {
        state(): SystemNotificationsState;
        /** Ask the person; only in answer to their click. */
        request(): Promise<SystemNotificationsState>;
        /** Show one, in place of any shown under `tag`; nothing unless they are allowed. */
        show(notification: { tag: string; title: string; body: string }, onClick: () => void): void;
        close(tag: string): void;
    };

    type AppApi = {
        /** Capabilities of the host this frontend is running in. */
        getHostCaps(): HostCaps;
        /** Start at login: can the host manage a login entry, and is one registered? */
        getAutostartStatus(): Promise<AutostartStatus>;
        /** macOS: open System Settings at Login Items, where the person allows AgentMux to start at login. */
        openLoginItems(): Promise<void>;
        /** Create the settings file if it is missing (or bring it up to the latest template) and return its path. */
        ensureSettingsFile(): Promise<string>;
        /** Create the settings file if it is missing, and open it in the operating system's default editor. The
         *  Editor pane is the default way in (util/open-config-file.ts); this is the secondary route. */
        openSettingsFileInEditor(): Promise<void>;
        /** Browser panes (see `BrowserPaneHostApi`). */
        browserPanes: BrowserPaneHostApi;
        /** Native windows (see `WindowHostApi`). */
        windows: WindowHostApi;
        /** Approvals and memory adoption (see `ApprovalHostApi`). */
        approvals: ApprovalHostApi;
        /** Absent where something else presents notifications (the desktop's launcher). */
        systemNotifications?: SystemNotificationsHostApi;
        /** Open a URL in the system browser; rejects if the host could not. */
        openExternalChecked(url: string): Promise<void>;
        /**
         * Open a window now, during a user's click, for a URL that arrives
         * later (a provider login's): a browser opens windows only during a
         * gesture. Null when the host opens URLs in the system browser anyway
         * (the desktop), or the window was refused; the caller then opens the
         * URL as usual. Called synchronously in the click handler.
         */
        reserveExternalWindow(): ExternalWindow | null;
        readClipboardText(): Promise<string>;
        /** The clipboard's text plus paths for its copied files or image data
         *  (image data written to a temp file by the host). For the agent
         *  composer's right-click Paste, which has no `paste` event. */
        readClipboardAttachments(): Promise<{ text: string; paths: string[] }>;
        writeClipboardText(text: string): Promise<void>;
        /** Put an image on the clipboard as an image: a PNG, base64 (`writeImage` in util/clipboard.ts). A host without it leaves the page's own clipboard. */
        writeClipboardImage?(png: string): Promise<void>;
        /** Local paths of the files an OS drag just dropped into this window (`nativeFileDrop`). */
        consumeDroppedFilePaths(): Promise<string[]>;
        /** Register the local files a drag out of AgentMux will carry: the nonce the drag holds (`file-drag-out.ts`), or null where this host cannot take files out to other apps. */
        registerFileDrag?(paths: string[]): Promise<string | null>;
        /** The same paths while the drag is still hovering; doesn't consume them. */
        peekDroppedFilePaths?(): Promise<string[]>;
        /** Copy a local file into a directory; resolves to the destination path. */
        copyFileToDir(sourcePath: string, targetDir: string): Promise<string>;
        /** Show AgentMux's data folder in the OS file manager. */
        openDataDirInFileManager(): Promise<void>;
        /** Host machine details for the status bar. */
        getHostInfo(): Promise<Record<string, unknown>>;
        /** Flash/badge this window's taskbar entry for pending notifications. */
        setTaskbarAttention(windowLabel: string, count: number, inputCount: number): Promise<void>;
        /** Take (and clear) what happened while no window was open. */
        takeBackgroundAudit(): Promise<unknown>;
        /** What went wrong and what AgentMux did about it, newest first:
         *  `{ incidents: [...] }` (crates/cef `commands::incidents`). */
        listIncidents?(): Promise<unknown>;
        /** The user closed an incident's notice: every window closes its copy. */
        acknowledgeIncident?(id: string): Promise<unknown>;
        /** Take OS keyboard focus back from a native browser pane to this window's page. */
        reclaimWindowFocus(windowLabel: string): Promise<void>;
        /** Whether the window is active and who has its keyboard, as the host's
         *  input owner last saw it; null where the host doesn't track it. */
        inputOwnerState(windowLabel: string): Promise<InputOwnerReport | null>;
        getAuthKey(): string;
        /** The window credential the host holds for this window (srv gave it to the host when it registered), asked of the host's
         *  process-message lane, which only an app window's own main frame has. Null where there is none: an older host, a browser
         *  host, or srv has not answered the host yet. */
        getWindowKey?(): Promise<string | null>;
        /** A browser host signed in by `agentmux-srv open`: this tab's session token, sent as
         *  `X-AM-Session` and as the WebSocket's second protocol. Absent where the host holds the key. */
        getSessionToken?(): string | undefined;
        /** A browser host signed in by `agentmux-srv open`: end this browser's session (not the others')
         *  and go to the page that says how to sign in again. Absent where the host holds the key. */
        signOutThisBrowser?(): Promise<void>;
        /** A browser host signed in by `agentmux-srv open`: end every browser's session on this srv (this one's too), also the
         *  ones it keeps across a restart, and go to the page that says how to sign in again. Absent where the host holds the key. */
        signOutEverywhere?(): Promise<void>;
        /** Reload this window's page, keeping what the host needs to reconnect it. */
        reloadWindow(): void;
        getIsDev(): boolean;
        getCursorPoint: () => { x: number; y: number };
        getPlatform: () => NodeJS.Platform;
        getEnv: (varName: string) => string;
        getAboutModalDetails: () => AboutModalDetails;
        getBackendInfo: () => Promise<{
            pid?: number;
            started_at?: string;
            web_endpoint?: string;
            version: string;
        }>;
        restartBackend: () => Promise<void>;
        /** The performance health signals active right now (`health-signal` payloads). */
        getHealthSignals: () => Promise<HealthPayload[]>;
        getZoomFactor: () => number;
        showContextMenu: (
            workspaceId: string,
            menu?: NativeContextMenuItem[],
            position?: { x: number; y: number }
        ) => void;
        onContextMenuClick: (callback: (id: string) => void) => void;
        onNavigate: (callback: (url: string) => void) => void;
        onIframeNavigate: (callback: (url: string) => void) => void;
        downloadFile: (path: string) => void;
        openExternal: (url: string) => void;
        onFullScreenChange: (callback: (isFullScreen: boolean) => void) => void;
        onZoomFactorChange: (callback: (zoomFactor: number) => void) => void;
        setZoomFactor: (zoomFactor: number) => void;
        /** The app shortcuts the host forwards out of a focused browser pane; replaces its list. */
        setHostKeys: (keys: HostKey[]) => void;
        /** The key of each command the macOS menu bar shows next to its items; replaces its list (macOS only). */
        setMenuKeys: (keys: MenuKey[]) => void;
        onUpdaterStatusChange: (callback: (status: UpdaterStatus) => void) => void;
        getUpdaterStatus: () => UpdaterStatus;
        getUpdaterVersion: () => string | null;
        getUpdaterChannel: () => string;
        installAppUpdate: () => void;
        updateWindowControlsOverlay: (rect: Dimensions) => void;
        openNewWindow: () => Promise<string>;
        openNewWindowWithView: (view: string, meta?: Record<string, unknown>) => Promise<string>;
        /** Open a new window showing an existing workspace, not a fresh one. */
        openWorkspaceInNewWindow: (workspaceId: string) => Promise<string>;
        /** A window a session restore rebuilt (srv `session_windows.rs`), opened where it
         *  was: `x`/`y`/`width`/`height` are its saved rect in physical pixels. Opens
         *  where a new window goes when that spot is on no monitor now. */
        openRestoredWindow: (w: { workspaceid: string; x?: number; y?: number; width?: number; height?: number }) => Promise<string>;
        closeWindow: (label?: string) => Promise<void>;
        /** Tell the host this window's page got its `window-close-requested` (an OS close it
         *  held back). A page that doesn't say so is taken for hung, and the window closes. */
        closeRequestSeen: (seq: number) => Promise<void>;
        minimizeWindow: () => void;
        maximizeWindow: () => void;
        toggleDevtools: () => void;
        inspectElementAt: (x: number, y: number) => void;
        setWindowOpacity: (label: string, opacity: number) => Promise<void>;
        getWindowLabel: () => Promise<string>;
        isMainWindow: () => Promise<boolean>;
        registerBackendWindow: (label: string, windowId: string) => void;
        listWindows: () => Promise<string[]>;
        /** Like listWindows but returns `[{label, windowId}]` pairs.
         *  `windowId` is null for windows that haven't yet completed
         *  the registerBackendWindow round-trip. Used by InstancePanel
         *  to look up per-window backend Window records (display name
         *  in meta, workspace fallback, etc.) without an extra RPC. */
        listWindowInstances: () => Promise<Array<{ label: string; windowId: string | null }>>;
        /** OS-reported double-click interval in milliseconds. Used by
         *  InstancePanel to defer single-click focus past the user's
         *  configured threshold so double-click-to-rename works for
         *  slow double-clickers (Win32 GetDoubleClickTime, default
         *  500ms, user-configurable). Falls back to 500ms on non-
         *  Windows. */
        getDoubleClickTime: () => Promise<number>;
        /** Bring a window forward and say what happened. `foreground` is read back after the raise, so a
         *  raise the OS refused (`raised` true, `foreground` false) can be answered. */
        focusWindow: (label: string) => Promise<FocusWindowResult>;
        getInstanceNumber: () => Promise<number>;
        createWorkspace: () => void;
        switchWorkspace: (workspaceId: string) => void;
        deleteWorkspace: (workspaceId: string) => void;
        setActiveTab: (tabId: string) => void;
        createTab: () => void;
        closeTab: (workspaceId: string, tabId: string) => void;
        setWindowInitStatus: (status: "ready" | "wave-ready" | "revealed" | "snapshot-shown") => void;
        sendLog: (log: string) => void;
        sendLogStructured: (level: string, module: string, message: string, data: Record<string, any> | null) => void;
        onQuicklook: (filePath: string) => void;
        /** Opens a folder in the file manager, or shows a file in its folder. Rejects with the host's reason. */
        revealInFileExplorer(filePath: string): Promise<void>;
        /** Lets a window another process opens next come to the front (Windows; nothing elsewhere). */
        allowForeground(): Promise<void>;
        /** Native "open file" dialog. Resolves to the chosen absolute path,
         *  or null if the user cancelled. See
         *  docs/specs/SPEC_MEDIA_PANE_2026_07_26.md. */
        showOpenFileDialog(): Promise<string | null>;
        /** Native "choose a folder" dialog: the folder's path, or null when cancelled. */
        showOpenFolderDialog(title?: string): Promise<string | null>;
        /** Native "open file" dialog filtered to `.abf` (Armory Bundle
         *  Format) files. Resolves to the chosen absolute path, or null if
         *  the user cancelled. See
         *  docs/specs/SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md §4 Step 1. */
        showOpenBundleDialog(): Promise<string | null>;
        /** Native "save file" dialog for a file the page holds, with
         *  `defaultName` suggested. AgentMux's own windows have no download
         *  handler, so saving asks here and srv writes the file. Resolves to
         *  the chosen absolute path, or null if cancelled. Writes nothing
         *  itself. */
        showSaveFileDialog(defaultName: string): Promise<string | null>;
        /** Native "save file" dialog for an exported workspace
         *  (`*.agentmux-workspace.json`), opening in
         *  `~/.agentmux/shared/workspaces/` with `<defaultName>` suggested.
         *  Resolves to the chosen absolute path (extension ensured), or null
         *  if the user cancelled. Writes nothing itself. See
         *  docs/specs/SPEC_WORKSPACES_2026_10_23.md §3.2. */
        showExportWorkspaceDialog(defaultName: string): Promise<string | null>;
        /** Native "open file" dialog for Import…: an exported workspace or a
         *  layout file (`*.agentmux-layout.json`), opening in
         *  `~/.agentmux/shared/workspaces/`. Resolves to the chosen absolute
         *  path, or null if cancelled. Reads nothing itself. */
        showImportWorkspaceDialog(): Promise<string | null>;
        /** Asks where to save `data` with the native "save file" dialog, `name` suggested, and writes it there once.
         *  Resolves to true once the file is written and to false when the person cancels; rejects when it can't be
         *  written. Never says where. Only on a host with `nativeDialogs`. */
        saveFile?(name: string, data: Uint8Array): Promise<boolean>;
        captureScreenshot(rect: { x: number; y: number; width: number; height: number }): Promise<string>;
        openAgent: (agentId: string) => Promise<void>;
        setProviderAuth: (provider: string, token: string) => Promise<void>;
        runCliLogin: (
            cliPath: string,
            loginArgs: string[],
            authEnv: Record<string, string>,
            requiresTty?: boolean,
            authConfigDirEnvVar?: string,
            /** This sign-in's id, which a cancel names (login-owner.ts). */
            loginId?: string
        ) => Promise<string | null>;
        /** Ends the sign-in `loginId` names, if it is the one running; without a name, whatever runs. */
        cancelCliLogin: (loginId?: string) => Promise<void>;
        getCliLoginStatus: () => Promise<{ active: boolean; credential_changed: boolean; generation: number }>;
        listen: <T = any>(event: string, callback: (payload: T) => void) => Promise<() => void>;
        startCrossDrag: (
            dragType: "pane" | "tab",
            sourceWindow: string,
            sourceWorkspaceId: string,
            sourceTabId: string,
            payload: { blockId?: string; tabId?: string; members?: string[] }
        ) => Promise<string>;
        updateCrossDrag: (dragId: string, screenX: number, screenY: number) => Promise<string | null>;
        completeCrossDrag: (
            dragId: string,
            targetWindow: string | null,
            screenX: number,
            screenY: number
        ) => Promise<void>;
        cancelCrossDrag: (dragId: string) => Promise<void>;
        /** Linux: this window took a cross-window drop (its own DOM `drop`),
         *  so the host answers it as the drag's target. Optional: a host
         *  without cross-window drags (the web) leaves it out. */
        claimCrossDragTarget?: (windowLabel: string) => Promise<void>;
        /** Cold-path tear-off / new top-level. `width`/`height` set the
         *  outer window dimensions when matching the source window's
         *  size on tab tear-off; omit for the historical default.
         *  `tabAnchorX`/`tabAnchorY` are the screen point where the
         *  user grabbed the tab — backend places the new window so its
         *  first tab lands at that point (Chrome-style no-teleport
         *  handoff). Omit for cursor-centered fallback. */
        openWindowAtPosition: (
            screenX: number,
            screenY: number,
            workspaceId?: string,
            width?: number,
            height?: number,
            tabAnchorX?: number,
            tabAnchorY?: number
        ) => Promise<string>;
        /** Phase 6 — promote a pre-warmed pool window for tear-off.
         *  Returns the destination window label on success. Throws if
         *  the pool is empty (caller should fall back to
         *  openWindowAtPosition for the cold path). `width`/`height`
         *  resize the promoted window to match the source frame on
         *  tab tear-off; omit to keep the pool default.
         *  `tabAnchorX`/`tabAnchorY` are the screen point where the
         *  user grabbed the tab — backend places the new window so its
         *  first tab lands at that point. Omit for cursor-centered. */
        tearOffPoolPromote: (
            workspaceId: string,
            screenX: number,
            screenY: number,
            width?: number,
            height?: number,
            tabAnchorX?: number,
            tabAnchorY?: number,
            /** The source's picture of the tab (base64 JPEG), shown from the new window's first frame. */
            snapshot?: string
        ) => Promise<string>;
        /** Tear-off Phase 2 Win32 SC_MOVE handshake. Call AFTER
         *  TearOffTab + openWindowAtPosition; this hands cursor capture
         *  to the new window so it follows the mouse like a Chrome
         *  torn-off tab. See SPEC_TAB_TEAR_OFF_SIZE_PRESERVATION §4.2. */
        tearOffSCMoveHandshake: (args: {
            sourceWindowLabel: string;
            destWindowLabel: string;
            cursorX: number;
            cursorY: number;
            /** Phase 4 — drives the WH_MOUSE_LL hook for cross-window
             *  merge detection. When all three are non-empty, the host
             *  arms the hook before posting SC_MOVE; on mouseup the
             *  candidate window receives `tearoff:merge` (or the source
             *  receives `tearoff:standalone` if no candidate). */
            tabId?: string;
            sourceWsId?: string;
            destWsId?: string;
            /** Phase 5 — tab's index in the source workspace at
             *  tear-off time. Used by cancel-back (ESC or drop on
             *  source strip) to restore at the original position.
             *  When `wasPinned` is true, this is the index inside
             *  `pinnedtabids`; otherwise inside `tabids`. */
            originalTabIndex?: number;
            /** Phase 5 — was the tab pinned in its source workspace?
             *  Threaded through to the cancel-back payload so the
             *  backend can restore into pinnedtabids vs tabids and
             *  preserve pinned status. */
            wasPinned?: boolean;
        }) => Promise<{ handshakeMs: number; totalMs: number }>;
        /** Close a specific AgentMux window by label. Used by Phase 4
         *  merge to clean up the dragged window after its tab is moved
         *  into the destination workspace. */
        closeWindowByLabel: (label: string) => Promise<void>;
        /** Hide a floating window now, before its close tears it down (a floater whose last pane the person closed). */
        hideFloater: (label: string) => Promise<void>;
        /** Show a floating window hidden by `hideFloater` again: the close it was hidden for did not happen. */
        showFloater: (label: string) => Promise<void>;
        /** Cross-window tab remount (SPEC_CROSS_WINDOW_TAB_REMOUNT §4.1):
         *  arm the global mouse hook for an ordinary in-strip tab drag.
         *  On release over another AgentMux window, that window receives
         *  `tabdrag:merge-direct`. No-op on non-Windows. */
        startTabDragTracking: (args: {
            sourceWindowLabel: string;
            tabId?: string;
            sourceWsId?: string;
            isLastTab?: boolean;
            /** A pane or pane-tab drag: the hook only reports Escape (`tabdrag:escape-pressed`). */
            escapeOnly?: boolean;
            /** With `escapeOnly`: the hook also moves the live-follow picture with the cursor, wherever it goes. */
            paneFollow?: boolean;
        }) => Promise<void>;
        /** Belt-and-suspenders hook teardown at dragend — the hook
         *  self-uninstalls on mouseup/ESC, but a leaked WH_MOUSE_LL hook
         *  degrades every mouse event on the system, so dragend calls
         *  this unconditionally. Idempotent. */
        stopTabDragTracking: () => Promise<void>;
        /** macOS, Windows: this window takes the tab let go over it (`drag` of `tabdrag:merge-direct`), or leaves it to its
         *  source. False when it is too late to say: the source has the tab, or it was dragged again. */
        answerTabDrop?: (drag: number, taken: boolean) => Promise<boolean>;
        /** macOS, Windows: whether another window takes the tab just let go. Waits for its answer, up to a second. */
        tabDropTaken?: (tabId: string) => Promise<boolean>;
        /** Windows: the picture of the source window that follows the cursor while a window-tab drag would
         *  tear off (live_follow.rs). The sizes and offsets are DIP. */
        liveFollowBegin: (args: {
            sourceWindowLabel: string;
            /** Base64 JPEG of the window. */
            picture: string;
            windowWidth: number;
            windowHeight: number;
            /** Cursor to the window's top-left. */
            offsetX: number;
            offsetY: number;
            /** The viewport y below which a window tab's picture shows; none: a pane. */
            tearLineY?: number;
            /** A window tab: its picture also shows this far out of the window, above and beside it. */
            tearMargin?: number;
            /** A pane: the body of the layout its drag began in (CSS px of a viewport `viewportWidth` wide). The
             *  picture is not shown while the cursor is over it; none: shown everywhere from its first move. */
            quiet?: { left: number; top: number; width: number; height: number; viewportWidth: number };
        }) => Promise<void>;
        /** Turn a pane picture's quiet area on or off: off while the window shows another window tab than the
         *  one the drag began in. A no-op with no picture. */
        liveFollowQuiet: (args: { on: boolean }) => Promise<void>;
        /** Show the picture at `opacity` (0 to 1): faded while a layout shows drop guides, which are in the page,
         *  under the picture. With no picture yet, the next one starts at it; a drag's end makes it solid again. */
        liveFollowFade: (args: { opacity: number }) => Promise<void>;
        /** Drop the picture now. Idempotent. */
        liveFollowEnd: () => Promise<void>;
        /** Give the picture another size (DIP). For a landing rect (`landingKey`) whose own picture the host keeps, it
         *  shows that one (`adopt` keeps the one just taken); otherwise the first picture is resized. A no-op with no picture. */
        liveFollowResize: (args: { windowWidth: number; windowHeight: number; landingKey?: string; adopt?: boolean }) => Promise<void>;
        /** Take a pane's picture again where it stands in its window now (`rect`, CSS px of a viewport `viewportWidth`
         *  wide), at the size it is shown at for the landing rect `landingKey` (DIP), with a flat `wash` drawn over
         *  it taken back out. `staged` says one was taken and waits for `liveFollowResize` with `adopt`. */
        liveFollowCapture: (args: {
            landingKey: string;
            windowWidth: number;
            windowHeight: number;
            rect: { left: number; top: number; width: number; height: number };
            viewportWidth: number;
            wash?: { r: number; g: number; b: number; a: number };
        }) => Promise<{ staged: boolean }>;
        setDragCursor: () => Promise<void>;
        restoreDragCursor: () => Promise<void>;
        releaseDragCapture: () => Promise<void>;
        getMouseButtonState: () => Promise<boolean>;
        /** The window system the host's windows live in (`get_window_system`):
         *  "wayland" is native Wayland, "x11" is X11 or XWayland. */
        getWindowSystem: () => Promise<"wayland" | "x11" | "windows" | "macos">;
        /** GNOME's window-button layout (`get_window_button_layout`), e.g.
         *  ":minimize,maximize,close"; null when the desktop has none to read. */
        getWindowButtonLayout?: () => Promise<string | null>;
        setJsDragActive: (active: boolean) => Promise<void>;
    };

    type NativeContextMenuItem = {
        id: string;
        label: string;
        role?: string;
        type?: "separator" | "normal" | "submenu" | "checkbox" | "radio";
        submenu?: NativeContextMenuItem[];
        checked?: boolean;
        visible?: boolean;
        enabled?: boolean;
        sublabel?: string;
        /** CSS color for an inline swatch square rendered before the label. */
        swatchColor?: string;
        /** With `swatchColor`: the bar drawn across the top of the swatch (a tab's or pill's bar). */
        swatchBar?: string;
        /** A Font Awesome name (`"copy"`, `"regular@window-maximize"`) drawn in the row's leading slot; decoration only. See app/util/menu-icons.ts. */
        icon?: string;
        /** A CSS colour for that icon (a widget's own colour in the pane "+" menu); the label keeps the menu's text colour. */
        iconColor?: string;
    };

    type ContextMenuItem = {
        label?: string;
        type?: "separator" | "normal" | "submenu" | "checkbox" | "radio";
        role?: string;
        click?: () => void;
        submenu?: ContextMenuItem[];
        checked?: boolean;
        visible?: boolean;
        enabled?: boolean;
        sublabel?: string;
        /** CSS color for an inline swatch square rendered before the label. */
        swatchColor?: string;
        /** With `swatchColor`: the bar drawn across the top of the swatch (a tab's or pill's bar). */
        swatchBar?: string;
        /** A Font Awesome name (`"copy"`, `"regular@window-maximize"`) drawn in the row's leading slot; decoration only. See app/util/menu-icons.ts. */
        icon?: string;
        /** A CSS colour for that icon (a widget's own colour in the pane "+" menu); the label keeps the menu's text colour. */
        iconColor?: string;
        /** A second line under the label, smaller and muted, that wraps and is never cut: what the choice does. A screen reader hears it as the row's description. Kit menu only (`openMenuAt`). */
        description?: string;
        /** A pick runs `click` and leaves the menu open (the pane colours: try one after another). Kit menu only (`openMenuAt`). */
        keepOpen?: boolean;
        /** The row's `checked` and `enabled` as they are now, read each time the row draws, so an open menu follows a change a pick made. Kit menu only. */
        live?: () => { checked?: boolean; enabled?: boolean };
        /** Buttons side by side in one row (the pane menu's four splits), in place of the row's own pick; `label` names the
         *  group. The kit menu draws them as one row; the other menu lists them as plain rows. */
        actions?: ContextMenuAction[];
    };

    /** One button of a row of actions (`ContextMenuItem.actions`). */
    type ContextMenuAction = {
        /** Its name: the tooltip, what a screen reader says, and the row's label where it is listed on its own. */
        label: string;
        /** Draws the button's picture. Kit menu only. */
        art?: () => import("solid-js").JSX.Element;
        /** A Font Awesome name, for where it is listed on its own. */
        icon?: string;
        /** Its shortcut, already formatted. */
        shortcut?: string;
        click?: () => void;
        enabled?: boolean;
    };

    type KeyPressDecl = {
        mods: {
            Cmd?: boolean;
            Option?: boolean;
            Shift?: boolean;
            Ctrl?: boolean;
            Alt?: boolean;
            Meta?: boolean;
        };
        key: string;
        keyType: string;
    };

    type SubjectWithRef<T> = import("@/util/emitter").Emitter<T> & { refCount: number; release: () => void };

    type HeaderElem =
        | IconButtonDecl
        | ToggleIconButtonDecl
        | HeaderText
        | HeaderInput
        | HeaderDiv
        | HeaderTextButton
        | ConnectionButton;

    type IconButtonCommon = {
        icon: string | JSX.Element;
        iconColor?: string;
        iconSpin?: boolean;
        className?: string;
        title?: string;
        disabled?: boolean;
        noAction?: boolean;
        /** A face wider than one icon: the header gives its buttons a fixed width, and this one sizes to its face. */
        fitContent?: boolean;
        /** The button has something for the person (unread messages): its pane's tab shows a dot on its icon, since the button itself is a row of the pane's menu. Read reactively. */
        attention?: () => boolean;
        /** The icon of this button's row in the pane's menu, for a button whose `icon` is a node rather than a name. */
        menuIcon?: string;
    };

    type IconButtonDecl = IconButtonCommon & {
        elemtype: "iconbutton";
        click?: (e: MouseEvent) => void;
    };

    type ToggleIconButtonDecl = IconButtonCommon & {
        elemtype: "toggleiconbutton";
        active: SignalAtom<boolean>;
    };

    type HeaderTextButton = {
        elemtype: "textbutton";
        text: string;
        className?: string;
        title?: string;
        onClick?: (e: MouseEvent) => void;
    };

    type HeaderText = {
        elemtype: "text";
        text: string;
        ref?: { current: HTMLDivElement | null };
        className?: string;
        noGrow?: boolean;
        onClick?: (e: MouseEvent) => void;
    };

    type HeaderInput = {
        elemtype: "input";
        value: string;
        /** The accessible name of the field. */
        label?: string;
        className?: string;
        isDisabled?: boolean;
        ref?: { current: HTMLInputElement | null };
        onChange?: (e: Event) => void;
        onKeyDown?: (e: KeyboardEvent) => void;
        onFocus?: (e: FocusEvent) => void;
        onBlur?: (e: FocusEvent) => void;
    };

    type HeaderDiv = {
        elemtype: "div";
        className?: string;
        children: HeaderElem[];
        onMouseOver?: (e: MouseEvent) => void;
        onMouseOut?: (e: MouseEvent) => void;
        onClick?: (e: MouseEvent) => void;
    };

    type ConnectionButton = {
        elemtype: "connectionbutton";
        icon: string;
        text: string;
        iconColor: string;
        onClick?: (e: MouseEvent) => void;
        connected: boolean;
    };

    type MenuItem = {
        label: string;
        icon?: string | JSX.Element;
        subItems?: MenuItem[];
        onClick?: (e: MouseEvent) => void;
        divider?: boolean;
        // Radio/checkbox indicator. When set, FlyoutMenu renders a
        // check icon in the icon slot for true and a blank-width
        // spacer for false (so radio groups stay aligned). When
        // unset, the regular `icon` field renders.
        checked?: boolean;
        // Leave the menu open after this item is clicked, so the user can
        // try several values in a row (Theme, Opacity). The menu still
        // closes on an outside click or Esc.
        keepOpen?: boolean;
        // Pre-formatted keyboard shortcut hint shown right-aligned
        // (e.g. "Ctrl+P" or "⌘T"). Not shown on items that have subItems.
        // For a keymodel binding, render the binding itself with keyutil's
        // formatKeyDescription rather than hand-writing the label.
        shortcut?: string;
    };

    type SearchAtoms = {
        searchValue: SignalAtom<string>;
        resultsIndex: SignalAtom<number>;
        resultsCount: SignalAtom<number>;
        isOpen: SignalAtom<boolean>;
        regex?: SignalAtom<boolean>;
        caseSensitive?: SignalAtom<boolean>;
        wholeWord?: SignalAtom<boolean>;
    };

    // SolidJS component props for block views
    declare type ViewComponentProps<T extends ViewModel = ViewModel> = {
        blockId: string;
        blockRef: { current: HTMLDivElement | null };
        contentRef: { current: HTMLDivElement | null };
        model: T;
    };

    // A SolidJS function component
    declare type ViewComponent<T extends ViewModel = ViewModel> = (props: ViewComponentProps<T>) => JSX.Element;

    /**
     * What a view type can override or add on the ONE shared pane chrome
     * (`renderPaneChrome`, PaneChrome.tsx). Every field is optional:
     * omit the whole thing and a pane gets the default behavior every
     * widget type already had.
     *
     * The tab fields mirror `PaneHeaderTabStripProps` deliberately — the
     * chrome merges whatever is supplied here over its own blockStack-derived
     * defaults and hands the result straight to the strip, so there is one
     * tab-rendering contract rather than a parallel one per pane type.
     */
    interface PaneChromeModel {
        /** Tabs appended after this pane's own stack members for blocks that
         *  live in OTHER panes (agent's cross-pane fork lineage). Each is
         *  described like any other tab (pane-tab-model.tsx); `label`
         *  overrides the derived one. Per-view labels/icons belong in a
         *  registered `PaneTabDescriptor`, not here. */
        extraTabs?: () => { blockId: string; label?: string }[];
        /** Return true to signal "handled"; the chrome's default
         *  `setActiveBlockInStack` is skipped. Needed when a tab may live in a
         *  different pane (activating it means focusing that pane instead). */
        onActivate?: (id: string) => boolean | void;
        onClose?: (id: string) => boolean | void;
        addTitle?: string;
        connBtnRef?: { current: HTMLDivElement | null };
        changeConnModalAtom?: import("@/util/util").SignalAtom<boolean>;
        /** Rendered between the header row and the content region.
         *  Overlay-positioned by the view type's own CSS; the chrome only
         *  guarantees the DOM position. Like every field here it applies
         *  while a tab of THIS view type is the active one (Pane Tab
         *  contract Phase 4); a per-tab busy indicator goes through the
         *  chrome's own progress-bar slot (`ViewModel.setProgressBarMount`)
         *  instead. */
        renderBelowHeader?: () => JSX.Element;
        /** Extra class on the chrome's body — the box around the content
         *  region, below the header — for a view type whose surface spans
         *  more than the content box (terminal's `term-pane-stack-body`). */
        bodyClass?: string;
        /** Rendered in the body BEFORE the content region, e.g. terminal's
         *  background image and agent-runtime badge. The body and content
         *  elements themselves never change, so switching between tabs of
         *  different view types never moves the (kept-alive) content in the
         *  DOM. */
        renderBehindContent?: () => JSX.Element;
        /** Extra block META to contribute when a new tab is added to THIS
         *  pane, given the view type being added. Lets a pane carry context
         *  from the tab you're on into the new one — terminal returns
         *  `{ "cmd:cwd": … }` for a new `term` tab so it opens in the same
         *  directory the way a real terminal's "new tab" does. Returns
         *  undefined to contribute nothing (the common case, including for
         *  a view type it doesn't recognise), which keeps the widget picker
         *  itself entirely view-agnostic.
         *
         *  Contribute META keys, not top-level `pane.open` args: srv only
         *  reads args like `cwd`/`url` inside `build_pane_meta`, which it
         *  skips whenever `meta` is supplied — and this path always supplies
         *  it. See `addWidgetAsPaneTab`'s own comment. */
        newTabMeta?: (view: string | undefined) => Record<string, unknown> | undefined;
        /** Extra class on the chrome's own root, so a view type can keep
         *  CSS hooks it already has without the chrome knowing about it. */
        rootClass?: string;
        /** Class for the content region, same purpose as `rootClass` —
         *  lets a view type whose stylesheet already targets its own
         *  content box (`.term-pane-stack-content`, positioning the xterm
         *  surface) adopt the shared chrome without restyling. Defaults to
         *  the chrome's own. */
        contentClass?: string;
    }

    interface ViewModel {
        viewType: string;
        /** The block this ViewModel renders. Every built-in ViewModel sets it;
         *  pane chrome uses it to make sure a tab is only ever named/iconed by
         *  its OWN ViewModel (PaneChrome's viewModelIsFor). */
        blockId?: string;
        viewIcon?: Accessor<string | IconButtonDecl>;
        /** When set, overrides the FA icon in the block header with a favicon <img>.
         *  The consumer (blockframe) falls back to viewIcon if this is empty string. */
        viewFaviconUrl?: Accessor<string>;
        viewName?: Accessor<string>;
        /** True while `viewName` is only a stand-in for the real name that
         *  hasn't loaded yet (a browser pane's "Browser" / hostname before
         *  the page reports its title). Pane-tab pills then keep showing the
         *  name they last saw instead of flashing the stand-in
         *  (pane-tab-model.tsx). Omit when the name is always real. */
        viewNameIsPlaceholder?: Accessor<boolean>;
        /** When provided, the header name becomes an inline editable text field. */
        setViewName?: (name: string) => Promise<void>;
        viewText?: Accessor<string | HeaderElem[]>;
        preIconButton?: Accessor<IconButtonDecl>;
        endIconButtons?: Accessor<(IconButtonDecl | ToggleIconButtonDecl)[]>;
        blockBg?: Accessor<MetaType>;
        noHeader?: Accessor<boolean>;
        manageConnection?: Accessor<boolean>;
        showS3?: Accessor<boolean>;
        noPadding?: Accessor<boolean>;
        searchAtoms?: SearchAtoms;
        viewComponent: ViewComponent<any>;
        /** The tab's own selected text (a terminal keeps its selection apart
         *  from the page's), for the pane menu's Copy. */
        getSelection?: () => string;
        /** Paste into the tab — the pane menu's Paste, shown for views with
         *  the `acceptsInput` capability. */
        paste?: (text: string) => void;
        getSettingsMenuItems?: () => ContextMenuItem[];
        /** A view whose content takes right-clicks itself (a terminal while a program asked for mouse reports): true keeps
         *  the pane menu closed for this click. Omitted: the pane menu opens, as for every other view. */
        keepsRightClick?: (e: MouseEvent) => boolean;
        /** How this view's body right-click menu differs from the shared pane menu: `omit` names pane sections it leaves
         *  out (a `PaneMenuSection`), `tail` is its last rows, below the pane's Pin entry. */
        bodyMenuLayout?: () => { omit?: string[]; tail?: ContextMenuItem[] };
        /** `browserCtx` is populated only for a browser pane's synthetic
         *  context menu (its native overlay content has no real DOM
         *  `contextmenu` event to carry this info — see
         *  SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15.md). Every other
         *  view type's implementation simply ignores the extra argument. */
        getBodyContextMenuItems?: (browserCtx?: {
            x?: number;
            y?: number;
            linkUrl?: string;
            /** The picture under the click, when there is one. */
            imageUrl?: string;
            selectionText?: string;
            isEditable?: boolean;
            canGoBack?: boolean;
            canGoForward?: boolean;
        }) => ContextMenuItem[];
        /**
         * The pane menu's Copy, for a view whose content isn't text (an image, a video): items that stand in for the
         * plain Copy, which only a text selection enables. `selection` is the text selected in the pane. Omitted or
         * empty: the plain Copy.
         */
        getCopyMenuItems?: (selection: string) => ContextMenuItem[];
        giveFocus?: () => boolean;
        keyDownHandler?: (e: MuxKeyboardEvent) => boolean;
        /** Fired by the host (block.tsx) when this tab becomes visible to the
         *  user — on mount (a remount tab) or leaving dormancy / a hidden
         *  window tab (a kept-alive one). Pane Tab contract Phase 3b. */
        onActivate?: () => void;
        /** Fired by the host when this tab stops being visible, including
         *  when it unmounts while visible. */
        onDeactivate?: () => void;
        dispose?: () => void;
        /** Views that support voice input expose a handle accessor. Called
         *  by BlockFrame_Header (to render the mic button) and by the
         *  Ctrl+Shift+V global hotkey to retarget the voice session. */
        voiceHandle?: () => PaneVoiceHandle;
        /** Renders this view's own pane chrome (header + any hoisted tab
         *  strip) WRAPPED AROUND `content` — a stable outer shell that
         *  survives an in-pane tab switch, instead of the default
         *  `BlockFrame` header living inside `Block` (which remounts
         *  per-switch). `content` is the switch-scoped, `<Key>`-wrapped
         *  `Block` for whichever member is currently active; the
         *  implementation decides where inside its own markup that content
         *  slots in (e.g. below a floating tab strip, inside a specific
         *  flex-column wrapper the chrome's own CSS positioning depends
         *  on) — `pane-leaf-chrome.tsx` has no opinion on that internal
         *  structure, only that `content` ends up mounted somewhere in the
         *  returned tree. Takes the LEAF-level `NodeModel` (shared across
         *  every stack member), not a per-block one. See
         *  `docs/specs/SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md`. */
        renderPaneChrome?: (nodeModel: NodeModel, content: JSX.Element) => JSX.Element;
        /** Registers the DOM node hoisted chrome should portal a
         *  per-block busy/progress indicator into, so the indicator's own
         *  remount (tied to the active block) doesn't require the chrome
         *  itself to remount. The shared chrome (PaneChrome.tsx) renders
         *  that node on every pane and calls this on whichever ViewModel is
         *  ACTIVE, re-pointing on every tab switch — so it works whatever
         *  view type the pane started as. `null` when this ViewModel stops
         *  being the active one, or on teardown. */
        setProgressBarMount?: (el: HTMLDivElement | null) => void;
    }

    type UpdaterStatus = "up-to-date" | "checking" | "available" | "downloading" | "ready" | "error" | "installing";

    interface Dimensions {
        width: number;
        height: number;
        left: number;
        top: number;
    }

    type TypeAheadModalType = { [key: string]: boolean };

    interface AboutModalDetails {
        version: string;
        gitHash?: string;
        buildTime: number;
        buildLabel?: string;
        cefVersion?: string;
        channel?: string;
        platform?: string;
        /** Windows only in practice: "views" when browser panes are CEF Views overlays. */
        paneBackend?: "views" | "hwnd";
        /** Windows and Linux: a Views pane under a menu is cut around it and stays live, where it used to hide whole. */
        paneClip?: boolean;
        /** AgentMux stays up after its last window closes: the host's answer, not the setting's. */
        keepsRunning?: boolean;
        arch?: string;
    }

    type BlockComponentModel = {
        openSwitchConnection?: () => void;
        viewModel: ViewModel;
    };

    type ConnStatusType = "connected" | "connecting" | "disconnected" | "error" | "init";

    interface SuggestionBaseItem {
        label: string;
        value: string;
        icon?: string | JSX.Element;
    }

    interface SuggestionConnectionItem extends SuggestionBaseItem {
        status: ConnStatusType;
        iconColor: string;
        onSelect?: (_: string) => void;
        current?: boolean;
        /** A remote's colour (`#rrggbb`), drawn as a swatch before the label. */
        swatchColor?: string;
        /** Muted text after the label: a nickname's real name, or the platform. */
        detail?: string;
    }

    interface SuggestionConnectionScope {
        headerText?: string;
        items: SuggestionConnectionItem[];
    }

    type SuggestionsType = SuggestionConnectionItem | SuggestionConnectionScope;

    type FlashErrorType = {
        id: string;
        icon: string;
        title: string;
        message: string;
        expiration: number;
    };

    export type NotificationActionType = {
        label: string;
        actionKey: string;
        rightIcon?: string;
        color?: "green" | "grey";
        disabled?: boolean;
        /** Why only the person may press it: an agent driving the window does not. */
        operatorOnly?: string;
    };

    /** What the toast's Copy button adds to its title and message, for a bug report. Never a secret
     *  or a token: keys that look like one are blanked in the copy, but do not rely on that. */
    export type NotificationDebug = {
        /** The pane (block) the toast is about. */
        blockId?: string;
        tabId?: string;
        windowId?: string;
        agentId?: string;
        agentName?: string;
        /** An error code or class. */
        code?: string;
        requestId?: string;
        /** Anything else useful: the raw error, the reason, the inputs. */
        detail?: Record<string, unknown>;
    };

    export type NotificationType = {
        id?: string;
        icon: string;
        title: string;
        message: string;
        /** The app's own string the message is drawn from, with its place links (`placeMessage`); `message` is then
         *  the same words as plain text, for a copy and a screen reader. Never an agent's words. */
        messageKey?: string;
        messageParams?: Readonly<Record<string, string | number>>;
        timestamp: string;
        expiration?: number;
        hidden?: boolean;
        actions?: NotificationActionType[];
        /** Stays until the user closes it: no expiry, and a pin on the toast
         *  says so. Needs an `id`. */
        persistent?: boolean;
        /** The toast closes itself this many ms after it appears and shows the seconds left
         *  (toast-countdown.tsx). It holds while the pointer or focus is on it, and starts again from the top when both leave. */
        countdown?: number;
        /** An action toast that still goes at `expiration` (an action toast otherwise never expires), and waits
         *  while the pointer is over it. For a notice that a list elsewhere keeps. */
        expiresWithActions?: boolean;
        type?: "error" | "update" | "info" | "warning";
        /** How a screen reader is told of it: `status` (polite) or `alert` (at once). Absent, an error
         *  is an alert and everything else a status. Never moves focus. */
        live?: "status" | "alert";
        /** A colour for the title (an agent's pane colour, say); absent, the type's. */
        titleColor?: string;
        /** Extra detail for the toast's Copy button (not shown on the toast itself). */
        debug?: NotificationDebug;
        /** Runs when the user closes the toast with its X (not when it expires
         *  or an action button runs), e.g. to record that a notice was read. */
        onClose?: () => void;
        /** `false` keeps the toast out of the history of notifications (progress that goes when the work ends, a confirmation of
         *  the person's own click, a toast that only repeats a state another item keeps live). Absent, it is kept. */
        history?: boolean;
        /** What the toast's button can still do from its row in the notifications history, described as data (the toast's own button
         *  is a closure that goes with the toast). Absent for a button that only means something at the moment (an Undo). */
        durableAction?: import("@/app/notification/durable-action").DurableAction;
        /** The area the toast comes from, shown as a small label in the history (`agents`, `vault`, `update`, `network`,
         *  `files`, `app`). Absent, `app`. */
        source?: string;
    };

    interface AbstractRpcClient {
        recvRpcMessage(msg: RpcMessage): void;
    }

    type ClientRpcEntry = {
        reqId: string;
        startTs: number;
        command: string;
        msgFn: (msg: RpcMessage) => void;
    };

    type TimeSeriesMeta = {
        name?: string;
        color?: string;
        label?: string;
        maxy?: string | number;
        miny?: string | number;
        decimalPlaces?: number;
        /** When true, the chart's y-max is computed from the visible
         *  window's own data (largest value + padding) instead of using
         *  `maxy` directly as a fixed ceiling. `maxy`, if still set, becomes
         *  a hard cap the auto-scaled value will never exceed (e.g. memory
         *  used can never exceed `mem:total`). See
         *  docs/reports/REPORT_SYSINFO_COMBINED_CHART_RESEARCH_2026_08_17.md. */
        autoMaxY?: boolean;
        /** Floor for the auto-scaled max — the axis never zooms in tighter
         *  than this, so a near-idle window (e.g. 0.1 MB/s network) doesn't
         *  blow tiny noise up to fill the whole chart. Only used when
         *  `autoMaxY` is true. */
        autoMaxYFloor?: number;
    };

    interface SuggestionRequestContext {
        widgetid: string;
        reqnum: number;
        dispose?: boolean;
    }

    type SuggestionsFnType = (query: string, reqContext: SuggestionRequestContext) => Promise<FetchSuggestionsResponse>;

    type DraggedFile = {
        uri: string;
        absParent: string;
        relName: string;
        isDir: boolean;
    };

    type ErrorButtonDef = {
        text: string;
        onClick: () => void;
    };

    type ErrorMsg = {
        status: string;
        text: string;
        level?: "error" | "warning";
        buttons?: Array<ErrorButtonDef>;
        closeAction?: () => void;
        showDismiss?: boolean;
    };

    type AIMessage = {
        messageid: string;
        parts: AIMessagePart[];
    };

    type AIMessagePart =
        | {
              type: "text";
              text: string;
          }
        | {
              type: "file";
              mimetype: string;
              filename?: string;
              data?: string;
              url?: string;
              size?: number;
              previewurl?: string;
          };

    // SolidJS Block node model (replaces React-specific BlockNodeModel references)
    interface BlockNodeModel {
        blockId: string;
        isFocused: Accessor<boolean>;
        focusNode: () => void;
        disablePointerEvents: Accessor<boolean>;
        innerRect?: Accessor<{ width: string; height: string }>;
    }

    // Window extensions — eliminates (window as any) casts throughout the codebase
    interface Window {
        // Platform API (set by the CEF bootstrap)
        api: AppApi;
        globalAtoms: any; // GlobalAtomsType has a pre-existing type mismatch — fix separately

        // Debug utilities (exposed for console access)
        RpcApi: any;
        MOS: any;
        TabRpcClient: any;
        globalWS: any;
        modalsModel: any;
        term: any;
        debugLog: (...args: any[]) => void;
        countersPrint: () => void;
        countersClear: () => void;
        getLayoutModelForStaticTab: (tabId: string) => any;
        isFullScreen: boolean;

        // Notification helpers
        pushNotification: (notif: NotificationType) => void;
        pushFlashError: (error: FlashErrorType) => void;
        removeNotificationById: (id: string) => void;

        // Bootstrap flags (set before app init)
        __AGENTMUX_IPC_PORT__?: number;
        __AGENTMUX_IPC_TOKEN__?: string;
        /** Whether the page carries the window opacity (menus solid at low opacity); see util/window-fade.ts. */
        __AGENTMUX_PAGE_FADE__?: boolean;
        /**
         * The host's process-message lane for a command, put on an app
         * window's main frame by the host's renderer (crates/cef/src/ipc_query.rs).
         * Used through `invokeFastCommand` (app/platform/ipc-query.ts).
         */
        agentmuxQuery?: (query: {
            request: string;
            persistent?: boolean;
            onSuccess: (response: string) => void;
            onFailure: (code: number, message: string) => void;
        }) => number;
        /** A lab's probe: every host command roundtrip, when a script has put an array here (perf/index.ts). */
        __agentmuxIpcProbe?: Array<{ command: string; durationMs: number; at: number; host?: { waited_ms?: number; handled_ms: number } }>;
        __WAVE_SERVER_WS_ENDPOINT__?: string;
        __WAVE_SERVER_WEB_ENDPOINT__?: string;
        __startupPerfStart?: number;

        // Phase B.7.3.1 — launcher typed-event dispatcher.
        // Installed by `frontend/util/launcher-events.ts`; called
        // by the host's CEF JS bridge once per top-level renderer
        // per launcher event.
        __agentmux_launcher_event?: (evt: { event: string; version: number; [k: string]: unknown }) => void;

        // Phase E.2c.5b — srv typed-event dispatcher.
        // Installed by `frontend/util/srv-events.ts`; called by the
        // host's CEF JS bridge (`crates/cef/src/srv_event_bridge.rs`)
        // once per top-level renderer per srv event.
        __agentmux_srv_event?: (evt: { event: string; version: number; [k: string]: unknown }) => void;
    }
}

export {};
