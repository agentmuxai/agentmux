// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Global command registry — the single source of truth for all palette commands.
// Both the Ctrl+P UI and the `run_command` IPC endpoint use this registry.

import { askForFirstStart, firstStartOffered, foremanKnown } from "@/app/store/first-start-state";
import { t } from "@/app/i18n/i18n";
import { atoms, getApi } from "@/app/store/global";
import { paneIsPinned, togglePin } from "@/app/store/pin-actions";
import { focusedLayoutModel, focusedPaneBlockId } from "@/app/store/pin-focus";
import { createNewPaneBlock } from "@/app/store/block-layout-actions";
import { handleSplitHorizontal, handleSplitVertical } from "@/app/store/keymodel-blockcreate";
import { switchTab } from "@/app/store/keymodel-nav";
import { createTab } from "@/app/store/tab-actions";
import { hostHas } from "@/util/host-caps";
import { WorkspaceService } from "@/app/store/services";
import { getLayoutModelForStaticTab, NavigateDirection } from "@/layout/index";
import { toggleMaximize } from "@/layout/lib/layoutRestoreCover";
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
import { knownSrvPlatform } from "@/app/store/srv-info";
import { keyForSystem } from "@/app/store/system-words";
import { userInThisWindow } from "@/app/store/input-owner";
import { destinationCommands } from "@/app/store/palette-destination-commands";
import { runViewAction } from "@/app/store/view-actions";
import { openSectionForPerson, openViewForPerson } from "@/app/deeplinks/open-view";
import { openKeyboardSettings } from "@/app/store/keyboard-focus-request";
import { toggleStatusBar } from "@/app/statusbar/status-bar-visibility";
import { devModeOn, toggleDevMode } from "@/app/store/dev-mode";
import { paneHistoryBack, paneHistoryForward } from "@/app/store/pane-history";
import { sectionMetaOf } from "@/app/store/pane-sections";
import { tmuxSessionEntries } from "@/app/store/tmux-sessions";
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
    /** An agent on another computer: listed after this computer's in the same group. */
    elsewhere?: boolean;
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

