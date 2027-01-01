// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The default shortcut table: the one place a global shortcut is defined. The
// dispatcher, the terminal, the help pane, the menus and the docs all read it
// (docs/reports/REPORT_KEYBINDINGS_AUDIT_AND_CONSOLIDATION_2026_10_04.md §6, §12).

import type { KeyPlatform } from "./keys";

export type KeyCategory = "Tabs & windows" | "Panes" | "Find & zoom" | "Terminal" | "Documents" | "Editor" | "Files" | "General";

/** A pane that matches its own rows (registry.ts `matchPaneKey`). */
export type KeyPane = "browser" | "doctabs" | "editor" | "files";

export interface KeyBindingRow {
    command: string;
    /** The command's name, as a dictionary key: read it with `rowLabel` (labels.ts). Absent for a command the table
     *  doesn't have (one the person bound), which is shown by its id. */
    labelKey?: string;
    /** What fills the name's `{{…}}` (the tab or pane number). */
    labelArgs?: Record<string, string>;
    category: KeyCategory;
    /** Keys on macOS (keys.ts syntax). A chord is two keys separated by a space. */
    mac?: string[];
    /** Keys on Windows/Linux. Window, tab and pane actions use Ctrl+Shift so
     *  Alt+letter stays free for the shell (report §11.2). */
    other?: string[];
    /** Keys on Linux, in place of `other`, where a Linux desktop takes those
     *  (docs/specs/PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md §8.3). */
    linux?: string[];
    /** `KeyContext` flags (registry.ts) joined with `&&`, each optionally `!`. */
    when?: string;
    /** Also fires while a terminal has focus; every other binding leaves the
     *  key to the shell there (report §11.3). */
    skipShell?: boolean;
    /** Rows sharing a group show as one help line ("Go to tab 1–8"). */
    helpGroup?: string;
    /** Handled by this pane's own key handler, never by the global
     *  dispatcher. While the pane handles the key it takes precedence over a
     *  global row with the same key (it marks the key handled first, phase 0);
     *  anywhere else, including the pane's text fields, the global row applies. */
    pane?: KeyPane;
    /** Dev builds only: left out of the help pane. Its handler is registered
     *  by the dev panel itself, so in a release build the key does nothing. */
    devOnly?: boolean;
}

