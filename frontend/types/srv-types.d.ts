// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Hand-maintained type bindings. Keep in sync with agentmux-srv (backend/obj.rs,
// rpc_types/) and the wshrpc wire types — except rpc_types/ structs deriving
// ts_rs::TS, which are generated into frontend/types/rpc/. The original Go
// generator (cmd/generate/main-generatets.go) was removed with the Go backend.

declare global {

    // wshrpc.AIAttachedFile
    type AIAttachedFile = {
        name: string;
        type: string;
        size: number;
        data64: string;
    };

    // wshrpc.ActivityDisplayType
    type ActivityDisplayType = {
        width: number;
        height: number;
        dpr: number;
        internal?: boolean;
    };

    // wshrpc.ActivityUpdate
    type ActivityUpdate = {
        fgminutes?: number;
        activeminutes?: number;
        openminutes?: number;
        waveaifgminutes?: number;
        waveaiactiveminutes?: number;
        numtabs?: number;
        newtab?: number;
        numblocks?: number;
        numwindows?: number;
        numws?: number;
        numwsnamed?: number;
        numsshconn?: number;
        numwslconn?: number;
        nummagnify?: number;
        numpanics?: number;
        numaireqs?: number;
        startup?: number;
        shutdown?: number;
        settabtheme?: number;
        buildtime?: string;
        displays?: ActivityDisplayType[];
        renderers?: {[key: string]: number};
        blocks?: {[key: string]: number};
        conn?: {[key: string]: number};
    };

    // wshrpc.AiMessageData
    type AiMessageData = {
        message?: string;
    };

    // waveobj.Block
    type Block = MuxObj & {
        parentoref?: string;
        runtimeopts?: RuntimeOpts;
        stickers?: StickerType[];
        subblockids?: string[];
    };

    // waveobj.BlockDef
    type BlockDef = {
        files?: {[key: string]: FileDef};
        meta?: MetaType;
    };

    // webcmd.BlockInputWSCommand
    type BlockInputWSCommand = {
        wscommand: "blockinput";
        blockid: string;
        inputdata64: string;
    };

    // wshrpc.BlocksListEntry
    type BlocksListEntry = {
        windowid: string;
        workspaceid: string;
        tabid: string;
        blockid: string;
        meta: MetaType;
    };

    // wshrpc.BlocksListRequest
    type BlocksListRequest = {
        windowid?: string;
        workspaceid?: string;
    };

    // waveobj.Client
    type Client = MuxObj & {
        windowids: string[];
        tosagreed?: number;
        hasoldhistory?: boolean;
        tempoid?: string;
    };

    // workspaceservice.CloseTabRtnType
    type CloseTabRtnType = {
        closewindow?: boolean;
        newactivetabid?: string;
    };

    // wshrpc.CommandAppendIJsonData
    type CommandAppendIJsonData = {
        zoneid: string;
        filename: string;
        data: {[key: string]: any};
    };

    // wshrpc.CommandAuthenticateRtnData
    type CommandAuthenticateRtnData = {
        routeid: string;
        authtoken?: string;
        env?: {[key: string]: string};
        initscripttext?: string;
    };

    // wshrpc.CommandAuthenticateTokenData
    type CommandAuthenticateTokenData = {
        token: string;
    };

    // wshrpc.CommandCaptureBlockScreenshotData
    type CommandCaptureBlockScreenshotData = {
        blockid: string;
    };

    // wshrpc.CommandControllerResyncData
    type CommandControllerResyncData = {
        forcerestart?: boolean;
        tabid: string;
        blockid: string;
        rtopts?: RuntimeOpts;
        // Opt out of reviving an already-exited (STATUS_DONE) controller;
        // the resync fails with RESYNC_ERR_ALREADY_EXITED instead. Defaults
        // to false, i.e. the crash-recovery revive TermResyncHandler wants.
        // See the Rust field's doc comment (rpc_types/block.rs).
        norespawn?: boolean;
    };

    // wshrpc.CommandCreateSubBlockData
    type CommandCreateSubBlockData = {
        parentblockid: string;
        blockdef: BlockDef;
    };

    // ── v6: identity, instance, junction ────────────────────────────────────

    // ── v7 — Bundles ────────────────────────────────────────────

    // ── Browser pane bookmarks ───────────────────────────────────────────
    // crates/srv-core/src/backend/bookmarks_store.rs — a global (shared_dir,
    // NOT settings.json — see the spec for why) flat list, not per-agent
    // or per-channel. See
    // docs/specs/SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22.md.

    // ── Armory Bundle Format (ABF) import, Phase 3 ──────────────────────
    // crates/srv/src/server/app_api/bundle/import.rs — bundle.import.preview /
    // bundle.import.commit. See docs/specs/SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md.
    // Its wire types are no longer declared here: ts-rs generates them into
    // frontend/types/rpc/ from crates/srv-core/src/backend/rpc_types/bundle_import.rs.

    // ── v1 composable model — standalone MCP Server + Skill primitives ─────
    // Mirrors crates/srv-core/src/backend/storage/mcp_servers.rs::McpServer and
    // skills.rs::Skill (the v1 struct, not the legacy agent-scoped AgentSkill).

    /** `mcp.probe`/`mcp.catalog.probe`'s response shape — a protocol-level
     *  health check (SPEC_MCP_INTEGRATION_PARITY_ABLETON_PILOT_2026_07_08.md
     *  §4.4). "connected" means the MCP handshake succeeded, not that any
     *  external app/prerequisite the server itself depends on is available. */
    type McpProbeResult = {
        status: "connected" | "unreachable" | "handshake_failed" | "invalid_config";
        tool_count: number | null;
        server_name: string | null;
        server_version: string | null;
        error: string | null;
    };

    type AgentInstanceStatus = "running" | "paused" | "stopped" | "crashed" | "detached";

    type GitHubContext = {
        repo: string; // "owner/repo"
        pr_number?: number;
        branch?: string;
        issue_number?: number;
        workflow_run_id?: number;
    };

    // ────────────────────────────────────────────────────────────────
    // Unified agent types (Drone Phase 1.5). Shared between the agent
    // pane and the drone Agent block. Mirror of
    // crates/srv-core/src/agents/types.rs — camelCase via serde
    // rename_all so the field shapes match without translation.
    // ────────────────────────────────────────────────────────────────

    /** Identifies "which agent" — same shape for an agent launch + drone Agent block. */
    type AgentRef = {
        identityId?: string;
        memoryId?: string;
        instanceName?: string;
        workingDirectory?: string;
    };

    type AgentTask = {
        prompt: string;
        context?: Record<string, unknown>;
        maxTurns?: number;
    };

    type TokenCounts = {
        input: number;
        output: number;
        cacheCreation: number;
        cacheRead: number;
    };

    type AgentRunResult = {
        response: string;
        tokens: TokenCounts;
        costUsd: number;
        transcript: import("@/types/rpc/AgentTurn").AgentTurn[];
    };


    // wshrpc.CommandDeleteFileData
    type CommandDeleteFileData = {
        path: string;
        recursive: boolean;
    };

    // wshrpc.CommandFileCopyData
    type CommandFileCopyData = {
        srcuri: string;
        desturi: string;
        opts?: FileCopyOpts;
    };

    // wshrpc.CommandGetMetaData
    type CommandGetMetaData = {
        oref: ORef;
    };

    // wshrpc.CommandMessageData
    type CommandMessageData = {
        oref: ORef;
        message: string;
    };

    // wshrpc.CommandRemoteListEntriesData
    type CommandRemoteListEntriesData = {
        path: string;
        opts?: FileListOpts;
    };

    // wshrpc.CommandRemoteListEntriesRtnData
    type CommandRemoteListEntriesRtnData = {
        fileinfo?: FileInfo[];
    };

    // wshrpc.CommandRemoteStreamFileData
    type CommandRemoteStreamFileData = {
        path: string;
        byterange?: string;
    };

    // wshrpc.CommandRemoteStreamTarData
    type CommandRemoteStreamTarData = {
        path: string;
        opts?: FileCopyOpts;
    };

    // wshrpc.CommandSetMetaData
    type CommandSetMetaData = {
        oref: ORef;
        meta: MetaType;
    };

    // wshrpc.CommandTermGetScrollbackLinesData
    type CommandTermGetScrollbackLinesData = {
        linestart: number;
        lineend: number;
    };

    // wshrpc.CommandTermGetScrollbackLinesRtnData
    type CommandTermGetScrollbackLinesRtnData = {
        totallines: number;
        linestart: number;
        lines: string[];
        lastupdated: number;
    };

    // wshrpc.CommandVarData
    type CommandVarData = {
        key: string;
        val?: string;
        remove?: boolean;
        zoneid: string;
        filename: string;
    };

    // wshrpc.CommandVarResponseData
    type CommandVarResponseData = {
        key: string;
        val: string;
        exists: boolean;
    };

    // wshrpc.CommandWaitForRouteData
    type CommandWaitForRouteData = {
        routeid: string;
        waitms: number;
    };

    // wshrpc.CommandWebSelectorData
    type CommandWebSelectorData = {
        workspaceid: string;
        blockid: string;
        tabid: string;
        selector: string;
        opts?: WebSelectorOpts;
    };

    // wconfig.UnrecognizedSetting
    type UnrecognizedSetting = {
        key: string;
        suggestion?: string;
        line?: number;
    };

    // wconfig.ConfigError
    type ConfigError = {
        file: string;
        err: string;
        line?: number;
        column?: number;
    };

    // wshrpc.ConnConfigRequest
    type ConnConfigRequest = {
        host: string;
        metamaptype: MetaType;
    };

    // wshrpc.ConnExtData
    type ConnExtData = {
        connname: string;
        logblockid?: string;
    };

    // wconfig.ConnKeywords
    type ConnKeywords = {
        "conn:shellpath"?: string;
        "conn:ignoresshconfig"?: boolean;
        "conn:helper"?: string;
        "display:name"?: string;
        "display:color"?: string;
        "display:pinned"?: boolean;
        "display:hidden"?: boolean;
        "display:order"?: number;
        "term:*"?: boolean;
        "term:fontsize"?: number;
        "term:fontfamily"?: string;
        "term:zoom"?: number;
        "term:theme"?: string;
        "term:durable"?: boolean;
        "term:tmuxfallback"?: boolean;
        "tmux:path"?: string;
        "cmd:env"?: {[key: string]: string};
        "cmd:initscript"?: string;
        "cmd:initscript.sh"?: string;
        "cmd:initscript.bash"?: string;
        "cmd:initscript.zsh"?: string;
        "cmd:initscript.pwsh"?: string;
        "cmd:initscript.fish"?: string;
        "ssh:user"?: string;
        "ssh:hostname"?: string;
        "ssh:port"?: string;
        "ssh:identityfile"?: string[];
        "ssh:batchmode"?: boolean;
        "ssh:pubkeyauthentication"?: boolean;
        "ssh:passwordauthentication"?: boolean;
        "ssh:kbdinteractiveauthentication"?: boolean;
        "ssh:preferredauthentications"?: string[];
        "ssh:addkeystoagent"?: boolean;
        "ssh:identityagent"?: string;
        "ssh:identitiesonly"?: boolean;
        "ssh:proxyjump"?: string[];
        "ssh:userknownhostsfile"?: string[];
        "ssh:globalknownhostsfile"?: string[];
    };

    // wshrpc.ConnRequest
    type ConnRequest = {
        host: string;
        keywords?: ConnKeywords;
        logblockid?: string;
    };

    // wshrpc.CpuDataRequest
    type CpuDataRequest = {
        id: string;
        count: number;
    };

    // vdom.DomRect
    type DomRect = {
        top: number;
        left: number;
        right: number;
        bottom: number;
        width: number;
        height: number;
    };

    // wshrpc.FetchSuggestionsData
    type FetchSuggestionsData = {
        suggestiontype: string;
        query: string;
        widgetid: string;
        reqnum: number;
        "file:cwd"?: string;
        "file:dironly"?: boolean;
        "file:connection"?: string;
    };

    // wshrpc.FetchSuggestionsResponse
    type FetchSuggestionsResponse = {
        reqnum: number;
        suggestions: SuggestionType[];
    };

    // wshrpc.FileCopyOpts
    type FileCopyOpts = {
        overwrite?: boolean;
        recursive?: boolean;
        merge?: boolean;
        timeout?: number;
    };

    // wshrpc.FileData
    type FileData = {
        info?: FileInfo;
        data64?: string;
        entries?: FileInfo[];
        at?: FileDataAt;
    };

    // wshrpc.FileDataAt
    type FileDataAt = {
        offset: number;
        size?: number;
    };

    // waveobj.FileDef
    type FileDef = {
        content?: string;
        meta?: {[key: string]: any};
    };

    // wshrpc.FileInfo
    type FileInfo = {
        path: string;
        dir?: string;
        name?: string;
        notfound?: boolean;
        opts?: FileOpts;
        size?: number;
        meta?: {[key: string]: any};
        mode?: number;
        modestr?: string;
        modtime?: number;
        isdir?: boolean;
        supportsmkdir?: boolean;
        mimetype?: string;
        readonly?: boolean;
    };

    // wshrpc.FileListData
    type FileListData = {
        path: string;
        opts?: FileListOpts;
    };

    // wshrpc.FileListOpts
    type FileListOpts = {
        all?: boolean;
        offset?: number;
        limit?: number;
    };

    // wshrpc.FileOpts
    type FileOpts = {
        maxsize?: number;
        circular?: boolean;
        ijson?: boolean;
        ijsonbudget?: number;
        truncate?: boolean;
        append?: boolean;
    };

    // wshrpc.FileShareCapability
    type FileShareCapability = {
        canappend: boolean;
        canmkdir: boolean;
    };

    // wconfig.FullConfigType
    type FullConfigType = {
        settings: SettingsType;
        mimetypes: {[key: string]: MimeTypeConfigType};
        widgets: {[key: string]: WidgetConfigType};
        presets: {[key: string]: MetaType};
        termthemes: {[key: string]: TermThemeType};
        connections: {[key: string]: ConnKeywords};
        bookmarks: {[key: string]: WebBookmark};
        configerrors: ConfigError[];
        unrecognized?: UnrecognizedSetting[];
        browserstartpage?: string;
    };

    // waveobj.LayoutActionData
    type LayoutActionData = {
        actiontype: string;
        actionid: string;
        blockid: string;
        nodesize?: number;
        nodesizefraction?: number;
        indexarr?: number[];
        focused: boolean;
        magnified: boolean;
        ephemeral: boolean;
        targetblockid?: string;
        position?: string;
        /** The node id srv gave the leaf it placed (insert, split): the
         *  frontend's mirror uses it, so both trees name it alike. */
        nodeid?: string;
        /** When srv queued the action (ms since the epoch); srv drops the old ones. */
        queuedat?: number;
    };

    // waveobj.LayoutState
    type LayoutState = MuxObj & {
        rootnode?: any;
        magnifiednodeid?: string;
        focusednodeid?: string;
        pendingbackendactions?: LayoutActionData[];
    };

    // waveobj.LeafOrderEntry
    type LeafOrderEntry = {
        nodeid: string;
        blockid: string;
    };

    // waveobj.MetaTSType
    type BrowserAttention = {
        id: string;
        kind: "handoff" | "approval" | "navigation" | "bypass" | "dialog" | "line" | "take" | "notice";
        agent?: string;
        /** Hand-off: what the user should do. */
        reason?: string;
        /** Approval: the action, e.g. `Click "Submit"`. */
        what?: string;
        /** Approval: the clicked element's text after its name (a menu
         *  item's description), shown smaller under `what`. */
        description?: string;
        /** Approval: what made the click need it ("it submits a form",
         *  `its name says "Delete"`). */
        why?: string;
        page?: string;
        /** Approval: where the form is sent. */
        action?: string;
        /** Approval: the form's values, secrets masked. The third is false for a value the page already
         *  had (the agent changed nothing there). */
        fields?: [string, string, boolean?][];
        /** Approval of a click or drag in a canvas: the canvas as a small picture (a data URL), with the point
         *  marked, its secret fields blacked out. Only srv sets it; the banner shows it only when it is a JPEG
         *  data URL. */
        image?: string;
        /** When the request is about one of this pane's popup windows: its address. */
        window?: string | null;
        /** Navigation: where the page tried to go, and that address's site. */
        url?: string;
        origin?: string;
        /** Navigation: it was a popup, which isn't reopened on Allow. */
        popup?: boolean;
        /** Notice: a frame on the page is from this site (`origin`), which the agent can't act in until
         *  it is allowed; Allow loads nothing and the agent's tools aren't paused. */
        frame?: boolean;
        /** Bypass: the sites it would cover, and for how long. */
        origins?: string[];
        minutes?: number;
        /** Bypass: what it would allow besides committing clicks, e.g. `terminal`. */
        powers?: string[];
        /** Line: the terminal line the agent typed, as read back from the terminal with
         *  hidden characters written out (`\u{1b}`); `long` when it needs "Show all"; and the
         *  terminal's last rows, which are page content. `reason` is the agent's why.
         *  SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md §4.4. */
        line?: string;
        long?: boolean;
        rows?: string[];
        /** Dialog: the page's own question, its words untrusted (they're shown as
         *  the page's, never as AgentMux's), and which kind it is. `origin` is the
         *  site that asked. SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md §4.4. */
        message?: string;
        dialogKind?: "alert" | "confirm" | "prompt" | "beforeunload";
        /** Notice: a navigation the pane stopped didn't load. `url` and `origin`
         *  are where it tried to go, `sites` the pane's list, `why` srv's sentence
         *  for it, and `allow` whether Allow can still add the site. Nothing waits
         *  on a notice. REPORT_BROWSER_PANE_BLANK_AFTER_BLOCKED_SIGN_IN_REDIRECT_RCA_2026_10_16.md §6.2. */
        sites?: string[];
        why?: string;
        allow?: boolean;
        /** Notice: the page opened a file chooser in a pane an agent drives and the host
         *  cancelled it. This is what it asked for (`choose a file`, `choose several files`,
         *  `choose a folder`). */
        chooser?: string;
        /** Never from srv: the host's own notice, for when srv couldn't be told.
         *  The pane takes it down itself. */
        local?: boolean;
    };

    /** A bypass the person granted the agent driving a browser pane: it acts
     *  without asking on `origins` until `expires_at` (ms since the epoch).
     *  SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §3.3. */
    type BrowserBypass = {
        agent: string;
        origins: string[];
        minutes: number;
        expires_at: number;
        /** What the grant allows: `clicks` always, and e.g. `terminal`. */
        powers?: string[];
        /** A standing grant (Settings, Agents on sites): no time limit; `expires_at` is far off. */
        always?: boolean;
        /** Set while the person has paused the pane: the time left, in ms,
         *  which isn't running down; `expires_at` moves on resume. */
        paused_left?: number;
    };

    /** One thing the driving agent did in a browser pane, as srv logged it
     *  (PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md §5). Never what was typed, except
     *  a line typed into a web terminal under the person's grant (masked, cut short). */
    type BrowserActionEntry = {
        /** Milliseconds since the Unix epoch. */
        ts: number;
        agent: string;
        /** navigate, back, forward, reload, click, fill, select, check, key,
         *  upload, capture, terminal, eval, handoff, auto-approve-on, auto-approve-off, pause, resume,
         *  took-control, released, download. */
        kind: string;
        url?: string;
        /** The element's label or ref, or a field's ref for a fill. */
        target?: string;
        /** allowed, approved, auto-approved, declined, `refused: <why>`,
         *  timed out, or by the user. */
        how: string;
        detail?: string;
    };

    /** A pane's action log: how many entries it ever had, and the newest. */
    type BrowserActions = {
        count: number;
        entries: BrowserActionEntry[];
    };

    /** What `browser:bypass` holds after srv ended a grant on its own (its
     *  time ran out, the agent went quiet, the agent turned it off): why, for
     *  the header strip, until the next grant. */
    type BrowserBypassEnded = {
        agent: string;
        ended: string;
    };

    type MetaType = {
        view?: string;
        controller?: string;
        file?: string;
        url?: string;
        pinnedurl?: string;
        /** The agent that opened this browser pane with `OpenBrowser` and drives it.
         *  Written by srv only; the human's Take over clears it
         *  (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3, §5.5). */
        "browser:owner_agent"?: string | null;
        /** The agent that drove this pane last. Written by srv whenever an agent drives the pane and kept through the
         *  person's Take over, so the header can offer Give back (SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md §1.3). */
        "browser:last_driver"?: string | null;
        /** The agent the person gave the pane back to (their Give back, relayed by the host): it may retake the pane.
         *  Written by srv; cleared when an agent drives the pane again. */
        "browser:given_back"?: string | null;
        /** True while the agent driving this pane did not open it (`take_control`), so the header says it took control.
         *  Written by srv only (SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md §2.5). */
        "browser:took_control"?: boolean | null;
        /** A request from the agent driving this pane, shown as a banner: a
         *  hand-off or an approval. Written by srv; the user's answer goes back
         *  through the host (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2, §5.4). */
        "browser:attention"?: BrowserAttention | null;
        /** The bypass the person granted the driving agent, shown as a red
         *  strip in the header. Written by srv only
         *  (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §3.3). */
        "browser:bypass"?: BrowserBypass | BrowserBypassEnded | null;
        /** What the driving agent did in this pane, for the header's Log.
         *  Written by srv only (PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md §5). */
        "browser:actions"?: BrowserActions | null;
        /** The person paused the driving agent: its calls on this pane are
         *  refused until they resume it. Written by srv only. */
        "browser:paused"?: boolean | null;
        /** The pane is asleep or waking: its page was discarded in place or
         *  closed to free memory, with what it needs to come back. Written by
         *  the window (SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md §4). */
        "browser:sleep"?: {
            since: number;
            reason: "hidden" | "pressure" | "launch" | "manual";
            url: string;
            title: string;
            favicon: string;
            loadMs?: number;
            /** Discarded in place: its history, scroll and form contents come back. */
            kept?: boolean;
        } | null;
        /** srv asks the pane's view to wake it, for an agent's Browser call (ms timestamp). */
        "browser:wake"?: number | null;
        /** An agent's Browser call last reached the pane, in ms (noted every few minutes; reads count). */
        "browser:lastcall"?: number | null;
        /** How long the pane's page took to load the last time, in ms. */
        "browser:loadms"?: number | null;
        /** The person asked to keep this pane awake. */
        "browser:keepawake"?: boolean | null;
        /** The pane whose page opened this one as a popup, and that page's
         *  origin, shown as "Popup from …". Written by srv only
         *  (SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08.md §3.4, §5). */
        "browser:popup_of"?: string | null;
        "browser:popup_from"?: string | null;
        /** On an opener: its open popup windows (native windows its page
         *  opened), shown with Show and Close. Written by srv only
         *  (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §7). */
        "browser:popup_windows"?: { id: string; url: string }[] | null;
        /** The sites the driving agent limited this pane to; a navigation
         *  elsewhere asks the user. Written by srv only
         *  (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md §5). */
        "browser:allowed_origins"?: string[] | null;
        /** Which jar this browser tab browses as, fixed when it is opened:
         *  absent for Personal, `incognito:<jar>`, or `profile:<id>`
         *  (SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §5). */
        "browser:identity"?: string | null;
        // Floating-pane window state (host-written; `pane:floating_*` family).
        "pane:floating_placement"?: "normal" | "maximized";
        "pane:floating_normal_rect"?: { left: number; top: number; right: number; bottom: number };
        /** "Always on top" tack. SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27. */
        "pane:floating_ontop"?: boolean;
        connection?: string;
        edit?: boolean;
        history?: string[];
        "history:forward"?: string[];
        "display:name"?: string;
        "display:order"?: number;
        icon?: string;
        "icon:color"?: string;
        "frame:*"?: boolean;
        frame?: boolean;
        "frame:bordercolor"?: string;
        "frame:activebordercolor"?: string;
        /** The "Pane Color" pick, a palette slot id (`"blue"`); `null` after "Default". */
        "frame:color"?: string | null;
        /**
         * The pane's backdrop: a background that brings its own readable foreground
         * (docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §9). Read it through `parseBackdrop`
         * (app/backdrop/meta.ts); `null` or absent when the pane has none.
         */
        backdrop?: {
            kind: "builtin" | "color" | "image";
            id?: string;
            hex?: string;
            imageId?: string;
            polarity?: "follow" | "dark" | "light";
            version?: number;
            [key: string]: unknown;
        } | null;
        /** Legacy "Pane Color" pick, an HSL hue 0–360, read as the slot nearest it; no longer written. */
        "frame:hue"?: number | null;
        "frame:title"?: string;
        /** The address a browser pane was opened at, with a title its opener gave it; the title goes when the pane moves to another site. */
        "frame:title_url"?: string;
        "frame:icon"?: string;
        /** A pane tab's last real name and favicon from its view, so the tab reads the same before it is clicked (pane-tab-persist.ts). */
        "pane:label"?: string;
        "pane:favicon"?: string;
        "frame:text"?: string;
        // Tab accent color (frontend/app/tab/tab.tsx, tabbar.tsx). Was missing
        // here despite being a real, actively-set meta key — #859.
        "tab:color"?: string | null;
        "cmd:*"?: boolean;
        cmd?: string;
        "cmd:interactive"?: boolean;
        "cmd:login"?: boolean;
        "cmd:runonstart"?: boolean;
        "cmd:clearonstart"?: boolean;
        "cmd:runonce"?: boolean;
        "cmd:closeonexit"?: boolean;
        "cmd:closeonexitforce"?: boolean;
        "cmd:closeonexitdelay"?: number;
        "cmd:nowsh"?: boolean;
        "cmd:nolocalbrowser"?: boolean;
        "cmd:args"?: string[];
        "cmd:shell"?: boolean;
        "cmd:allowconnchange"?: boolean;
        "cmd:jwt"?: boolean;
        "cmd:env"?: {[key: string]: string};
        "cmd:cwd"?: string;
        "cmd:initscript"?: string;
        "cmd:initscript.sh"?: string;
        "cmd:initscript.bash"?: string;
        "cmd:initscript.zsh"?: string;
        "cmd:initscript.pwsh"?: string;
        "cmd:initscript.fish"?: string;
        "ai:*"?: boolean;
        "ai:preset"?: string;
        "ai:apitype"?: string;
        "ai:baseurl"?: string;
        "ai:apitoken"?: string;
        "ai:name"?: string;
        "ai:model"?: string;
        "ai:orgid"?: string;
        "ai:apiversion"?: string;
        "ai:maxtokens"?: number;
        "ai:timeoutms"?: number;
        "editor:*"?: boolean;
        "editor:minimapenabled"?: boolean;
        "editor:stickyscrollenabled"?: boolean;
        "editor:wordwrap"?: boolean;
        "editor:fontsize"?: number;
        "graph:*"?: boolean;
        "graph:numpoints"?: number;
        "graph:windowsecs"?: number;
        "graph:metrics"?: string[];
        "sysinfo:type"?: string;
        "sysinfo:focus"?: string | null;
        "sysinfo:showcontrols"?: boolean;
        "bg:*"?: boolean;
        bg?: string;
        "bg:opacity"?: number;
        "bg:blendmode"?: string;
        "waveai:panelopen"?: boolean;
        "waveai:panelwidth"?: number;
        "waveai:model"?: string;
        "waveai:chatid"?: string;
        "waveai:widgetcontext"?: boolean;
        "term:*"?: boolean;
        "term:fontsize"?: number;
        "term:fontfamily"?: string;
        "term:zoom"?: number;
        "term:mode"?: string;
        "term:theme"?: string;
        "help:zoom"?: number;
        /** A saved Media pane's file, from before the Media pane was folded
         *  into the Editor; the Editor migrates it on open
         *  (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.12.2). */
        "media:path"?: string;
        /** The Editor's initial `file` follows newer files in its folder (a
         *  media open). Cleared once used. */
        "editor:follow_folder"?: boolean;
        /** The viewer the Editor's initial `file` opens in (pane.open's
         *  `viewer`: "text" for `muxsh edit`). Cleared once used. */
        "editor:viewer"?: string;
        // Settings pane: the section it opens at (settings.tsx).
        "settings:section"?: string;
        // Files pane (SPEC_FILE_BROWSER_PANE_2026_10_01.md §6.2).
        "files:path"?: string;
        "files:select"?: string[];
        "files:sort"?: string;
        "files:sortdir"?: string;
        "files:hidden"?: boolean;
        "files:sidebar"?: boolean;
        "files:preview"?: boolean;
        "files:view"?: string;
        "files:tree"?: boolean;
        // The list view's dragged column widths in px, by column (files-columns.ts).
        "files:colwidths"?: { name?: number; modified?: number; size?: number; kind?: number };
        "term:localshellpath"?: string;
        "term:localshellopts"?: string[];
        "term:scrollback"?: number;
        "term:transparency"?: number;
        // A durable SSH pane: its shell lives on the host (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §7).
        "term:durable"?: boolean;
        "remote:session_id"?: string;
        // Which backend holds this pane's session: AgentMux's helper, tmux, or a plain terminal (tmux support spec §4.5).
        "remote:backend"?: "helper" | "tmux" | "plain";
        // A remote pane: the paired computer and its agent it shows (frontend/app/store/remote-pane-guard.ts).
        "remote:computer"?: string;
        "remote:agent"?: string;
        "term:allowbracketedpaste"?: boolean;
        "term:shiftenternewline"?: boolean;
        "term:macoptionismeta"?: boolean;
        "term:agentmaxruntimehours"?: number;
        "term:agentidletimeoutmins"?: number;
        "term:conndebug"?: string;
        "markdown:fontsize"?: number;
        "markdown:fixedfontsize"?: number;
        "onboarding:githubstar"?: boolean;
        "onboarding:lastversion"?: string;
        count?: number;
        "agent:*"?: boolean;
        agentId?: string;
        /** v6 — DB row id of the AgentInstance currently bound to this pane. */
        agentInstanceId?: string;
        agentName?: string;
        /** The pane's own agent view (what it shows), a preset name or the five switches; absent follows the `agent:view` setting. */
        "agent:view"?: string | { thinking?: string; tools?: string; jekts?: string; notes?: string; context?: string };
        agentIcon?: string;
        agentMode?: string;
        agentProvider?: string;
        agentCliPath?: string;
        agentCliArgs?: string[];
        agentOutputFormat?: string;
        agentBinDir?: string;
        "agent:resume_flag"?: string;
        "agent:resume_strategy"?: "none" | "flag" | "codex-exec";
        "agent:session_id_field"?: string;
        "agent:sessionid"?: string;
        /** A read-only history tab: the agent it shows, and the block it was opened from (open-history-tab.ts). */
        "agent:historyTabFor"?: string;
        "agent:historySourceBlockId"?: string;
        /** A request to open the reader at a position, applied once then cleared (history-start-at.ts). */
        "agent:historyAt"?: { at_ms?: number; at_byte?: number; zone?: string; n: number } | null;
        /** Last classified agent failure; set on error exit, cleared on clean exit. */
        "agent:last_failure"?: import("@/types/rpc/AgentFailure").AgentFailure;
        /** The pane's launch stopped at "needs sign-in" and has not registered a controller since; srv reports
         *  such an agent as signed out (agent_state.rs). Cleared (null) once the controller registers. */
        "agent:launch_blocked"?: "sign_in";
        "agent:launch_blocked_at_ms"?: number;
        /** The pane was bound with "Open here": srv leaves the refusal that follows out of its history (open-here-mark.ts). Cleared (null) when the agent has moved. */
        "agent:open_here"?: boolean | null;
        /** A model change srv undid because the new place refused the conversation on its first turn (model-undone.ts). Cleared (null) by the pane's Dismiss. */
        "agent:model_switch_undone"?: { at: number; tried: { route: string; model: string; label: string }; back_on: { route: string; model: string; label: string }; status: number; reason: string } | null;
        /** What an agent on a model route has used today and its daily cap, for the chips (spend-stopped.ts). `day` is days since the epoch, UTC. */
        "agent:spend_today"?: { day: number; spent: number; cap: number | null } | null;
        /** From 80% of the daily spend cap: a line above the composer. Cleared (null) when the stop shows or the cap is raised. */
        "agent:spend_warning"?: { at: number; scope: "agent" | "route"; cap: number; spent: number; route: string; place: string } | null;
        /** The context stayed far over its compaction budget after srv sent /compact twice: a line above the composer, until it is back under. */
        "agent:context_warning"?: { at: number; context: number } | null;
        /** srv sent the compaction the agent scheduled itself (`Agents compact`) at `at`: the context hover names the agent as the cause of the manual compaction that follows. Cleared (null) when nothing was sent. */
        "agent:compact_by_agent"?: { at: number } | null;
        /** The daily spend cap is used and the gateway refuses the agent's requests: the stop card. Cleared (null) by a raise, a reset or a new UTC day. */
        "agent:spend_stopped"?: { at: number; scope: "agent" | "route"; cap: number; spent: number; route: string; place: string } | null;
        /** The `at` of the stop whose card the person dismissed (the stop itself stays). */
        "agent:spend_stopped_dismissed"?: number | null;
        /** The state the person dismissed in the agent pane's one "agent can't run" panel: the state's key
         *  (kind plus what makes it new, such as the reset), so a different failure, reset or move shows again.
         *  Written by the pane; a dismissal holds in every window (view/agent/unavailable/). */
        "agent:unavailable_dismissed"?: { kind?: string; at?: number } | null;
        /** When this pane last completed a turn (Unix ms). Written by the pane up to the release whose srv ends an
         *  account move notice itself; only an upgrading install still carries it, and srv clears a move it covers
         *  at start (view/agent/unavailable/). */
        "agent:last_completed_turn"?: number | null;
        /** A switch of the agent's account asked for mid-turn, applied by srv when no pane of the agent is in a
         *  turn (agent.account.switch, `after_turn`): the account id, and who asked. */
        "agent:pending_account"?: string;
        "agent:pending_account_by"?: string;
        /** The window an agent has to reach a safe point and leave a handoff before a switch restarts its session
         *  (srv `prep`): its id, when it ends (epoch ms), whether the agent asked for the longer one and why. Null when none. */
        "agent:prep"?: { id: string; action: string; until_ms: number; extended: boolean; why?: string | null } | null;
        /** Where the agent moved from and to on its last account switch (`switch.rs`): written on the panes the
         *  switch restarted, overwritten by the next move. The pane's one "agent can't run" panel reads it to say
         *  "Moved to {to_label}" for the failover actors (`by` is `failover` or `failover:expired`); an operator's
         *  own switch is already shown by the composer chip. */
        "agent:account_move"?: { from: string; from_label: string; to: string; to_label: string; at: number; by: string } | null;
        /** Where this pane's model API is when its CLI was started pointed at an address other than the
         *  default (a proxy or gateway): the connectivity service id, and the address. Written by srv at
         *  each start (blockcontroller/core.rs `attach_model_api`), cleared when the default is back. */
        "agent:api_endpoint"?: { service: string; url: string } | null;
        /** Messages typed while the agent's model API was unreachable, not yet
         *  sent, and the agent they were typed to. Frontend-only
         *  (view/agent/offline/useOfflineInput.ts). */
        "agent:held_input"?: {
            agentId: string;
            messages: {
                id: string;
                text: string;
                heldAt: number;
                attachments?: import("@/types/rpc/AttachmentRef").AttachmentRef[];
                unconfirmed?: boolean;
            }[];
        } | null;
        /** The latest retry of a turn that failed while the model API was
         *  unreachable, stored before it is sent, so it never goes twice.
         *  Frontend-only, as above (view/agent/offline/failed-turn.ts). */
        "agent:retried_turn"?: {
            agentId: string;
            text: string;
            at: number;
            auto: boolean;
            state: "sending" | "sent" | "unknown";
        } | null;
        "agent:runtime"?: {
            permissionMode?: string;
            model?: string | null;
            effort?: string | null;
        };
        /** The agent pane's context-meter reading, mirrored for views that
         *  can't see the pane's state (the Swarm). Frontend-only; written by
         *  agent-view.tsx, read through `contextReadingFromMeta`
         *  (store/agent-pane-state/context-reading.ts). */
        "agent:context"?: {
            tokens: number;
            model: string | null;
            window: number | null;
            windowSource: "reported" | "model" | "learned" | null;
            source: "live" | "history";
            at: number | null;
            switchedTo?: string | null;
        } | null;
        /** @deprecated Bare context-token count from older builds (it could hold
         *  a turn total, not a context size). Cleared by the agent pane; read by
         *  nothing. Use "agent:context". */
        "term:ctx-tokens"?: number | null;
        "session:start_ts_ms"?: number;
        "session:last_activity_ms"?: number;
        "session:line_count"?: number;
        "subagent:*"?: boolean;
        "subagent:id"?: string;
        "subagent:slug"?: string;
        "subagent:parent"?: string;
        "subagent:session"?: string;
        // Selected section of a sectioned pane, meta-backed so it survives a
        // block remount and names the pane (section-pane.tsx).
        "connectors:section"?: "accounts" | "mcp" | "remotes" | "assistants";
        /** The block id of the pane that was split to open this Shortcuts pane: its Terminal and Files tiles start where that pane was. */
        "shortcuts:from"?: string;
        "memory:section"?: "global" | "personal" | "skills" | "bundles";
        "swarm:section"?: "supervisor" | "broadcast";
        /** The Swarm sections that are open, Broadcast and Supervise (swarm-section.ts). */
        "swarm:open"?: ("supervisor" | "broadcast")[];
        "warden:section"?: "jobs";
        /** The Drone pane's selected section: Jobs (its default) or Drones (the cards and builder). */
        "drone:section"?: "jobs" | "drones";
        /** A saved drone to put on the canvas, set by a link from elsewhere (the Jobs tab's Open graph) and cleared once shown. Read by the Drone pane. */
        "drone:open"?: string | null;
        /** One-shot job to open in the Drone pane's Jobs view, set by the builder's Open job and cleared once selected. */
        "drone:job"?: string | null;
        /** A Kanban task to open in the drawer, set by a link from elsewhere (a Swarm row's task chip) and cleared once opened. Read by the Kanban pane. */
        "kanban:open"?: string | null;
        /** The Kanban pane shows one lane per repository. */
        "kanban:lanes"?: boolean;
        /** The Kanban's columns folded to a strip, by column id (kanban-columns.ts). */
        "kanban:collapsed"?: string[];
        /** The Kanban board the pane shows, by slug; the default board when absent (kanban-boards.ts). */
        "kanban:board"?: string | null;
        // The Vault's own section, within the Vault pane.
        "vault:section"?: "personal" | "cards" | "api-keys" | "logins" | "notes" | "kept" | "activity";
        // The Vault the lists are narrowed to, by id; none for all of them (vault-model.ts).
        "vault:vault"?: string | null;
        // An agent's Vault request to open the form for (vault-model.ts); cleared once shown.
        "vault:request"?: string | null;
        // The note on what may ask the person, dismissed (vault-model.ts).
        "vault:prompts-read"?: boolean | null;
        // Set once by quick-fork.ts right after a fork lands on a provider
        // with no --fork-session equivalent and a parent session existed to
        // lose; ForkProviderFallbackBanner (agent-view.tsx) reads it.
        // SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md §4.4.
        "quickfork:noHistoryFallback"?: boolean;
        // The client's: the open workspace (a named set of windows), its name,
        // and which older copy a launch had to open, if one
        // (srv `user_workspace.rs`, SPEC_WORKSPACES_2026_10_23.md).
        "workspace:current"?: string;
        "workspace:name"?: string;
        "workspace:restored_from"?: "previous" | "pre_upgrade" | null;
    };

    // tsgenmeta.MethodMeta
    type MethodMeta = {
        Desc: string;
        ArgNames: string[];
        ReturnDesc: string;
    };

    // wconfig.MimeTypeConfigType
    type MimeTypeConfigType = {
        icon: string;
        color: string;
    };

    // waveobj.ORef
    type ORef = string;

    // iochantypes.Packet
    type Packet = {
        Data: string;
        Checksum: string;
    };

    // wshrpc.PathCommandData
    type PathCommandData = {
        pathtype: string;
        open: boolean;
        openexternal: boolean;
        tabid: string;
    };

    // waveobj.Point
    type Point = {
        x: number;
        y: number;
    };

    // uctypes.RateLimitInfo
    type RateLimitInfo = {
        req: number;
        reqlimit: number;
        preq: number;
        preqlimit: number;
        resetepoch: number;
        unknown?: boolean;
    };

    // wshrpc.RemoteInfo
    type RemoteInfo = {
        clientarch: string;
        clientos: string;
        clientversion: string;
        shell: string;
    };

    // wshutil.RpcMessage
    type RpcMessage = {
        command?: string;
        reqid?: string;
        resid?: string;
        timeout?: number;
        route?: string;
        authtoken?: string;
        source?: string;
        cont?: boolean;
        cancel?: boolean;
        error?: string;
        datatype?: string;
        data?: any;
    };

    // wshrpc.RpcOpts
    type RpcOpts = {
        timeout?: number;
        noresponse?: boolean;
        route?: string;
    };

    // waveobj.RuntimeOpts
    type RuntimeOpts = {
        termsize?: TermSize;
        winsize?: WinSize;
    };

    // webcmd.SetBlockTermSizeWSCommand
    type SetBlockTermSizeWSCommand = {
        wscommand: "setblocktermsize";
        blockid: string;
        termsize: TermSize;
    };

    // wconfig.SettingsType
    type SettingsType = {
        "app:*"?: boolean;
        "app:defaultnewblock"?: string;
        "app:showoverlayblocknums"?: boolean;
        /** Check for a newer release in the background (absent = on). */
        "update:auto"?: boolean;
        /** Download and stage a newer release by itself (absent = on). */
        "update:autodownload"?: boolean;
        "term:*"?: boolean;
        "term:fontsize"?: number;
        "term:fontfamily"?: string;
        "term:theme"?: string;
        "term:disablewebgl"?: boolean;
        "term:localshellpath"?: string;
        "term:localshellopts"?: string[];
        "term:scrollback"?: number;
        "term:durable"?: boolean;
        "term:tmuxfallback"?: boolean;
        "tmux:path"?: string;
        "tmux:control"?: boolean;
        "term:copyonselect"?: boolean;
        "term:transparency"?: number;
        "term:scrollsensitivity"?: number;
        "term:allowbracketedpaste"?: boolean;
        "term:shiftenternewline"?: boolean;
        "term:macoptionismeta"?: boolean;
        "browser:searchsuggestions"?: boolean;
        /** Downloads in a browser pane open the Save As dialog. On unless false; off saves into Downloads. */
        "browser:askdownloadlocation"?: boolean;
        /** Hidden browser panes hibernate (SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md). On unless false. */
        "browser:hibernate"?: boolean;
        /** Minutes a browser pane is hidden before it hibernates (default 30). */
        "browser:hibernateafter"?: number;
        /** Sites whose browser panes never hibernate, by origin or host. */
        "browser:keepawakesites"?: string[];
        /** The most one job run may spend, in US dollars (default 5). */
        "jobs:cap:runusd"?: number;
        /** The most one job may spend in a local calendar day (default 20). */
        "jobs:cap:jobdayusd"?: number;
        /** The most all job runs on one account may spend in a local calendar day (default 50). */
        "jobs:cap:accountdayusd"?: number;
        /** The most messages one job may send a day to an agent other than its owner (default 24). */
        "jobs:cap:messagesday"?: number;
        /** User shortcut overrides (frontend/app/keybindings/registry.ts `setUserKeybindings`). */
        "keybindings"?: { key?: string; command: string; when?: string; platform?: "mac" | "other" }[];
        "term:predictiveecho"?: boolean;
        "term:predictiveecho:thresholdms"?: number;
        "term:showstatsbadge"?: boolean;
        "term:agentmaxruntimehours"?: number;
        "term:agentidletimeoutmins"?: number;
        "cmd:env"?: {[key: string]: string};
        "blockheader:*"?: boolean;
        "blockheader:showblockids"?: boolean;
        "tab:confirmclose"?: boolean;
        "mouse:sidebuttons"?: boolean;
        "splash:disabled"?: boolean;
        "app:runinbackground"?: boolean;
        "app:showtray"?: boolean;
        "app:startatlogin"?: boolean;
        "app:devmode"?: boolean;
        "app:locale"?: string;
        "widget:*"?: boolean;
        "widget:icononly"?: boolean;
        /** Pinned widget-bar icons, in order: a built-in's short name (`agent` for `defwidget@agent`), or an installed package widget's full key (`ext@<id>/<pane>`). */
        "widget:pinned"?: string[];
        /** Widget-bar entries the user hid, as full keys (`defwidget@drone`). */
        "widget:hidden"?: string[];
        /** The widget keys opened last, newest first (at most 12): the Shortcuts pane's tile order. */
        "launcher:recent"?: string[];
        "statusbar:showmuxbuscloud"?: boolean;
        "window:*"?: boolean;
        "window:transparent"?: boolean;
        /** Reload an idle window over its memory budget (absent = on). */
        "window:autorecycle"?: boolean;
        "window:blur"?: boolean;
        "window:opacity"?: number;
        "window:bgcolor"?: string;
        /** @deprecated Ignored: motion follows the system (SPEC_MOTION_TIERS_AND_STYLESHEET_DRY_2026_10_15). */
        /** Live reflow while a pane is dragged: the other panes glide to where the drop leaves them (SPEC_LIVE_REFLOW_PANE_DRAG_2026_11_06). Default off. */
        "debug:layoutreadprobe"?: boolean;
        "layout:livereflow"?: boolean;
        /** Dreams (background memory organizing): on only when the person turns it on. Default off. */
        "agents:retire:auto"?: boolean;
        "dreams:enabled"?: boolean;
        /** Also read finished conversations into the history layer, on the private cloud route only. Default off. */
        "dreams:history"?: boolean;
        "dreams:lessons"?: boolean;
        /** Agents whose Dreams passes wait for a person even in autonomous mode: their ids. Default none. */
        "dreams:reviewfirst"?: string[];
        "pollination:enabled"?: boolean;
        /** The model a Dreams pass runs on. Default claude-sonnet-5-5. */
        "dreams:model"?: string;
        /** The most tokens one Dreams pass reads. Default 120000. */
        "dreams:maxtokens"?: number;
        /** Dreams: have a pass checked by a second model. "off" waits for a person with no check, "review" waits for a person with the checker's verdicts, "autonomous" applies a pass that passes. Default empty (autonomous where a second model can check, else off). */
        "dreams:mode"?: "" | "off" | "review" | "autonomous";
        /** Where a Dreams pass's model call goes: the agent's sign-in ("cli") or the private cloud route ("bedrock"). Default "cli". */
        "dreams:route"?: "cli" | "bedrock";
        /** The model that checks a Dreams pass, from another maker than the proposer. Default openai.gpt-oss-120b-1:0. */
        "dreams:checkmodel"?: string;
        /** Animations: which choice Settings shows. Absent is "smooth". */
        "animation:preset"?: "system" | "off" | "quick" | "smooth" | "slow" | "custom";
        /** Animation duration, percent of the designed timing, with "custom": 0, or 25 to 300 in steps of 5. */
        "animation:speed"?: number;
        /** Hover and fade polish, percent, with "custom": 0, or 25 to 300 in steps of 5. */
        "animation:polish"?: number;
        /** With "custom": replace slides, zooms and bounces with fades. */
        "animation:reducemovement"?: boolean;
        "window:tilegapsize"?: number;
        /** Draw the status bar (absent = on). */
        "window:showstatusbar"?: boolean;
        "window:magnifiedblockopacity"?: number;
        "window:magnifiedblocksize"?: number;
        "window:magnifiedblockblurprimarypx"?: number;
        "window:magnifiedblockblursecondarypx"?: number;
        "window:confirmclose"?: boolean;
        "window:confirmcloseworking"?: boolean;
        "window:keepinactivetabslaidout"?: boolean;
        "window:prewarmagenttabs"?: boolean;
        "window:lighttabshow"?: boolean;
        "window:drawtabonhover"?: boolean;
        "window:dimensions"?: string;
        "window:zoom"?: number;
        "window:theme"?: string;
        /** Per widget type (`meta.view`): a palette slot id overriding its built-in color, or `null` for none (a number is an older HSL hue, read as its slot). */
        "pane:colors"?: { [view: string]: string | number | null };
        /** What a person chose and the app remembers (the "Remembered choices" section of the schema). */
        "palette:recent"?: string[];
        "agentpicker:sortby"?: string;
        "agentcreate:lastruntime"?: string;
        "nativememory:sortby"?: string;
        "files:pinnedplaces"?: { path: string; connection?: string }[];
        "files:recentplaces"?: { path: string; connection?: string }[];
        "memoryeditor:split"?: { [surface: string]: number };
        "swarm:retiredrows"?: [string, number][];
        "toolchain:widgetports"?: { [widget: string]: number };
        "telemetry:*"?: boolean;
        "telemetry:interval"?: number;
        "telemetry:numpoints"?: number;
        "conn:*"?: boolean;
        "conn:helper"?: string;
        "conn:askbeforewshinstall"?: boolean;
        "conn:wshenabled"?: boolean;
        "network:lan_discovery"?: boolean;
        "network:remote_ops"?: boolean;
        "network:vault_sync"?: boolean;
        "jekt:tokenless_sends"?: boolean;
        "jekt:require_sealed"?: boolean;
        "cloud:publishpresence"?: boolean;
        "cloud:gateway"?: string;
        "swarm:sharesummaries"?: boolean;
        "voice:enabled"?: boolean;
        "voice:engine"?: string;
        "voice:groqApiKey"?: string;
        "voice:whisperCliPath"?: string;
        "voice:whisperModel"?: string;
        "voice:whisperModelPath"?: string;
        "voice:sendEnabled"?: boolean;
        "voice:sendPhrase"?: string;
        "voice:inputDeviceId"?: string;
        "notify:*"?: boolean;
        "notify:os:enabled"?: boolean;
        "notify:os:when"?: "unfocused" | "always" | "never";
        "notify:os:inputwaiting"?: boolean;
        "notify:os:turncompleted"?: boolean;
        "notify:os:turncompleted:external"?: boolean;
        "notify:os:turnerrored"?: boolean;
        "notify:os:agentcrashed"?: boolean;
        "notify:os:messageneedsreview"?: boolean;
        "notify:os:cloudsignedout"?: boolean;
        "notify:os:accountunavailable"?: boolean;
        "notify:os:jobfailed"?: boolean;
        "notify:os:vaultexpiring"?: boolean;
        "notify:pause:until"?: number;
        "notify:pause:allowattention"?: boolean;
        "notify:taskbar:attention"?: boolean;
        "notify:quiethours"?: string;
        "notify:os:preview"?: "redacted" | "full" | "none";
        "notify:os:summary"?: boolean;
        "notify:sounds:enabled"?: boolean;
        "notify:sounds:volume"?: number;
        "notify:sounds:suppresswhenfocused"?: boolean;
        "notify:sound:agent.turn.complete"?: boolean;
        "notify:sound:agent.turn.error"?: boolean;
        "notify:sound:agent.turn.interrupted"?: boolean;
        "notify:sound:agent.message.accepted"?: boolean;
        "notify:sound:agent.message.rejected"?: boolean;
        "notify:sound:agent.waiting.for.input"?: boolean;
        "notify:sound:agent.shutdown.pending"?: boolean;
        "notify:sounds:waiting:volume"?: number;
        "notify:tooltones:enabled"?: boolean;
        "notify:tooltones:volume"?: number;
        "notify:tooltones:scope"?: "all" | "focused";
        "notify:tooltones:flash"?: boolean;
        "notify:waiting:browser"?: boolean;
        "notify:waiting:toast"?: boolean;
        "notify:history"?: boolean;
        "notify:notices"?: boolean;
        "notify:notices:toast"?: boolean;
        "dnd:enabled"?: boolean;
        "dnd:concurrency"?: number;
        "dnd:agentinserttoken"?: boolean;
        "attachments:enabled"?: boolean;
        "attachments:maxfiles"?: number;
        "attachments:maxtotalmb"?: number;
        "attachments:sendmaxedge"?: number;
        "attachments:claudeinlinemax"?: number;
        "attachments:claudesessioninlinemb"?: number;
        "attachments:retentiondays"?: number;
        "agent:askquestiontimeoutms"?: number;
        "agent:compactat"?: number;
        "cli:usepath"?: string[];
        "agent:subagentmodel"?: string;
        "agent:exploremodel"?: string;
        "agent:compacthints"?: boolean;
        "agent:compacthintat"?: number;
        "agent:compactbackstopat"?: number;
        "agent:usagenoticeat"?: number;
        "agent:usagenoticehighat"?: number;
        "agent:freshhintat"?: number;
        "agent:overlapnotes"?: boolean;
        "agent:retryonreconnect"?: boolean;
        "kanban:reminders"?: boolean;
        "files:icons"?: string;
        "supervisor:enabled"?: boolean;
        "supervisor:steady:continuations"?: number;
        "supervisor:steady:minutes"?: number;
        "supervisor:drive:continuations"?: number;
        "supervisor:drive:minutes"?: number;
        "supervisor:noprogress"?: number;
        "supervisor:cooldown"?: number;
        "supervisor:hourly"?: number;
        "supervisor:daily"?: number;
        "supervisor:daily:agent"?: number;
        "supervisor:judge"?: "auto" | "claude" | "route" | "local";
        "supervisor:judge:route"?: string;
        "supervisor:judge:model"?: string;
        "supervisor:judge:local"?: string;
        "supervisor:autoworkers"?: boolean;
        "supervisor:stuck:minutes"?: number;
        "supervisor:stuck:toolminutes"?: number;
        "supervisor:stuck:overlong"?: number;
        "supervisor:notify:needsyou"?: boolean;
        "supervisor:notify:limit"?: boolean;
        "supervisor:notify:failed"?: boolean;
        "supervisor:notify:done"?: boolean;
        "agent:mcpselfheal"?: boolean;
        "agent:outdatedidsnotice"?: boolean;
        "agent:maystartagents"?: boolean;
        "agent:floatbrowsers"?: boolean;
        "browser:signintestmode"?: boolean;
        "browser:signintestdrivers"?: string[];
        "desktop:enabled"?: boolean;
        "desktop:blocklist"?: string[];
        "desktop:allowlist"?: string[];
        "desktop:grantminutes"?: number;
        "agent:accountfailover"?: boolean;
        "agent:transcriptframes"?: boolean;
        "agent:transcriptdeltas"?: boolean;
        "agent:turnscopedtail"?: boolean;
        "agent:livefeed"?: boolean;
        "agent:livefeedturns"?: number;
        "agent:previewskidnotches"?: number;
        "agent:container_memory"?: string | number;
        "agent:container_cpus"?: string | number;
        "agent:view"?: string | { thinking?: string; tools?: string; jekts?: string; notes?: string; context?: string };
        /** The agent's name, faint, repeated behind each agent pane: off, subtle or strong (SPEC_AGENT_PANE_WATERMARK_2026_11_30.md). Default subtle. */
        "agent:watermark"?: "off" | "subtle" | "strong";
        "markdown:streamtailinplace"?: boolean;
    };

    // waveobj.StickerClickOptsType
    type StickerClickOptsType = {
        sendinput?: string;
        createblock?: BlockDef;
    };

    // waveobj.StickerDisplayOptsType
    type StickerDisplayOptsType = {
        icon: string;
        imgsrc: string;
        svgblob?: string;
    };

    // waveobj.StickerType
    type StickerType = {
        stickertype: string;
        style: {[key: string]: any};
        clickopts?: StickerClickOptsType;
        display: StickerDisplayOptsType;
    };

    // wshrpc.SuggestionType
    type SuggestionType = {
        type: string;
        suggestionid: string;
        display: string;
        subtext?: string;
        icon?: string;
        iconcolor?: string;
        iconsrc?: string;
        matchpos?: number[];
        submatchpos?: number[];
        score?: number;
        "file:mimetype"?: string;
        "file:path"?: string;
        "file:name"?: string;
        "url:url"?: string;
    };

    // telemetrydata.TEvent
    type TEvent = {
        uuid?: string;
        ts?: number;
        tslocal?: string;
        event: string;
        props: TEventProps;
    };

    // telemetrydata.TEventProps
    type TEventProps = {
        "client:arch"?: string;
        "client:version"?: string;
        "client:initial_version"?: string;
        "client:buildtime"?: string;
        "client:osrelease"?: string;
        "client:isdev"?: boolean;
        "autoupdate:channel"?: string;
        "autoupdate:enabled"?: boolean;
        "localshell:type"?: string;
        "localshell:version"?: string;
        "loc:countrycode"?: string;
        "loc:regioncode"?: string;
        "settings:customwidgets"?: number;
        "settings:customaipresets"?: number;
        "settings:customsettings"?: number;
        "activity:activeminutes"?: number;
        "activity:fgminutes"?: number;
        "activity:openminutes"?: number;
        "activity:waveaiactiveminutes"?: number;
        "activity:waveaifgminutes"?: number;
        "app:firstday"?: boolean;
        "app:firstlaunch"?: boolean;
        "action:initiator"?: "keyboard" | "mouse";
        "debug:panictype"?: string;
        "block:view"?: string;
        "ai:backendtype"?: string;
        "ai:local"?: boolean;
        "wsh:cmd"?: string;
        "wsh:haderror"?: boolean;
        "conn:conntype"?: string;
        "onboarding:feature"?: "waveai" | "magnify" | "wsh";
        "onboarding:version"?: string;
        "onboarding:githubstar"?: "already" | "star" | "later";
        "display:height"?: number;
        "display:width"?: number;
        "display:dpr"?: number;
        "display:count"?: number;
        "display:all"?: any;
        "count:blocks"?: number;
        "count:tabs"?: number;
        "count:windows"?: number;
        "count:workspaces"?: number;
        "count:sshconn"?: number;
        "count:wslconn"?: number;
        "count:views"?: {[key: string]: number};
        "waveai:apitype"?: string;
        "waveai:model"?: string;
        "waveai:inputtokens"?: number;
        "waveai:outputtokens"?: number;
        "waveai:nativewebsearchcount"?: number;
        "waveai:requestcount"?: number;
        "waveai:toolusecount"?: number;
        "waveai:tooluseerrorcount"?: number;
        "waveai:tooldetail"?: {[key: string]: number};
        "waveai:premiumreq"?: number;
        "waveai:proxyreq"?: number;
        "waveai:haderror"?: boolean;
        "waveai:imagecount"?: number;
        "waveai:pdfcount"?: number;
        "waveai:textdoccount"?: number;
        "waveai:textlen"?: number;
        "waveai:firstbytems"?: number;
        "waveai:requestdurms"?: number;
        "waveai:widgetaccess"?: boolean;
        "waveai:feedback"?: "good" | "bad";
        $set?: TEventUserProps;
        $set_once?: TEventUserProps;
    };

    // telemetrydata.TEventUserProps
    type TEventUserProps = {
        "client:arch"?: string;
        "client:version"?: string;
        "client:initial_version"?: string;
        "client:buildtime"?: string;
        "client:osrelease"?: string;
        "client:isdev"?: boolean;
        "autoupdate:channel"?: string;
        "autoupdate:enabled"?: boolean;
        "localshell:type"?: string;
        "localshell:version"?: string;
        "loc:countrycode"?: string;
        "loc:regioncode"?: string;
        "settings:customwidgets"?: number;
        "settings:customaipresets"?: number;
        "settings:customsettings"?: number;
    };

    // waveobj.Tab
    type Tab = MuxObj & {
        name: string;
        layoutstate: string;
        blockids: string[];
    };

    // waveobj.TermSize
    type TermSize = {
        rows: number;
        cols: number;
    };

    // wconfig.TermThemeType
    type TermThemeType = {
        "display:name": string;
        "display:order": number;
        black: string;
        red: string;
        green: string;
        yellow: string;
        blue: string;
        magenta: string;
        cyan: string;
        white: string;
        brightBlack: string;
        brightRed: string;
        brightGreen: string;
        brightYellow: string;
        brightBlue: string;
        brightMagenta: string;
        brightCyan: string;
        brightWhite: string;
        gray: string;
        cmdtext: string;
        foreground: string;
        selectionBackground: string;
        background: string;
        cursor: string;
    };

    // uctypes.UIChat
    type UIChat = {
        chatid: string;
        apitype: string;
        model: string;
        apiversion: string;
        messages: UIMessage[];
    };

    // waveobj.UIContext
    type UIContext = {
        windowid: string;
        activetabid: string;
    };

    // uctypes.UIMessage
    type UIMessage = {
        id: string;
        role: string;
        metadata?: any;
        parts?: UIMessagePart[];
    };

    // uctypes.UIMessagePart
    type UIMessagePart = {
        type: string;
        text?: string;
        state?: string;
        toolCallId?: string;
        input?: any;
        output?: any;
        errorText?: string;
        providerExecuted?: boolean;
        sourceId?: string;
        url?: string;
        title?: string;
        filename?: string;
        mediaType?: string;
        id?: string;
        data?: any;
        providerMetadata?: {[key: string]: any};
    };

    // userinput.UserInputRequest
    type UserInputRequest = {
        requestid: string;
        querytext: string;
        responsetype: string;
        title: string;
        markdown: boolean;
        timeoutms: number;
        checkboxmsg: string;
        publictext: boolean;
        oklabel?: string;
        cancellabel?: string;
    };

    // userinput.UserInputResponse
    type UserInputResponse = {
        type: string;
        requestid: string;
        text?: string;
        confirm?: boolean;
        errormsg?: string;
        checkboxstat?: boolean;
    };

    type WSCommandType = {
        wscommand: string;
    } & ( SetBlockTermSizeWSCommand | BlockInputWSCommand | WSRpcCommand );

    // eventbus.WSEventType
    type WSEventType = {
        eventtype: string;
        oref?: string;
        data: any;
    };

    // webcmd.WSRpcCommand
    type WSRpcCommand = {
        wscommand: "rpc";
        message: RpcMessage;
    };

    // filestore.MuxFile
    type MuxFile = {
        zoneid: string;
        name: string;
        opts: FileOpts;
        createdts: number;
        size: number;
        modts: number;
        meta: {[key: string]: any};
    };

    // vdom.MuxKeyboardEvent
    type MuxKeyboardEvent = {
        type: "keydown"|"keyup"|"keypress"|"unknown";
        key: string;
        code: string;
        repeat?: boolean;
        location?: number;
        shift?: boolean;
        control?: boolean;
        alt?: boolean;
        meta?: boolean;
        cmd?: boolean;
        option?: boolean;
    };

    // wshrpc.MuxNotificationOptions
    type MuxNotificationOptions = {
        title?: string;
        body?: string;
        silent?: boolean;
    };

    // waveobj.MuxObj
    type MuxObj = {
        otype: string;
        oid: string;
        version: number;
        meta: MetaType;
    };

    // waveobj.Window
    type MuxWindow = MuxObj & {
        workspaceid: string;
        isnew?: boolean;
        pos: Point;
        winsize: WinSize;
        lastfocusts: number;
    };

    // wconfig.WebBookmark
    type WebBookmark = {
        url: string;
        title?: string;
        icon?: string;
        iconcolor?: string;
        iconurl?: string;
        "display:order"?: number;
    };

    // service.WebCallType
    type WebCallType = {
        service: string;
        method: string;
        uicontext?: UIContext;
        args: any[];
    };

    // service.WebReturnType
    type WebReturnType = {
        success?: boolean;
        error?: string;
        data?: any;
        updates?: import("@/types/rpc/MuxObjUpdate").MuxObjUpdate[];
    };

    // wshrpc.WebSelectorOpts
    type WebSelectorOpts = {
        all?: boolean;
        inner?: boolean;
    };

    // wconfig.WidgetConfigType
    type WidgetConfigType = {
        "display:order"?: number;
        /** Shown only inside its parent group's flyout, not on the bar, in More or in the pane pickers. Not the user's Hidden (`widget:hidden`). Older files call this `display:hidden`. */
        "display:grouponly"?: boolean;
        "display:pinned"?: boolean;
        icon?: string;
        color?: string;
        label?: string;
        description?: string;
        magnified?: boolean;
        /** A click brings back the pane already open instead of opening another (a pane a person manages). */
        singleton?: boolean;
        /** Where a click looks for the pane it brings back: this window ("window", the default) or every window ("app"). */
        scope?: string;
        children?: string[];
        /** A third-party pane tab's ES module (Pane Tab contract Phase 6). */
        module?: string;
        /** The section of a sectioned pane it opens on; srv has already written it into `blockdef.meta` as `<view>:section` (pane-sections.ts). */
        section?: string;
        blockdef: BlockDef;
    };

    // waveobj.WinSize
    type WinSize = {
        width: number;
        height: number;
    };

    // waveobj.Workspace
    type Workspace = MuxObj & {
        name?: string;
        tabids: string[];
        pinnedtabids: string[];
        activetabid: string;
        /** The panes pinned to the window (at most one); each is a pane of one of the workspace's tabs. */
        pins?: PinRecord[];
    };

    // pin::PinRecord (crates/common/src/pin.rs): a pinned pane. It stays in its own tab; its place is read from that tab's layout.
    type PinRecord = {
        blockid: string;
        /** The order the pins were made in. */
        order: number;
    };

    // waveobj.WorkspaceListEntry
    type WorkspaceListEntry = {
        workspaceid: string;
        windowid: string;
    };

    // wshrpc.WshServerCommandMeta
    type WshServerCommandMeta = {
        commandtype: string;
    };


    // The ONLY native-memory type still hand-written here; its siblings are now
    // ts-rs-generated under frontend/types/rpc/ and re-exported from
    // app/store/rpc-api/native-memory.ts. This one cannot be generated: `detail`
    // is a `serde_json::Value` the frontend treats as an optional property, and
    // ts-rs rejects `#[ts(optional)]` on non-`Option<T>` fields. Keep it in sync
    // with crates/srv-core/src/backend/rpc_types/native_memory.rs by hand.
    // wshrpc.NativeMemoryWriteProvenance — optional caller-supplied context
    // for a memory write, see SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md §4.1.
    type NativeMemoryWriteProvenance = {
        source: string; // "human" | "agent_inferred" | "jekt" | ...
        detail?: unknown;
    };

}

export {}