/** The "Open" commands for a terminal, an agent, the places the deep-link registry names, and Tower. */
function registerOpenCommands(): void {
    commandRegistry.register({
        id: "open:terminal",
        get label() { return t("keys.open.terminal"); },
        category: "Open",
        icon: "terminal",
        execute: () => createNewPaneBlock({ meta: { view: "term", controller: "shell" } }),
    });
    commandRegistry.register({
        id: "open:agent",
        get label() { return t("cmd.open.agent"); },
        category: "Open",
        icon: "robot",
        iconColor: "#cc785c",
        execute: () =>
            createNewPaneBlock({ meta: { view: "agent", controller: "cmd", cmd: "", "cmd:args": [], "cmd:interactive": true, "cmd:runonstart": false } }),
    });
    // Settings, the Vault, Connectors, Memory, Kanban, the Swarm, System Info and Files: from the deep-link registry.
    for (const entry of destinationCommands()) commandRegistry.register(entry);
    commandRegistry.register({
        id: "open:move-in",
        get label() { return t("cmd.open.moveIn"); },
        category: "Open",
        icon: "truck-ramp-box",
        execute: (opts) => openPane({ meta: { view: "move-in" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "open:tower",
        get label() { return t(towerLabelKey("cmd.open.tower")); },
        category: "Open",
        icon: "tower-observation",
        execute: (opts) => openPane({ meta: { view: "tower" } }, opts?.forceNew),
    });
    // People is not a singleton: each pane shows one conversation or person, so Open and New both make a pane.
    commandRegistry.register({
        id: "open:people",
        get label() { return t("cmd.open.people"); },
        category: "Open",
        icon: "users",
        execute: (opts) => openPane({ meta: { view: "people" } }, opts?.forceNew),
    });
    // Open Tower makes a new pane every time, so this one is only for a key binding saved against it.
    commandRegistry.register({
        id: "new:tower",
        hidden: true,
        get label() { return t(towerLabelKey("cmd.new.tower")); },
        category: "Open",
        icon: "tower-observation",
        execute: () => openPane({ meta: { view: "tower" } }, true),
    });
    commandRegistry.register({
        id: "new:kanban",
        get label() { return t("cmd.new.kanban"); },
        category: "Open",
        icon: "table-columns",
        execute: () => openPane({ meta: { view: "kanban" } }, true),
    });
}

/** The "Open" commands for the other views: Audit, Jobs, Help, Atlas and Remotes. */
function registerOpenViewCommands(): void {
    // The History pane is the Audit pane's Conversations section. The command stays for a key binding saved
    // against it (Ctrl+Shift+O then H), and is not listed in the palette: "Open Audit" is.
    commandRegistry.register({
        id: "open:history",
        get label() { return t("cmd.open.conversations"); },
        category: "Open",
        icon: "users",
        hidden: true,
        // An Audit pane already open is switched to Conversations, through the resolver; Shift opens another.
        execute: (opts) =>
            opts?.forceNew ? openPane({ meta: { view: "audit", ...sectionMetaOf("audit", "conversations") } }, true) : openSectionForPerson("audit", "conversations", "palette"),
    });
    commandRegistry.register({
        id: "open:audit",
        get label() { return t("cmd.open.audit"); },
        category: "Open",
        icon: "list-check",
        execute: (opts) => openPane({ meta: { view: "audit" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "open:jobs",
        get label() { return t("cmd.open.jobs"); },
        category: "Open",
        icon: "calendar-check",
        // Label Open Runs (same command id): opens the Drone pane on Runs; Shift opens a new pane on Runs.
        execute: (opts) =>
            opts?.forceNew ? openPane({ meta: { view: "drone", ...sectionMetaOf("drone", "runs") } }, true) : openSectionForPerson("drone", "runs", "palette"),
    });
    commandRegistry.register({
        id: "open:help",
        get label() { return t("cmd.open.help"); },
        category: "Open",
        icon: "circle-question",
        execute: (opts) => openPane({ meta: { view: "help" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "new:help",
        get label() { return t("cmd.new.help"); },
        category: "Open",
        icon: "circle-question",
        execute: () => openPane({ meta: { view: "help" } }, true),
    });
    commandRegistry.register({
        id: "open:atlas",
        get label() { return t("cmd.open.atlas"); },
        category: "Open",
        icon: "map",
        execute: (opts) => openPane({ meta: { view: "atlas" } }, opts?.forceNew),
    });
    commandRegistry.register({
        id: "new:swarm",
        get label() { return t("cmd.new.swarm"); },
        // The pane's old name still finds it.
        keywords: "swarm",
        category: "Open",
        icon: "people-group",
        iconColor: "#f59e0b",
        execute: () => openPane({ meta: { view: "swarm" } }, true),
    });
    commandRegistry.register({
        id: "open:remotes",
        get label() { return t("cmd.open.remotes"); },
        category: "Open",
        icon: "server",
        // A new Connectors pane on its Remotes section, so several can be open.
        execute: () => createNewPaneBlock({ meta: { view: "connectors", "connectors:section": "remotes" } }),
    });
}

/** The "Split" commands. */
function registerSplitCommands(): void {
    commandRegistry.register({
        id: "split:left",
        get label() { return t("cmd.split.left"); },
        category: "Split",
        icon: "table-columns",
        execute: () => handleSplitHorizontal("before"),
    });
    commandRegistry.register({
        id: "split:right",
        get label() { return t("cmd.split.right"); },
        category: "Split",
        icon: "table-columns",
        // What its key does (a Shortcuts pane that starts where the focused pane was).
        execute: () => handleSplitHorizontal("after"),
    });
    commandRegistry.register({
        id: "split:up",
        get label() { return t("cmd.split.up"); },
        category: "Split",
        icon: "table-list",
        execute: () => handleSplitVertical("before"),
    });
    commandRegistry.register({
        id: "split:down",
        get label() { return t("cmd.split.down"); },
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
        get label() { return t("cmd.window.signOutThisBrowser"); },
        category: "Window",
        icon: "right-from-bracket",
        keywords: "log out logout session headless sign out",
        when: () => typeof getApi().signOutThisBrowser === "function",
        execute: () => fireAndForget(async () => getApi().signOutThisBrowser?.()),
    });
    commandRegistry.register({
        id: "window:sign-out-everywhere",
        get label() { return t("cmd.window.signOutEverywhere"); },
        category: "Window",
        icon: "right-from-bracket",
        keywords: "log out logout session headless sign out all every browsers",
        when: () => typeof getApi().signOutEverywhere === "function",
        execute: () => fireAndForget(async () => getApi().signOutEverywhere?.()),
    });
    commandRegistry.register({
        id: "window:new",
        get label() { return t("cmd.window.new"); },
        category: "Window",
        icon: "clone",
        requires: "multiWindow",
        execute: () => openNewWindowFromHere().catch(console.error),
    });
    commandRegistry.register({
        id: "pane:redock",
        get label() { return t("cmd.pane.redock"); },
        category: "Pane",
        icon: "window-restore",
        // Only a floating pane's window acts on it; anywhere else it does nothing.
        execute: () => runViewAction("redockThisFloater"),
    });
    commandRegistry.register({
        id: "window:close",
        get label() { return t("cmd.window.close"); },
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
        label: () => string,
        icon: string,
        run: (m: typeof import("@/app/window/workspaces")) => Promise<void> | void
    ) =>
        commandRegistry.register({
            id,
            get label() { return label(); },
            category: "Workspace",
            icon,
            keywords: "workspace windows",
            execute: () => fireAndForget(async () => run(await import("@/app/window/workspaces"))),
        });
    workspaceCommand("workspace:new", () => t("cmd.workspace.new"), "plus", (m) => m.newWorkspace());
    workspaceCommand("workspace:open", () => t("cmd.workspace.open"), "folder-open", (m) => m.openWorkspacePicker());
    workspaceCommand("workspace:rename", () => t("cmd.workspace.rename"), "pen", (m) => m.renameWorkspacePrompt());
    workspaceCommand("workspace:delete", () => t("cmd.workspace.delete"), "trash-can", (m) => m.deleteWorkspacePrompt());
    // The way out of a window that shows nothing or has stopped following its tabs:
    // it reloads at once, where "Free Memory" waits for what a reload would lose.
    commandRegistry.register({
        id: "window:reload",
        get label() { return t("cmd.window.reload"); },
        category: "Window",
        icon: "rotate-right",
        keywords: "reload refresh blank stuck frozen empty broken",
        execute: () => getApi().reloadWindow(),
    });
    commandRegistry.register({
        id: "window:recycle",
        get label() { return t("cmd.window.recycle"); },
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
        get label() { return t("cmd.browser.hibernateHidden"); },
        category: "Window",
        icon: "moon",
        keywords: "memory sleep hibernate browser free",
        execute: () => runViewAction("hibernateHiddenBrowserPanes"),
    });
    commandRegistry.register({
        id: "browser:wake-all",
        get label() { return t("cmd.browser.wakeAll"); },
        category: "Window",
        icon: "sun",
        keywords: "wake hibernate browser",
        execute: () => runViewAction("wakeAllBrowserPanes"),
    });
    commandRegistry.register({
        id: "window:minimize",
        get label() { return t("cmd.window.minimize"); },
        category: "Window",
        icon: "window-minimize",
        execute: () => getApi().minimizeWindow(),
    });
    commandRegistry.register({
        id: "window:maximize",
        get label() { return t("cmd.window.toggleMaximize"); },
        category: "Window",
        icon: "window-maximize",
        execute: () => getApi().maximizeWindow(),
    });
}

/** The "Tab" commands. */
function registerTabCommands(): void {
    commandRegistry.register({
        id: "tab:new",
        get label() { return t("cmd.tab.new"); },
        category: "Tab",
        icon: "plus",
        execute: () => createTab(),
    });
    commandRegistry.register({
        id: "tab:close",
        get label() { return t("tabItem.closeTip"); },
        category: "Tab",
        icon: "xmark",
        // What its key does: the close-confirmation (the setting, an agent at work) and the last-tab guard.
        execute: () => simpleCloseStaticTab(),
    });
    commandRegistry.register({
        id: "tab:next",
        get label() { return t("cmd.tab.next"); },
        category: "Tab",
        execute: () => switchTab(1),
    });
    commandRegistry.register({
        id: "tab:prev",
        get label() { return t("cmd.tab.prev"); },
        category: "Tab",
        execute: () => switchTab(-1),
    });
}

/** The "Pane" commands. */
function registerPaneCommands(): void {
    commandRegistry.register({
        id: "pane:close",
        get label() { return t("cmd.pane.close"); },
        category: "Pane",
        icon: "xmark",
        // What its key does: closes the focused pane, or the tab when it has none left.
        execute: () => genericClose(),
    });
    commandRegistry.register({
        id: "pane:magnify",
        get label() { return t("cmd.pane.toggleMagnify"); },
        category: "Pane",
        icon: "up-right-and-down-left-from-center",
        execute: () => {
            const layoutModel = focusedLayoutModel();
            const focusedNode = layoutModel.focusedNode?.();
            // A pinned pane is drawn at its own place in every tab: it is not maximized.
            if (focusedNode != null && !paneIsPinned(focusedNode.data?.blockId ?? "")) {
                toggleMaximize(layoutModel, focusedNode.id);
            }
        },
    });
    commandRegistry.register({
        id: "pane:togglePin",
        get label() { return t("cmd.pane.togglePin"); },
        category: "Pane",
        icon: "thumbtack",
        // Keeps the focused pane on screen, where it is, in every tab of the window; or drops the pin and leaves the pane
        // in the tab it belongs to.
        execute: () => {
            const blockId = focusedPaneBlockId();
            if (blockId) void togglePin(blockId);
        },
    });
    commandRegistry.register({
        id: "pane:history:back",
        get label() { return t("keys.pane.historyBack"); },
        category: "Pane",
        icon: "arrow-left",
        execute: () => paneHistoryBack(),
    });
    commandRegistry.register({
        id: "pane:history:forward",
        get label() { return t("keys.pane.historyForward"); },
        category: "Pane",
        icon: "arrow-right",
        execute: () => paneHistoryForward(),
    });
    commandRegistry.register({
        id: "pane:focus:right",
        get label() { return t("cmd.pane.focusRight"); },
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Right);
        },
    });
    commandRegistry.register({
        id: "pane:focus:left",
        get label() { return t("cmd.pane.focusLeft"); },
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Left);
        },
    });
    commandRegistry.register({
        id: "pane:focus:up",
        get label() { return t("cmd.pane.focusUp"); },
        category: "Pane",
        execute: () => {
            const layoutModel = getLayoutModelForStaticTab();
            layoutModel.switchNodeFocusInDirection(NavigateDirection.Up);
        },
    });
    commandRegistry.register({
        id: "pane:focus:down",
        get label() { return t("cmd.pane.focusDown"); },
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
        get label() { return t("cmd.dev.devtools"); },
        category: "Dev",
        icon: "code",
        when: devModeOn,
        execute: () => getApi().toggleDevtools(),
    });
    commandRegistry.register({
        id: "dev:restart_backend",
        get label() { return t("backendStatus.restart"); },
        category: "Window",
        icon: "rotate",
        execute: () => getApi().restartBackend().catch(console.error),
    });
    commandRegistry.register({
        id: "dev:open_settings",
        get label() { return t("cmd.dev.openSettingsFile"); },
        category: "Window",
        icon: "cog",
        execute: async () => {
            await openConfigFileOrTell("settings.json");
        },
    });
    commandRegistry.register({
        id: "dev:open_widgets_file",
        get label() { return t("cmd.dev.openWidgetsFile"); },
        category: "Window",
        icon: "puzzle-piece",
        keywords: "widgets.json edit custom widgets config",
        execute: async () => {
            await openConfigFileOrTell("widgets.json");
        },
    });
    commandRegistry.register({
        id: "dev:open_settings_system",
        get label() { return t("cmd.dev.openSettingsSystem"); },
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

/** The animation presets the palette sets, each with the key of its name (as Settings shows it). */
const ANIMATION_PRESETS = [
    ["off", "settings.animations.preset.off"],
    ["quick", "settings.animations.preset.quick"],
    ["smooth", "settings.animations.preset.smooth"],
    ["slow", "settings.animations.preset.slow"],
] as const;

/** The "View" commands, added for the native macOS menu bar (Phase 1). */
function registerViewCommands(): void {
    commandRegistry.register({
        id: "view:command-palette",
        get label() { return t("cmd.view.commandPalette"); },
        category: "View",
        icon: "magnifying-glass",
        execute: () => {
            void openCommandPalette();
        },
    });
    for (const [preset, nameKey] of ANIMATION_PRESETS) {
        commandRegistry.register({
            id: `view:animations:${preset}`,
            get label() { return t("cmd.view.animations", { name: t(nameKey) }); },
            category: "View",
            icon: "wand-magic-sparkles",
            keywords: "animation motion speed reduce disable transitions animation:preset",
            execute: () => void setAnimationPreset(preset),
        });
    }
    commandRegistry.register({
        id: "view:statusbar:toggle",
        get label() { return t("cmd.view.toggleStatusBar"); },
        category: "View",
        icon: "window-minimize",
        keywords: "hide show status bar footer window:showstatusbar",
        execute: () => toggleStatusBar(),
    });
    commandRegistry.register({
        id: "view:devmode:toggle",
        get label() { return t("cmd.view.toggleDevMode"); },
        category: "View",
        icon: "code",
        keywords: "developer devtools inspect element app:devmode task dev debug build",
        execute: () => toggleDevMode(),
    });
    commandRegistry.register({
        id: "view:zoom:in",
        get label() { return t("cmd.view.zoomIn"); },
        category: "View",
        icon: "magnifying-glass-plus",
        execute: () => zoomIn(),
    });
    commandRegistry.register({
        id: "view:zoom:out",
        get label() { return t("cmd.view.zoomOut"); },
        category: "View",
        icon: "magnifying-glass-minus",
        execute: () => zoomOut(),
    });
    commandRegistry.register({
        id: "view:zoom:reset",
        get label() { return t("cmd.view.actualSize"); },
        category: "View",
        icon: "magnifying-glass",
        execute: () => zoomReset(),
    });
    // The same by part, for a pane whose parts zoom apart (the Editor's file tree and its document).
    for (const entry of zoomPartCommands()) commandRegistry.register(entry);
}

/** The app-level commands the native macOS menu bar also runs (Phase 1). */
function registerAppCommands(): void {
    // The person's emergency stop on every pane an agent drives. srv refuses both ids to an agent
    // (`UI run_command`, ui_shortcuts.rs), so only this window's own user runs them.
    // The status bar item reads the switch from srv and keeps `browserPauseAll` current.
    commandRegistry.register({
        id: "browser:pauseAll",
        get label() { return t("cmd.browser.pauseAll"); },
        category: "App",
        icon: "pause",
        keywords: "stop agents browser emergency freeze auto-approve",
        when: () => !browserPauseAll().paused,
        execute: () => setAgentBrowsingPaused(true),
    });
    commandRegistry.register({
        id: "browser:resumeAll",
        get label() { return t("cmd.browser.resumeAll"); },
        category: "App",
        icon: "play",
        keywords: "pause agents browser emergency unfreeze auto-approve",
        when: () => browserPauseAll().paused,
        execute: () => setAgentBrowsingPaused(false),
    });
    // Toolchain left the ☰ menu (SPEC_WORKSPACES_2026_10_23.md §3); the palette is one of its ways in.
    commandRegistry.register({
        id: "settings:keyboard",
        get label() { return t("cmd.app.customizeKeys"); },
        category: "App",
        icon: "keyboard",
        keywords: "keybindings hotkeys rebind shortcuts keys settings",
        execute: () => fireAndForget(() => openKeyboardSettings()),
    });
    commandRegistry.register({
        id: "open:toolchain",
        get label() { return t("cmd.open.toolchain"); },
        category: "Open",
        icon: "wrench",
        keywords: "cli install node npm git docker providers",
        execute: () => fireAndForget(() => openViewForPerson("toolchain", "palette")),
    });
    commandRegistry.register({
        id: "help:first-start",
        get label() { return t("firstStart.command"); },
        category: "Help",
        icon: "wand-magic-sparkles",
        keywords: "setup foreman choose ai sign in",
        when: () => firstStartOffered() && !foremanKnown(),
        execute: async () => askForFirstStart(await createNewPaneBlock({ meta: { view: "agent" } })),
    });
    commandRegistry.register({
        id: "help:docs",
        get label() { return t("cmd.help.docs"); },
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
    commandRegistry.addProvider(tmuxSessionEntries);
}

/** The Tower commands name the process viewer of the system whose processes it lists: the server's. */
function towerLabelKey(base: string): string {
    return keyForSystem(knownSrvPlatform(), base, { win32: `${base}.win32`, darwin: `${base}.darwin` });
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
        const { createNewPaneBlock } = await import("@/app/store/block-layout-actions");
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
        const blockId = await createNewPaneBlock({ meta });
        console.log(`[open-agent] created agent pane ${blockId} for agent ${agentId}`);
    } catch (err) {
        console.error("[open-agent] failed:", err);
    }
}) as EventListener);