export const DEFAULT_KEYBINDINGS: KeyBindingRow[] = [
    // ── General ──
    { command: "view:command-palette", labelKey: "commandPalette.aria", category: "General", mac: ["meta+shift+p", "meta+p"], other: ["ctrl+shift+p"], skipShell: true },
    // Ctrl+P is the shell's previous-history key, so not in a terminal.
    { command: "view:command-palette", labelKey: "commandPalette.aria", category: "General", other: ["ctrl+p"] },
    { command: "app:settings", labelKey: "deeplinks.views.settings", category: "General", mac: ["meta+,"], other: ["ctrl+,"], skipShell: true },
    { command: "help:shortcuts", labelKey: "settings.sections.keyboard", category: "General", mac: ["meta+/", "F1"], other: ["ctrl+/", "F1"], skipShell: true },

    // ── Tabs & windows ──
    { command: "window:new", labelKey: "keys.window.new", category: "Tabs & windows", mac: ["meta+shift+n"], other: ["ctrl+shift+n"], skipShell: true },
    { command: "tab:new", labelKey: "paneTabStrip.newTab", category: "Tabs & windows", mac: ["meta+t"], other: ["ctrl+shift+t"], skipShell: true },
    { command: "tab:close", labelKey: "paneTabStrip.closeTab", category: "Tabs & windows", mac: ["meta+shift+w"], other: ["ctrl+shift+alt+w", "ctrl+F4"], skipShell: true },
    { command: "tab:next", labelKey: "keys.tab.next", category: "Tabs & windows", mac: ["meta+]", "meta+shift+]"], other: ["ctrl+shift+]"], skipShell: true },
    { command: "tab:prev", labelKey: "keys.tab.prev", category: "Tabs & windows", mac: ["meta+[", "meta+shift+["], other: ["ctrl+shift+["], skipShell: true },
    { command: "tab:next", labelKey: "keys.tab.next", category: "Tabs & windows", mac: ["ctrl+Tab"], other: ["ctrl+Tab"], skipShell: true },
    { command: "tab:prev", labelKey: "keys.tab.prev", category: "Tabs & windows", mac: ["ctrl+shift+Tab"], other: ["ctrl+shift+Tab"], skipShell: true },
    ...[1, 2, 3, 4, 5, 6, 7, 8].map(
        (n): KeyBindingRow => ({ command: `tab:goto:${n}`, labelKey: "keys.tab.goto", labelArgs: { n: String(n) }, helpGroup: "Go to tab 1–8", category: "Tabs & windows", mac: [`meta+${n}`], other: [`ctrl+${n}`], skipShell: true })
    ),
    { command: "tab:goto:last", labelKey: "keys.tab.gotoLast", category: "Tabs & windows", mac: ["meta+9"], other: ["ctrl+9"], skipShell: true },
    { command: "tab:moveLeft", labelKey: "keys.tab.moveLeft", category: "Tabs & windows", mac: ["meta+shift+PageUp"], other: ["ctrl+alt+shift+PageUp"], skipShell: true },
    { command: "tab:moveRight", labelKey: "keys.tab.moveRight", category: "Tabs & windows", mac: ["meta+shift+PageDown"], other: ["ctrl+alt+shift+PageDown"], skipShell: true },
    // F2 renames whatever has focus (a file in the Files pane or editor tree
    // handles it first), so the tab only takes it when nothing else does.
    { command: "tab:rename", labelKey: "keys.tab.rename", category: "Tabs & windows", mac: ["F2"], other: ["F2"], when: "!textInputFocus" },

    // ── Panes ──
    { command: "pane:new", labelKey: "keys.pane.new", category: "Panes", mac: ["meta+n"], other: ["ctrl+shift+code:Backquote"], skipShell: true },
    { command: "open:agent", labelKey: "keys.pane.newAgent", category: "Panes", mac: ["meta+shift+a"], other: ["ctrl+shift+a"], skipShell: true },
    { command: "split:right", labelKey: "keys.pane.splitRight", category: "Panes", mac: ["meta+d"], other: ["ctrl+shift+d"], skipShell: true },
    { command: "split:down", labelKey: "keys.pane.splitBelow", category: "Panes", mac: ["meta+shift+d"], other: ["ctrl+shift+alt+d"], skipShell: true },
    { command: "split:left", labelKey: "keys.pane.splitLeft", helpGroup: "Split in a direction", category: "Panes", mac: ["ctrl+shift+s ArrowLeft"], other: ["ctrl+shift+s ArrowLeft"], skipShell: true },
    { command: "split:up", labelKey: "keys.pane.splitAbove", helpGroup: "Split in a direction", category: "Panes", mac: ["ctrl+shift+s ArrowUp"], other: ["ctrl+shift+s ArrowUp"], skipShell: true },
    { command: "split:down", labelKey: "keys.pane.splitBelow", helpGroup: "Split in a direction", category: "Panes", mac: ["ctrl+shift+s ArrowDown"], other: ["ctrl+shift+s ArrowDown"], skipShell: true },
    { command: "split:right", labelKey: "keys.pane.splitRight", helpGroup: "Split in a direction", category: "Panes", mac: ["ctrl+shift+s ArrowRight"], other: ["ctrl+shift+s ArrowRight"], skipShell: true },
    { command: "pane:close", labelKey: "blockCrash.close", category: "Panes", mac: ["meta+w"], other: ["ctrl+shift+w"], skipShell: true },
    { command: "pane:togglePin", labelKey: "keys.pane.pin", category: "Panes", mac: ["meta+shift+j"], other: ["ctrl+shift+j"], skipShell: true },
    { command: "pane:magnify", labelKey: "keys.pane.maximize", category: "Panes", mac: ["meta+m"], other: ["ctrl+shift+m"], skipShell: true },
    { command: "pane:focus:up", labelKey: "keys.pane.focusAbove", helpGroup: "Focus pane by direction", category: "Panes", mac: ["ctrl+shift+ArrowUp"], other: ["ctrl+shift+ArrowUp"], when: "!textInputFilled", skipShell: true },
    { command: "pane:focus:down", labelKey: "keys.pane.focusBelow", helpGroup: "Focus pane by direction", category: "Panes", mac: ["ctrl+shift+ArrowDown"], other: ["ctrl+shift+ArrowDown"], when: "!textInputFilled", skipShell: true },
    { command: "pane:focus:left", labelKey: "keys.pane.focusLeft", helpGroup: "Focus pane by direction", category: "Panes", mac: ["ctrl+shift+ArrowLeft"], other: ["ctrl+shift+ArrowLeft"], when: "!textInputFilled", skipShell: true },
    { command: "pane:focus:right", labelKey: "keys.pane.focusRight", helpGroup: "Focus pane by direction", category: "Panes", mac: ["ctrl+shift+ArrowRight"], other: ["ctrl+shift+ArrowRight"], when: "!textInputFilled", skipShell: true },
    { command: "pane:focus:next", labelKey: "keys.pane.next", category: "Panes", mac: ["F6"], other: ["F6"], skipShell: true },
    { command: "pane:focus:prev", labelKey: "keys.pane.prev", category: "Panes", mac: ["shift+F6"], other: ["shift+F6"], skipShell: true },
    ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map(
        (n): KeyBindingRow => ({
            command: `pane:focus:${n}`,
            labelKey: "keys.pane.focusNumber",
            labelArgs: { n: String(n) },
            helpGroup: "Focus pane 1–9",
            category: "Panes",
            mac: [`ctrl+shift+code:Digit${n}`, `ctrl+shift+code:Numpad${n}`],
            other: [`ctrl+shift+code:Digit${n}`, `ctrl+shift+code:Numpad${n}`],
            skipShell: true,
        })
    ),
    { command: "pane:swap:up", labelKey: "keys.pane.swapUp", helpGroup: "Swap pane with neighbour", category: "Panes", mac: ["ctrl+alt+shift+ArrowUp"], other: ["ctrl+alt+shift+ArrowUp"], linux: ["ctrl+shift+s shift+ArrowUp"], when: "!textInputFilled", skipShell: true },
    { command: "pane:swap:down", labelKey: "keys.pane.swapDown", helpGroup: "Swap pane with neighbour", category: "Panes", mac: ["ctrl+alt+shift+ArrowDown"], other: ["ctrl+alt+shift+ArrowDown"], linux: ["ctrl+shift+s shift+ArrowDown"], when: "!textInputFilled", skipShell: true },
    { command: "pane:swap:left", labelKey: "keys.pane.swapLeft", helpGroup: "Swap pane with neighbour", category: "Panes", mac: ["ctrl+alt+shift+ArrowLeft"], other: ["ctrl+alt+shift+ArrowLeft"], linux: ["ctrl+shift+s shift+ArrowLeft"], when: "!textInputFilled", skipShell: true },
    { command: "pane:swap:right", labelKey: "keys.pane.swapRight", helpGroup: "Swap pane with neighbour", category: "Panes", mac: ["ctrl+alt+shift+ArrowRight"], other: ["ctrl+alt+shift+ArrowRight"], linux: ["ctrl+shift+s shift+ArrowRight"], when: "!textInputFilled", skipShell: true },
    { command: "pane:dock:left", labelKey: "keys.pane.dockLeft", helpGroup: "Dock pane to a side", category: "Panes", mac: ["ctrl+shift+s alt+ArrowLeft"], other: ["ctrl+shift+s alt+ArrowLeft"], skipShell: true },
    { command: "pane:dock:right", labelKey: "keys.pane.dockRight", helpGroup: "Dock pane to a side", category: "Panes", mac: ["ctrl+shift+s alt+ArrowRight"], other: ["ctrl+shift+s alt+ArrowRight"], skipShell: true },
    { command: "pane:resize:up", labelKey: "keys.pane.borderUp", helpGroup: "Resize pane", category: "Panes", mac: ["ctrl+alt+meta+ArrowUp"], other: ["alt+shift+ArrowUp"], when: "!textInputFilled", skipShell: true },
    { command: "pane:resize:down", labelKey: "keys.pane.borderDown", helpGroup: "Resize pane", category: "Panes", mac: ["ctrl+alt+meta+ArrowDown"], other: ["alt+shift+ArrowDown"], when: "!textInputFilled", skipShell: true },
    { command: "pane:resize:left", labelKey: "keys.pane.borderLeft", helpGroup: "Resize pane", category: "Panes", mac: ["ctrl+alt+meta+ArrowLeft"], other: ["alt+shift+ArrowLeft"], when: "!textInputFilled", skipShell: true },
    { command: "pane:resize:right", labelKey: "keys.pane.borderRight", helpGroup: "Resize pane", category: "Panes", mac: ["ctrl+alt+meta+ArrowRight"], other: ["alt+shift+ArrowRight"], when: "!textInputFilled", skipShell: true },
    { command: "pane:refocus", labelKey: "keys.pane.refocus", category: "Panes", mac: ["meta+i"], skipShell: true },
    { command: "agent:focusComposer", labelKey: "keys.agent.focusComposer", category: "Panes", mac: ["meta+l"], other: ["ctrl+l"], when: "viewType == agent" },
    { command: "agent:message:previous", labelKey: "keys.agent.messagePrevious", category: "Panes", mac: ["alt+ArrowUp"], other: ["alt+ArrowUp"], when: "viewType == agent && agentMessageUp" },
    { command: "agent:message:next", labelKey: "keys.agent.messageNext", category: "Panes", mac: ["alt+ArrowDown"], other: ["alt+ArrowDown"], when: "viewType == agent && agentMessageDown" },
    { command: "pane:replaceWithLauncher", labelKey: "keys.pane.replaceWithShortcuts", category: "Panes", mac: ["ctrl+shift+k"], other: ["ctrl+shift+k"], when: "!textInputFocus", skipShell: true },
    { command: "pane:changeConnection", labelKey: "keys.pane.changeConnection", category: "Panes", mac: ["meta+shift+g"], other: ["ctrl+shift+g"], skipShell: true },
    { command: "term:multiInput", labelKey: "keys.term.multiInput", category: "Terminal", mac: ["meta+shift+m"], other: ["ctrl+shift+alt+m"], skipShell: true },
    { command: "pane:voice", labelKey: "keys.pane.voice", category: "General", mac: ["ctrl+shift+v"], other: ["ctrl+shift+v"], when: "!terminalFocus" },
    // "Open" chords: Ctrl+Shift+O (⌘⇧O), then a letter. Nothing else uses Ctrl+Shift+O as a first step.
    ...[
        { command: "open:terminal", labelKey: "keys.open.terminal", letter: "t" },
        { command: "open:files", labelKey: "keys.open.files", letter: "f" },
        { command: "open:swarm", labelKey: "keys.open.swarm", letter: "s" },
        { command: "open:kanban", labelKey: "keys.open.kanban", letter: "k" },
        { command: "open:factory", labelKey: "keys.open.factory", letter: "o" },
        { command: "open:vault", labelKey: "keys.open.vault", letter: "v" },
        { command: "open:history", labelKey: "keys.open.auditConversations", letter: "h" },
        { command: "open:sysinfo", labelKey: "keys.open.sysinfo", letter: "i" },
        { command: "app:connectors", labelKey: "deeplinks.views.connectors", letter: "c" },
        { command: "app:memory", labelKey: "deeplinks.views.memory", letter: "m" },
    ].map(
        ({ letter, ...named }): KeyBindingRow => ({ ...named, category: "General", mac: [`meta+shift+o ${letter}`], other: [`ctrl+shift+o ${letter}`], skipShell: true })
    ),
    // Back and forward through the panes you focused. In a terminal ⌃- and ⌃⇧- are the shell's undo, so on macOS they are left to it.
    { command: "pane:history:back", labelKey: "keys.pane.historyBack", category: "Panes", other: ["ctrl+alt+-"], skipShell: true },
    { command: "pane:history:back", labelKey: "keys.pane.historyBack", category: "Panes", mac: ["ctrl+-"] },
    { command: "pane:history:forward", labelKey: "keys.pane.historyForward", category: "Panes", other: ["ctrl+shift+-"], skipShell: true },
    { command: "pane:history:forward", labelKey: "keys.pane.historyForward", category: "Panes", mac: ["ctrl+shift+-"] },

    // ── Find & zoom ──
    { command: "pane:find", labelKey: "keys.pane.find", category: "Find & zoom", mac: ["meta+f"], skipShell: true },
    // Ctrl+F is the shell's forward-char key: in a terminal, find is Ctrl+Shift+F.
    { command: "pane:find", labelKey: "keys.pane.find", category: "Find & zoom", other: ["ctrl+f"] },
    { command: "pane:find", labelKey: "keys.pane.find", category: "Find & zoom", other: ["ctrl+shift+f"], when: "terminalFocus", skipShell: true },
    { command: "app:escape", labelKey: "keys.app.escape", category: "General", mac: ["Escape"], other: ["Escape"] },
    { command: "view:zoom:in", labelKey: "keys.zoom.in", category: "Find & zoom", mac: ["meta+=", "meta+shift+=", "meta+code:NumpadAdd"], other: ["ctrl+=", "ctrl+shift+=", "ctrl+code:NumpadAdd"], skipShell: true },
    { command: "view:zoom:out", labelKey: "keys.zoom.out", category: "Find & zoom", mac: ["meta+-", "meta+code:NumpadSubtract"], other: ["ctrl+-", "ctrl+code:NumpadSubtract"], skipShell: true },
    { command: "view:zoom:reset", labelKey: "keys.zoom.reset", category: "Find & zoom", mac: ["meta+0", "meta+code:Numpad0"], other: ["ctrl+0", "ctrl+code:Numpad0"], skipShell: true },
    { command: "view:zoom:resetAll", labelKey: "keys.zoom.resetAll", category: "Find & zoom", mac: ["meta+shift+0"], other: ["ctrl+shift+0"], skipShell: true },

    // ── Document tabs (editor and media panes; SPEC_DOCUMENT_TABS_2026_10_02.md §4.3) ──
    // Literal Ctrl on every platform: ⌘ belongs to window tabs.
    { command: "doctab:new", labelKey: "keys.doc.new", category: "Documents", pane: "doctabs", mac: ["ctrl+t"], other: ["ctrl+t"] },
    { command: "doctab:close", labelKey: "keys.doc.close", category: "Documents", pane: "doctabs", mac: ["ctrl+w"], other: ["ctrl+w"] },
    { command: "doctab:reopen", labelKey: "keys.doc.reopen", category: "Documents", pane: "doctabs", mac: ["ctrl+shift+t"], other: ["ctrl+shift+t"] },
    { command: "doctab:next", labelKey: "keys.doc.next", category: "Documents", pane: "doctabs", mac: ["ctrl+Tab", "ctrl+PageDown"], other: ["ctrl+Tab", "ctrl+PageDown"] },
    { command: "doctab:prev", labelKey: "keys.doc.prev", category: "Documents", pane: "doctabs", mac: ["ctrl+shift+Tab", "ctrl+PageUp"], other: ["ctrl+shift+Tab", "ctrl+PageUp"] },
    { command: "doctab:moveRight", labelKey: "keys.doc.moveRight", category: "Documents", pane: "doctabs", mac: ["ctrl+shift+PageDown"], other: ["ctrl+shift+PageDown"] },
    { command: "doctab:moveLeft", labelKey: "keys.doc.moveLeft", category: "Documents", pane: "doctabs", mac: ["ctrl+shift+PageUp"], other: ["ctrl+shift+PageUp"] },

    // ── Editor ──
    { command: "editor:save", labelKey: "keys.editor.save", category: "Editor", pane: "editor", mac: ["meta+s"], other: ["ctrl+s"] },
    { command: "editor:saveAs", labelKey: "keys.editor.saveAs", category: "Editor", pane: "editor", mac: ["meta+shift+s"], other: ["ctrl+shift+s"] },
    { command: "editor:renameFile", labelKey: "keys.editor.renameFile", category: "Editor", pane: "editor", mac: ["F2"], other: ["F2"] },
    { command: "editor:find", labelKey: "keys.editor.find", category: "Editor", pane: "editor", mac: ["meta+f"], other: ["ctrl+f"] },
    { command: "editor:togglePreview", labelKey: "keys.editor.togglePreview", category: "Editor", pane: "editor", mac: ["meta+shift+v"], other: ["ctrl+shift+v"] },
    // VS Code's "focus the Explorer" key (SPEC_EDITOR_TREE_KEYBOARD_ICONS_AND_CLICK_ZOOM_2026_10_16.md §5.4).
    { command: "editor:focusTree", labelKey: "keys.editor.focusTree", category: "Editor", pane: "editor", mac: ["meta+shift+e"], other: ["ctrl+shift+e"] },

    // ── Browser pane ──
    // In the page itself the host catches these keys (crates/cef handlers.rs
    // `pane_shortcut_before_app_keys`); this row covers the pane's own bar
    // (address bar, buttons), where focus is in the app, as in Chrome.
    { command: "browser:newTab", labelKey: "keys.browser.newTab", category: "Tabs & windows", pane: "browser", mac: ["meta+t"], other: ["ctrl+t"] },
    { command: "browser:closeTab", labelKey: "keys.browser.closeTab", category: "Tabs & windows", pane: "browser", mac: ["meta+w"], other: ["ctrl+w"] },
    { command: "browser:newIncognito", labelKey: "keys.browser.newIncognito", category: "Tabs & windows", pane: "browser", mac: ["meta+shift+n"], other: ["ctrl+shift+n"] },

    // ── Files pane ──
    { command: "files:back", labelKey: "browserNav.back", category: "Files", pane: "files", mac: ["alt+ArrowLeft"], other: ["alt+ArrowLeft"] },
    { command: "files:forward", labelKey: "browserNav.forward", category: "Files", pane: "files", mac: ["alt+ArrowRight"], other: ["alt+ArrowRight"] },
    { command: "files:up", labelKey: "keys.files.up", category: "Files", pane: "files", mac: ["alt+ArrowUp"], other: ["alt+ArrowUp"] },
    { command: "files:openInNewTab", labelKey: "keys.files.openInNewTab", category: "Files", pane: "files", mac: ["meta+Enter"], other: ["ctrl+Enter"] },
    { command: "files:newTabHere", labelKey: "keys.files.newTabHere", category: "Files", pane: "files", mac: ["meta+t"], other: ["ctrl+t"] },
    { command: "files:closeTab", labelKey: "keys.files.closeTab", category: "Files", pane: "files", mac: ["meta+w"], other: ["ctrl+w"] },
    { command: "files:editPath", labelKey: "keys.files.editPath", category: "Files", pane: "files", mac: ["meta+l"], other: ["ctrl+l"] },
    { command: "files:filter", labelKey: "filesToolbar.filter", category: "Files", pane: "files", mac: ["meta+f"], other: ["ctrl+f"] },
    { command: "files:newFolder", labelKey: "filesToolbar.newFolder", category: "Files", pane: "files", mac: ["meta+shift+n"], other: ["ctrl+shift+n"] },
    { command: "files:rename", labelKey: "tabMenu.rename", category: "Files", pane: "files", mac: ["F2"], other: ["F2"] },
    { command: "files:refresh", labelKey: "toolchain.refresh", category: "Files", pane: "files", mac: ["F5"], other: ["F5"] },
    { command: "files:trash", labelKey: "keys.files.trash", category: "Files", pane: "files", mac: ["Delete"], other: ["Delete"] },
    { command: "files:deletePermanently", labelKey: "keys.files.deletePermanently", category: "Files", pane: "files", mac: ["shift+Delete"], other: ["shift+Delete"] },
    { command: "files:selectAll", labelKey: "swarm.select.all", category: "Files", pane: "files", mac: ["meta+a"], other: ["ctrl+a"] },
    { command: "files:copy", labelKey: "blockFrame.copy", category: "Files", pane: "files", mac: ["meta+c"], other: ["ctrl+c"] },
    { command: "files:cut", labelKey: "keys.edit.cut", category: "Files", pane: "files", mac: ["meta+x"], other: ["ctrl+x"] },
    { command: "files:paste", labelKey: "keys.edit.paste", category: "Files", pane: "files", mac: ["meta+v"], other: ["ctrl+v"] },
    { command: "files:undo", labelKey: "filesFooter.undo", category: "Files", pane: "files", mac: ["meta+z"], other: ["ctrl+z"] },

    // ── Dev builds ──
    { command: "dev:perfHud", labelKey: "keys.dev.perfHud", category: "General", mac: ["meta+alt+shift+p"], other: ["ctrl+alt+shift+p"], skipShell: true, devOnly: true },
    { command: "dev:diagnostics", labelKey: "keys.dev.diagnostics", category: "General", mac: ["meta+alt+shift+F12"], other: ["ctrl+alt+shift+F12"], skipShell: true, devOnly: true },

    // ── Terminal (run by the terminal itself) ──
    // macOS: ⌘C / ⌘V already copy and paste natively in the terminal.
    { command: "term:copy", labelKey: "blockFrame.copy", category: "Terminal", other: ["ctrl+shift+c"], when: "terminalFocus && viewType == term", skipShell: true },
    { command: "term:paste", labelKey: "keys.edit.paste", category: "Terminal", other: ["ctrl+v", "ctrl+shift+v"], when: "terminalFocus && viewType == term", skipShell: true },
    { command: "term:clear", labelKey: "keys.term.clear", category: "Terminal", mac: ["meta+k"], other: ["ctrl+shift+l"], when: "terminalFocus && viewType == term", skipShell: true },
];

/** A row's keys on `platform`: Linux's own where it has them, else Windows/Linux's. */
export function rowKeys(row: KeyBindingRow, platform: KeyPlatform): string[] {
    if (platform === "mac") return row.mac ?? [];
    return (platform === "linux" ? row.linux : undefined) ?? row.other ?? [];
}
