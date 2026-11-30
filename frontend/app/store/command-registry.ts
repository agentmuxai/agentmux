// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Global command registry — the single source of truth for all palette commands.
// Both the Ctrl+P UI and the `run_command` IPC endpoint use this registry.

import { atoms, getApi } from "@/app/store/global";
import { createBlock } from "@/app/store/block-layout-actions";
import { handleSplitHorizontal, handleSplitVertical } from "@/app/store/keymodel-blockcreate";
import { switchTab } from "@/app/store/keymodel-nav";
import { createTab } from "@/app/store/tab-actions";
import { hostHas } from "@/util/host-caps";
import { WorkspaceService } from "@/app/store/services";
import { getLayoutModelForStaticTab, NavigateDirection } from "@/layout/index";
import { fireAndForget } from "@/util/util";
import { genericClose, simpleCloseStaticTab } from "@/app/store/keymodel-nav";
import { openCommandPalette } from "@/app/store/open-command-palette";
import { openConfigFileOrTell } from "@/app/util/open-config-file";
import { setAnimationPreset } from "@/app/store/animation-config";
import { zoomIn, zoomOut, zoomReset } from "@/app/store/zoom";
import { zoomPartCommands } from "@/app/store/zoom-part-commands";
import { openPane } from "@/app/store/palette-open-pane";
import { openWidgetCommands, widgetEntries } from "@/app/store/palette-open-commands";
import { keyCommandEntries } from "@/app/store/palette-key-commands";
import { clearRecentEntry } from "@/app/store/palette-recent";
import { openNewWindowFromHere } from "@/app/store/window-appearance";
import { userInThisWindow } from "@/app/store/input-owner";
import { openConnectors, openMemory } from "@/app/store/section-panes";
import { runViewAction } from "@/app/store/view-actions";
import { openOrFocusPaneByView } from "@/app/store/block-component-registry";
import { openViewForPerson } from "@/app/deeplinks/open-view";
import { openKeyboardSettings } from "@/app/store/keyboard-focus-request";
import { toggleStatusBar } from "@/app/statusbar/status-bar-visibility";
import { devModeOn, toggleDevMode } from "@/app/store/dev-mode";
import { paneHistoryBack, paneHistoryForward } from "@/app/store/pane-history";
import { sectionMetaOf } from "@/app/store/pane-sections";
import { browserPauseAll, setAgentBrowsingPaused } from "@/app/store/browser-pause-all";

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

export interface CommandEntry {
    id: string;
    label: string;
    category: string;
    icon?: string;
    iconColor?: string;
    /** An agent's provider ("claude", "codex"): the palette draws that provider's own logo for the row when it has no icon-font `icon`. */
    provider?: string;
    /** An agent's stored identity colour (`#rrggbb`): the palette draws it in the theme's identity tone, as the agent's pane, tab and Swarm row do. */
    identity?: string;
    /** More words the palette's search matches, beyond the label. */
    keywords?: string;
    /** Secondary text the palette shows after the label, and searches (an agent's seat and state). */
    detail?: string;
    /** The id whose key the palette shows on this row, for a command that is the same action as a pane's own key command
     *  (the agent view's "Find in conversation" shows the key of `pane:find`). Absent: the row's own id. */
    keyOf?: string;
    /** Left out of the palette; still runs by id (a menu, a keybinding). */
    hidden?: boolean;
    /** A host capability the command needs. Without it the command is left
     *  out of the palette and `run` declines it (docs/specs/SPEC_HOST_API_SEAM_2026_09_26.md). */
    requires?: keyof HostCaps;
    /** A condition that must hold, read each time the palette lists commands
     *  and each time `run` is asked (dev mode, for the developer commands). */
    when?: () => boolean;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    /** `forceNew`: the person held Shift (opens a new pane even for a singleton). */
    execute: (opts?: { forceNew?: boolean }) => void | Promise<any>;
}

/** Can `entry` run on this host? */
export function isCommandAvailable(entry: CommandEntry): boolean {
    return (entry.requires == null || hostHas(entry.requires)) && (entry.when == null || entry.when());
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

class CommandRegistry {
    private commands = new Map<string, CommandEntry>();
    private providers: Array<() => CommandEntry[]> = [];

    /** Adds entries computed each time the commands are listed (the widget bar's, which a person edits). A registered entry of the same id wins. */
    addProvider(provider: () => CommandEntry[]): () => void {
        if (!this.providers.includes(provider)) this.providers.push(provider);
        return () => {
            this.providers = this.providers.filter((p) => p !== provider);
        };
    }

    /** Adds or replaces `entry`; returns what removes it (only while it is
     *  still the entry registered under its id). */
    register(entry: CommandEntry): () => void {
        this.commands.set(entry.id, entry);
        return () => {
            if (this.commands.get(entry.id) === entry) this.commands.delete(entry.id);
        };
    }

    get(id: string): CommandEntry | undefined {
        return this.commands.get(id) ?? this.provided().find((c) => c.id === id);
    }

    all(): CommandEntry[] {
        const own = Array.from(this.commands.values());
        const taken = new Set(own.map((c) => c.id));
        return [...own, ...this.provided().filter((c) => !taken.has(c.id))];
    }

    private provided(): CommandEntry[] {
        return this.providers.flatMap((provider) => provider());
    }

    run(id: string): boolean {
        const cmd = this.get(id);
        if (!cmd || !isCommandAvailable(cmd)) return false;
        fireAndForget(async () => {
            await cmd.execute();
        });
        return true;
    }
}

export const commandRegistry = new CommandRegistry();

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------









// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

/** The "Open" commands for a terminal, an agent, system info, Tower and Kanban. */
function registerOpenCommands(): void {
    commandRegistry.register({
        id: "open:terminal",
        label: "Open Terminal",
        category: "Open",
        icon: "terminal",
        execute: () => createBlock({ meta: { view: "term", controller: "shell" } }),
    });
    commandRegistry.register({
        id: "open:agent",
        label: "Open Agent",
        category: "Open",
        icon: "wand-magic-sparkles",
        iconColor: "#cc785c",
        execute: () =>
            createBlock({ meta: { view: "agent", controller: "cmd", cmd: "", "cmd:args": [], "cmd:interactive": true, "cmd:runonstart": false } }),
    });
    commandRegistry.register({
        id: "open:sysinfo",
        label: "Open System Info",
        category: "Open",
        icon: "chart-line",
        execute: () => createBlock({ meta: { view: "sysinfo" } }),
    });
    commandRegistry.register({
        id: "open:tower",
        label: "Open Tower (Task Manager)",
        category: "Open",
        icon: "tower-observation",
        execute: (opts) => openPane({ meta: { view: "tower" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "new:tower",
        label: "New Tower (Task Manager)",
        category: "Open",
        icon: "tower-observation",
        execute: () => openPane({ meta: { view: "tower" } }, true),
    });
    commandRegistry.register({
        id: "open:kanban",
        label: "Open Kanban",
        category: "Open",
        icon: "table-columns",
        execute: (opts) => openPane({ meta: { view: "kanban" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "new:kanban",
        label: "New Kanban",
        category: "Open",
        icon: "table-columns",
        execute: () => openPane({ meta: { view: "kanban" } }, true),
    });
}

/** The "Open" commands for the other views: Vault, Audit, Jobs, Help, Swarm, Files and Remotes. */
function registerOpenViewCommands(): void {
    commandRegistry.register({
        id: "open:vault",
        label: "Open Vault",
        category: "Open",
        icon: "lock",
        execute: (opts) => openPane({ meta: { view: "vault" } }, opts?.forceNew),
    });
    // The History pane is the Audit pane's Conversations section. The command stays for a key binding saved
    // against it (Ctrl+Shift+O then H), and is not listed in the palette: "Open Audit" is.
    commandRegistry.register({
        id: "open:history",
        label: "Open Conversations",
        category: "Open",
        icon: "users",
        hidden: true,
        // An Audit pane already open is switched to Conversations (focusMeta sets the section on it); Shift opens another.
        execute: (opts) => {
            const meta = sectionMetaOf("audit", "conversations");
            return opts?.forceNew ? openPane({ meta: { view: "audit", ...meta } }, true) : openOrFocusPaneByView("audit", { meta: { view: "audit", ...meta } }, meta);
        },
    });
    commandRegistry.register({
        id: "open:audit",
        label: "Open Audit",
        category: "Open",
        icon: "list-check",
        execute: (opts) => openPane({ meta: { view: "audit" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "open:jobs",
        label: "Open Jobs",
        category: "Open",
        icon: "calendar-check",
        execute: (opts) => openPane({ meta: { view: "warden", "warden:section": "jobs" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "open:help",
        label: "Open Help",
        category: "Open",
        icon: "circle-question",
        execute: (opts) => openPane({ meta: { view: "help" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "new:help",
        label: "New Help",
        category: "Open",
        icon: "circle-question",
        execute: () => openPane({ meta: { view: "help" } }, true),
    });
    commandRegistry.register({
        id: "open:atlas",
        label: "Open Atlas",
        category: "Open",
        icon: "map",
        execute: (opts) => openPane({ meta: { view: "atlas" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "open:swarm",
        label: "Open Swarm",
        category: "Open",
        icon: "people-group",
        iconColor: "#f59e0b",
        execute: (opts) => openPane({ meta: { view: "swarm" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "new:swarm",
        label: "New Swarm",
        category: "Open",
        icon: "people-group",
        iconColor: "#f59e0b",
        execute: () => openPane({ meta: { view: "swarm" } }, true),
    });
    commandRegistry.register({
        id: "open:files",
        label: "Open Files",
        category: "Open",
        icon: "folder-open",
        execute: () => createBlock({ meta: { view: "files" } }),
    });
    commandRegistry.register({
        id: "open:remotes",
        label: "Open Remotes",
        category: "Open",
        icon: "server",
        // A new Connectors pane on its Remotes section, so several can be open.
        execute: () => createBlock({ meta: { view: "connectors", "connectors:section": "remotes" } }),
    });
}

/** The "Split" commands. */
function registerSplitCommands(): void {
    commandRegistry.register({
        id: "split:right",
        label: "Split Right",
        category: "Split",
        icon: "table-columns",
        // What its key does (a Shortcuts pane that starts where the focused pane was).
        execute: () => handleSplitHorizontal("after"),
    });
    commandRegistry.register({
        id: "split:down",
        label: "Split Down",
        category: "Split",
        icon: "table-list",
        execute: () => handleSplitVertical("after"),
    });
}

/** The "Window" commands. */
function registerWindowCommands(): void {
    // Only a browser signed in to a headless srv has a session of its own to end.
    commandRegistry.register({
        id: "window:sign-out-this-browser",
        label: "Sign Out of This Browser",
        category: "Window",
        icon: "right-from-bracket",
        keywords: "log out logout session headless sign out",
        when: () => typeof getApi().signOutThisBrowser === "function",
        execute: () => fireAndForget(async () => getApi().signOutThisBrowser?.()),
    });
    commandRegistry.register({
        id: "window:sign-out-everywhere",
        label: "Sign Out of Every Browser",
        category: "Window",
        icon: "right-from-bracket",
        keywords: "log out logout session headless sign out all every browsers",
        when: () => typeof getApi().signOutEverywhere === "function",
        execute: () => fireAndForget(async () => getApi().signOutEverywhere?.()),
    });
    commandRegistry.register({
        id: "window:new",
        label: "New Window",
        category: "Window",
        icon: "clone",
        requires: "multiWindow",
        execute: () => openNewWindowFromHere().catch(console.error),
    });
    commandRegistry.register({
        id: "pane:redock",
        label: "Redock floating pane",
        category: "Pane",
        icon: "window-restore",
        // Only a floating pane's window acts on it; anywhere else it does nothing.
        execute: () => runViewAction("redockThisFloater"),
    });
    commandRegistry.register({
        id: "window:close",
        label: "Close Window",
        category: "Window",
        icon: "xmark",
        // Keeps it in the workspace as a closed window; warns first when an
        // agent in it is working. Loaded when run: window-close.ts reads the
        // window's stores, which pane code must not import.
        execute: () =>
            fireAndForget(async () => {
                const { requestCloseWindow } = await import("@/app/window/window-close");
                await requestCloseWindow();
            }),
    });
}

/** The workspace commands (SPEC_WORKSPACES_2026_10_23.md §3.2). */
function registerWorkspaceCommands(): void {
    // Loaded when run, like window-close.ts: the actions read the window's stores.
    const workspaceCommand = (
        id: string,
        label: string,
        icon: string,
        run: (m: typeof import("@/app/window/workspaces")) => Promise<void> | void
    ) =>
        commandRegistry.register({
            id,
            label,
            category: "Workspace",
            icon,
            keywords: "workspace windows",
            execute: () => fireAndForget(async () => run(await import("@/app/window/workspaces"))),
        });
    workspaceCommand("workspace:new", "New Workspace…", "plus", (m) => m.newWorkspace());
    workspaceCommand("workspace:open", "Open Workspace…", "folder-open", (m) => m.openWorkspacePicker());
    workspaceCommand("workspace:rename", "Rename Workspace…", "pen", (m) => m.renameWorkspacePrompt());
    workspaceCommand("workspace:delete", "Delete Workspace…", "trash-can", (m) => m.deleteWorkspacePrompt());
    workspaceCommand("workspace:export", "Export Workspace…", "file-export", (m) => m.exportWorkspace());
    workspaceCommand("workspace:import", "Import Workspace…", "file-import", (m) => m.importWorkspace());
    // The way out of a window that shows nothing or has stopped following its tabs:
    // it reloads at once, where "Free Memory" waits for what a reload would lose.
    commandRegistry.register({
        id: "window:reload",
        label: "Reload Window",
        category: "Window",
        icon: "rotate-right",
        keywords: "reload refresh blank stuck frozen empty broken",
        execute: () => getApi().reloadWindow(),
    });
    commandRegistry.register({
        id: "window:recycle",
        label: "Reload Window (Free Memory)",
        category: "Window",
        icon: "rotate-right",
        keywords: "memory reload refresh recycle free",
        execute: () => {
            void import("@/app/store/recycle").then(({ recycleWindow }) => recycleWindow("command"));
        },
    });
    // Browser-pane hibernation, by hand while its policy is a spike
    // (SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md §9).
    commandRegistry.register({
        id: "browser:hibernate-hidden",
        label: "Hibernate Hidden Browser Panes",
        category: "Window",
        icon: "moon",
        keywords: "memory sleep hibernate browser free",
        execute: () => runViewAction("hibernateHiddenBrowserPanes"),
    });
    commandRegistry.register({
        id: "browser:wake-all",
        label: "Wake Sleeping Browser Panes",
        category: "Window",
        icon: "sun",
        keywords: "wake hibernate browser",
        execute: () => runViewAction("wakeAllBrowserPanes"),
    });
    commandRegistry.register({
        id: "window:minimize",
        label: "Minimize Window",
        category: "Window",
        icon: "window-minimize",
        execute: () => getApi().minimizeWindow(),
    });
    commandRegistry.register({
        id: "window:maximize",
        label: "Toggle Maximize",
        category: "Window",
        icon: "window-maximize",
        execute: () => getApi().maximizeWindow(),
    });
}

/** The "Tab" commands. */
function registerTabCommands(): void {
    commandRegistry.register({
        id: "tab:new",
        label: "New Tab",
        category: "Tab",
        icon: "plus",
        execute: () => createTab(),
    });
    commandRegistry.register({
        id: "tab:close",
        label: "Close Tab",
        category: "Tab",
        icon: "xmark",
        // What its key does: the close-confirmation (the setting, an agent at work) and the last-tab guard.
        execute: () => simpleCloseStaticTab(),
    });
    commandRegistry.register({
        id: "tab:next",
        label: "Next Tab",
        category: "Tab",
        execute: () => switchTab(1),
    });
    commandRegistry.register({
        id: "tab:prev",
        label: "Previous Tab",
        category: "Tab",
        execute: () => switchTab(-1),
    });
}

/** The "Pane" commands. */
function registerPaneCommands(): void {
    commandRegistry.register({
        id: "pane:close",
        label: "Close Pane",
        category: "Pane",
        icon: "xmark",
        // What its key does: closes the focused pane, or the tab when it has none left.
        execute: () => genericClose(),
    });
    commandRegistry.register({
        id: "pane:magnify",
        label: "Toggle Magnify",
        category: "Pane",
        icon: "up-right-and-down-left-from-center",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            const focusedNode = layoutModel.focusedNode?.();
            if (focusedNode != null) {
                layoutModel.magnifyNodeToggle(focusedNode.id);
            }
        },
    });
    commandRegistry.register({
        id: "pane:history:back",
        label: "Back to Previous Pane",
        category: "Pane",
        icon: "arrow-left",
        execute: () => paneHistoryBack(),
    });
    commandRegistry.register({
        id: "pane:history:forward",
        label: "Forward to Next Pane",
        category: "Pane",
        icon: "arrow-right",
        execute: () => paneHistoryForward(),
    });
    commandRegistry.register({
        id: "pane:focus:right",
        label: "Focus Pane Right",
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Right);
        },
    });
    commandRegistry.register({
        id: "pane:focus:left",
        label: "Focus Pane Left",
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Left);
        },
    });
    commandRegistry.register({
        id: "pane:focus:up",
        label: "Focus Pane Up",
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Up);
        },
    });
    commandRegistry.register({
        id: "pane:focus:down",
        label: "Focus Pane Down",
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Down);
        },
    });
}

/** The developer commands, which run only in dev mode. */
function registerDevCommands(): void {
    commandRegistry.register({
        id: "dev:devtools",
        label: "Toggle DevTools",
        category: "Dev",
        icon: "code",
        when: devModeOn,
        execute: () => getApi().toggleDevtools(),
    });
    commandRegistry.register({
        id: "dev:restart_backend",
        label: "Restart Backend",
        category: "Window",
        icon: "rotate",
        execute: () => getApi().restartBackend().catch(console.error),
    });
    commandRegistry.register({
        id: "dev:open_settings",
        label: "Open Settings File",
        category: "Window",
        icon: "cog",
        execute: async () => {
            await openConfigFileOrTell("settings.json");
        },
    });
    commandRegistry.register({
        id: "dev:open_widgets_file",
        label: "Open Widgets File",
        category: "Window",
        icon: "puzzle-piece",
        keywords: "widgets.json edit custom widgets config",
        execute: async () => {
            await openConfigFileOrTell("widgets.json");
        },
    });
    commandRegistry.register({
        id: "dev:open_settings_system",
        label: "Open Settings File in System Editor",
        category: "Window",
        icon: "arrow-up-right-from-square",
        keywords: "settings.json notepad default editor operating system",
        execute: async () => {
            try {
                await getApi().openSettingsFileInEditor();
            } catch (e) {
                console.error("[command-palette] Failed to open settings in the system editor:", e);
            }
        },
    });
}

/** The "View" commands, added for the native macOS menu bar (Phase 1). */
function registerViewCommands(): void {
    commandRegistry.register({
        id: "view:command-palette",
        label: "Command Palette",
        category: "View",
        icon: "magnifying-glass",
        execute: () => {
            void openCommandPalette();
        },
    });
    for (const preset of ["off", "quick", "smooth", "slow"] as const) {
        const name = preset[0].toUpperCase() + preset.slice(1);
        commandRegistry.register({
            id: `view:animations:${preset}`,
            label: `Animations: ${name}`,
            category: "View",
            icon: "wand-magic-sparkles",
            keywords: "animation motion speed reduce disable transitions animation:preset",
            execute: () => void setAnimationPreset(preset),
        });
    }
    commandRegistry.register({
        id: "view:statusbar:toggle",
        label: "Toggle Status Bar",
        category: "View",
        icon: "window-minimize",
        keywords: "hide show status bar footer window:showstatusbar",
        execute: () => toggleStatusBar(),
    });
    commandRegistry.register({
        id: "view:devmode:toggle",
        label: "Toggle Dev Mode",
        category: "View",
        icon: "code",
        keywords: "developer devtools inspect element app:devmode task dev debug build",
        execute: () => toggleDevMode(),
    });
    commandRegistry.register({
        id: "view:zoom:in",
        label: "Zoom In",
        category: "View",
        icon: "magnifying-glass-plus",
        execute: () => zoomIn(),
    });
    commandRegistry.register({
        id: "view:zoom:out",
        label: "Zoom Out",
        category: "View",
        icon: "magnifying-glass-minus",
        execute: () => zoomOut(),
    });
    commandRegistry.register({
        id: "view:zoom:reset",
        label: "Actual Size",
        category: "View",
        icon: "magnifying-glass",
        execute: () => zoomReset(),
    });
    // The same by part, for a pane whose parts zoom apart (the Editor's file tree and its document).
    for (const entry of zoomPartCommands()) commandRegistry.register(entry);
}

/** The app-level commands the native macOS menu bar also runs (Phase 1). */
function registerAppCommands(): void {
    commandRegistry.register({
        id: "app:connectors",
        label: "Connectors",
        category: "App",
        icon: "plug",
        keywords: "accounts sign in login mcp servers remotes ssh",
        execute: () => openConnectors(),
    });
    commandRegistry.register({
        id: "app:memory",
        label: "Memory",
        category: "App",
        icon: "brain",
        keywords: "global personal memory skills bundles abf",
        execute: () => openMemory(),
    });
    // The person's emergency stop on every pane an agent drives. srv refuses both ids to an agent
    // (`UI run_command`, ui_shortcuts.rs), so only this window's own user runs them.
    // The status bar item reads the switch from srv and keeps `browserPauseAll` current.
    commandRegistry.register({
        id: "browser:pauseAll",
        label: "Pause all agent browsing",
        category: "App",
        icon: "pause",
        keywords: "stop agents browser emergency freeze auto-approve",
        when: () => !browserPauseAll().paused,
        execute: () => setAgentBrowsingPaused(true),
    });
    commandRegistry.register({
        id: "browser:resumeAll",
        label: "Resume agent browsing",
        category: "App",
        icon: "play",
        keywords: "pause agents browser emergency unfreeze auto-approve",
        when: () => browserPauseAll().paused,
        execute: () => setAgentBrowsingPaused(false),
    });
    // Settings and Toolchain left the ☰ menu (SPEC_WORKSPACES_2026_10_23.md
    // §3); the palette is one of their ways in. The key binding's own handler
    // (keymodel.ts) runs first for Ctrl+, / Cmd+,.
    commandRegistry.register({
        id: "app:settings",
        label: "Settings",
        category: "App",
        icon: "cog",
        keywords: "preferences options configure",
        execute: () => fireAndForget(() => openViewForPerson("settings", "palette")),
    });
    commandRegistry.register({
        id: "settings:keyboard",
        label: "Customize keyboard shortcuts",
        category: "App",
        icon: "keyboard",
        keywords: "keybindings hotkeys rebind shortcuts keys settings",
        execute: () => fireAndForget(() => openKeyboardSettings()),
    });
    commandRegistry.register({
        id: "open:toolchain",
        label: "Open Toolchain",
        category: "Open",
        icon: "wrench",
        keywords: "cli install node npm git docker providers",
        execute: () => fireAndForget(() => openViewForPerson("toolchain", "palette")),
    });
    commandRegistry.register({
        id: "help:docs",
        label: "Online Docs",
        category: "Help",
        icon: "book",
        execute: () => {
            getApi().openExternal("https://docs.agentmux.ai");
        },
    });
}

/** The entries that follow the widget bar and the shortcut table (palette-open-commands.ts, palette-key-commands.ts). */
function registerBarAndKeyCommands(): void {
    for (const entry of [...openWidgetCommands(), ...keyCommandEntries(), clearRecentEntry]) commandRegistry.register(entry);
    commandRegistry.addProvider(widgetEntries);
}

export function registerDefaultCommands(): void {
    registerOpenCommands();
    registerOpenViewCommands();
    registerSplitCommands();
    registerWindowCommands();
    registerWorkspaceCommands();
    registerTabCommands();
    registerPaneCommands();
    registerDevCommands();
    registerViewCommands();
    registerAppCommands();
    registerBarAndKeyCommands();
}

// ---------------------------------------------------------------------------
// IPC event bridge
// ---------------------------------------------------------------------------

// Listen for `run_command` dispatched by the Rust IPC handler.
window.addEventListener("agentmux-run-command", ((e: CustomEvent) => {
    const id = e.detail?.id as string;
    if (!commandRegistry.run(id)) {
        console.warn(`[command-palette] Unknown command: ${id}`);
    }
}) as EventListener);

// Native macOS menu bar (Phase 1, SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03): the
// host broadcasts `menu:invoke` (via the generic `agentmux-event` channel) to
// every top-level window; only the FOCUSED window runs the command, so a menu
// action lands in the window the user is actually in. Routed through the same
// registry as the palette + AgentMux logo — the spec's single source of truth.
window.addEventListener("agentmux-event", ((e: CustomEvent) => {
    const detail = e.detail;
    if (!detail || detail.event !== "menu:invoke") return;
    // The window the user is in, also while one of its browser panes has the keys.
    if (!userInThisWindow()) return;
    const id = detail.payload?.commandId as string;
    if (!id) return;
    if (!commandRegistry.run(id)) {
        console.warn(`[menu] Unknown command: ${id}`);
    }
}) as EventListener);

// Listen for `open_agent` dispatched by the Rust IPC handler (MuxAPI).
// Creates a new agent pane with agentId pre-set so the AgentView auto-launches.
// Reads the persisted ui:zoom before block creation so term:zoom is seeded
// in the initial meta — this is the only open path for the normal user flow.
window.addEventListener("agentmux-open-agent", (async (e: CustomEvent) => {
    const agentId = e.detail?.agentId as string;
    if (!agentId) {
        console.warn("[open-agent] missing agentId");
        return;
    }
    try {
        const { createBlock } = await import("@/app/store/block-layout-actions");
        const { RpcApi } = await import("@/app/store/rpc-api");
        const { TabRpcClient } = await import("@/app/store/rpc-util");
        const meta: Record<string, unknown> = { view: "agent", agentId };
        try {
            const zoomContent = await RpcApi.GetAgentContentCommand(TabRpcClient, {
                agent_id: agentId,
                content_type: "ui:zoom",
            });
            if (zoomContent?.content) {
                const z = parseFloat(zoomContent.content);
                if (!isNaN(z) && z >= 0.5 && z <= 2.0 && Math.abs(z - 1.0) > 0.001) {
                    meta["term:zoom"] = z;
                }
            }
        } catch {
            // zoom lookup is best-effort — open the pane at default zoom
        }
        const blockId = await createBlock({ meta });
        console.log(`[open-agent] created agent pane ${blockId} for agent ${agentId}`);
    } catch (err) {
        console.error("[open-agent] failed:", err);
    }
}) as EventListener);
