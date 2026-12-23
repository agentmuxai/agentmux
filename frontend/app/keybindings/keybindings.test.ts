// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { DEFAULT_KEYBINDINGS } from "./defaults";
import { formatKey, matchKey, parseKey, type KeyEventLike } from "./keys";
import { helpSections } from "./help";
import { _rowsForTests, chordLeaderOf, commandForKey, entryIssue, findConflicts, formatCommand, keybindingsVersion, matchPaneKey, resolveKey, setUserKeybindings, validEntries, whenDisjoint, type KeyContext } from "./registry";

function ev(key: string, code: string, mods: Partial<KeyEventLike> = {}): KeyEventLike {
    return { key, code, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...mods };
}

const NONE: KeyContext = { textInputFocus: false, textInputFilled: false, terminalFocus: false, viewType: "term", docTabsHost: false, agentMessageUp: false, agentMessageDown: false };
const TERM: KeyContext = { textInputFocus: false, textInputFilled: false, terminalFocus: true, viewType: "term", docTabsHost: false, agentMessageUp: false, agentMessageDown: false };
const TYPING: KeyContext = { textInputFocus: true, textInputFilled: true, terminalFocus: false, viewType: "agent", docTabsHost: false, agentMessageUp: false, agentMessageDown: false };

describe("key syntax", () => {
    it("formats per platform", () => {
        expect(formatKey("ctrl+shift+t", "other")).toBe("Ctrl+Shift+T");
        expect(formatKey("meta+shift+w", "mac")).toBe("⇧⌘W");
        expect(formatKey("mod+f", "mac")).toBe("⌘F");
        expect(formatKey("mod+f", "other")).toBe("Ctrl+F");
        expect(formatKey("meta+shift+t", "linux")).toBe("Shift+Super+T");
        expect(formatKey("meta+shift+t", "other")).toBe("Shift+Win+T");
        expect(formatKey("ctrl+shift+code:Backquote", "other")).toBe("Ctrl+Shift+`");
        expect(formatKey("ctrl+shift+s ArrowUp", "other")).toBe("Ctrl+Shift+S then ↑");
        expect(formatKey("shift+F6", "mac")).toBe("⇧F6");
    });

    it("matches letters whatever the Shift state", () => {
        expect(matchKey(ev("T", "KeyT", { ctrlKey: true, shiftKey: true }), parseKey("ctrl+shift+t", "other"))).toBe(true);
    });

    it("matches digits by physical key (AZERTY types & on the 1 key)", () => {
        expect(matchKey(ev("&", "Digit1", { ctrlKey: true }), parseKey("ctrl+1", "other"))).toBe(true);
    });

    it("falls back to the physical key on a non-Latin layout", () => {
        expect(matchKey(ev("Е", "KeyT", { ctrlKey: true, shiftKey: true }), parseKey("ctrl+shift+t", "other"))).toBe(true);
    });

    it("doesn't take a character AltGr types", () => {
        const altGrAt = { ...ev("@", "KeyQ", { ctrlKey: true, altKey: true }), getModifierState: (k: string) => k === "AltGraph" };
        expect(matchKey(altGrAt, parseKey("ctrl+alt+q", "other"))).toBe(false);
    });

    it("requires the exact modifiers", () => {
        expect(matchKey(ev("t", "KeyT", { ctrlKey: true }), parseKey("ctrl+shift+t", "other"))).toBe(false);
    });
});

describe("agent person-message keys", () => {
    const AGENT: KeyContext = { ...NONE, viewType: "agent", agentMessageUp: true, agentMessageDown: true };
    const AGENT_UP: KeyContext = { ...AGENT, textInputFocus: true, textInputFilled: true, agentMessageUp: true, agentMessageDown: false };
    const AGENT_DOWN: KeyContext = { ...AGENT, textInputFocus: true, textInputFilled: true, agentMessageUp: false, agentMessageDown: true };
    const AGENT_BOTH: KeyContext = { ...AGENT_UP, agentMessageDown: true };

    it("binds Alt+Up and Alt+Down once on both platforms, with no skipShell", () => {
        for (const platform of ["mac", "other"] as const) {
            const rows = _rowsForTests(platform).filter((c) => c.row.command.startsWith("agent:message:"));
            expect(rows).toHaveLength(2);
            expect(rows.every((c) => !c.row.skipShell)).toBe(true);
            expect(rows.find((c) => c.row.command === "agent:message:previous")!.steps[0]).toMatchObject({ alt: true, named: "ArrowUp" });
            expect(rows.find((c) => c.row.command === "agent:message:next")!.steps[0]).toMatchObject({ alt: true, named: "ArrowDown" });
        }
    });

    it("runs in the transcript and only where the composer flag allows", () => {
        for (const platform of ["mac", "other"] as const) {
            expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true }), AGENT, platform)?.row.command).toBe("agent:message:previous");
            expect(resolveKey(ev("ArrowDown", "ArrowDown", { altKey: true }), AGENT, platform)?.row.command).toBe("agent:message:next");
            expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true }), AGENT_UP, platform)?.row.command).toBe("agent:message:previous");
            expect(resolveKey(ev("ArrowDown", "ArrowDown", { altKey: true }), AGENT_UP, platform)).toBeNull();
            expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true }), AGENT_DOWN, platform)).toBeNull();
            expect(resolveKey(ev("ArrowDown", "ArrowDown", { altKey: true }), AGENT_DOWN, platform)?.row.command).toBe("agent:message:next");
            expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true }), AGENT_BOTH, platform)?.row.command).toBe("agent:message:previous");
            expect(resolveKey(ev("ArrowDown", "ArrowDown", { altKey: true }), AGENT_BOTH, platform)?.row.command).toBe("agent:message:next");
            expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true }), TYPING, platform)).toBeNull();
            expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true }), TERM, platform)).toBeNull();
        }
    });
});

describe("default table", () => {
    it.each(["mac", "other"] as const)("has no conflicting bindings on %s", (platform) => {
        expect(findConflicts(platform)).toEqual([]);
    });

    it("never binds Alt+letter without Ctrl on Windows/Linux (the shell's Meta keys)", () => {
        // Pane rows are exempt: their keys only reach a non-terminal pane.
        const bad = _rowsForTests("other").filter((c) => {
            if (c.row.pane) return false;
            const k = c.steps[0];
            return k.alt && !k.ctrl && !k.meta && k.letter;
        });
        expect(bad.map((c) => c.source)).toEqual([]);
    });

    it("scopes every single-character binding (WCAG 2.1.4)", () => {
        for (const platform of ["mac", "other"] as const) {
            const bad = _rowsForTests(platform).filter((c) => {
                const k = c.steps[0];
                return !k.ctrl && !k.alt && !k.meta && (k.letter || k.code) && !c.row.when;
            });
            expect(bad.map((c) => c.source)).toEqual([]);
        }
    });

    it("every row has a key on at least one platform", () => {
        expect(DEFAULT_KEYBINDINGS.filter((r) => !(r.mac?.length || r.other?.length))).toEqual([]);
    });
});

describe("resolveKey", () => {
    it("gives the shell every key a binding doesn't explicitly take", () => {
        expect(resolveKey(ev("p", "KeyP", { ctrlKey: true }), TERM, "other")).toBeNull();
        expect(resolveKey(ev("w", "KeyW", { altKey: true }), TERM, "other")).toBeNull();
        expect(resolveKey(ev("f", "KeyF", { ctrlKey: true }), TERM, "other")).toBeNull();
        expect(resolveKey(ev("Escape", "Escape"), TERM, "other")).toBeNull();
    });

    it("runs the skip-list shortcuts in a terminal", () => {
        expect(resolveKey(ev("T", "KeyT", { ctrlKey: true, shiftKey: true }), TERM, "other")?.row.command).toBe("tab:new");
        expect(resolveKey(ev("F", "KeyF", { ctrlKey: true, shiftKey: true }), TERM, "other")?.row.command).toBe("pane:find");
        expect(resolveKey(ev("V", "KeyV", { ctrlKey: true, shiftKey: true }), TERM, "other")?.row.command).toBe("term:paste");
        // Plain Ctrl+V pastes in a terminal too (Windows/Linux): left unbound, xterm sends a literal ^V byte to the shell.
        expect(resolveKey(ev("v", "KeyV", { ctrlKey: true }), TERM, "other")?.row.command).toBe("term:paste");
        expect(resolveKey(ev("v", "KeyV", { ctrlKey: true }), TERM, "mac")).toBeNull();
    });

    it("matches a chord's first key by the keys pressed, not by how a binding wrote them", () => {
        // Settings writes ctrl, alt, shift, meta; the defaults write meta first.
        setUserKeybindings([{ key: "shift+meta+o n", command: "open:terminal" }]);
        try {
            const lead = ev("O", "KeyO", { metaKey: true, shiftKey: true });
            const leader = chordLeaderOf(lead, "mac")!;
            expect(resolveKey(ev("f", "KeyF"), NONE, "mac", leader)?.row.command).toBe("open:files");
            expect(resolveKey(ev("n", "KeyN"), NONE, "mac", leader)?.row.command).toBe("open:terminal");
        } finally {
            setUserKeybindings([]);
        }
    });

    it("keeps the default chords when a binding spells their first key another way", () => {
        // As an agent's entry is stored: as typed, with the "mod" the docs teach.
        setUserKeybindings([{ key: "mod+shift+o x", command: "open:terminal" }]);
        try {
            const lead = ev("O", "KeyO", { ctrlKey: true, shiftKey: true });
            const leader = chordLeaderOf(lead, "other")!;
            expect(resolveKey(ev("f", "KeyF"), NONE, "other", leader)?.row.command).toBe("open:files");
        } finally {
            setUserKeybindings([]);
        }
    });

    it("keeps Ctrl+P for the palette outside a terminal", () => {
        expect(resolveKey(ev("p", "KeyP", { ctrlKey: true }), NONE, "other")?.row.command).toBe("view:command-palette");
    });

    it("leaves word selection to a text field", () => {
        expect(resolveKey(ev("ArrowLeft", "ArrowLeft", { ctrlKey: true, shiftKey: true }), TYPING, "other")).toBeNull();
        expect(resolveKey(ev("ArrowLeft", "ArrowLeft", { ctrlKey: true, shiftKey: true }), NONE, "other")?.row.command).toBe("pane:focus:left");
    });

    it("Ctrl+Shift+V is voice outside a terminal", () => {
        expect(resolveKey(ev("V", "KeyV", { ctrlKey: true, shiftKey: true }), TYPING, "other")?.row.command).toBe("pane:voice");
    });

    it("resolves the split chord in two steps", () => {
        const first = resolveKey(ev("S", "KeyS", { ctrlKey: true, shiftKey: true }), NONE, "other");
        expect(first?.chordStart).toBe(true);
        expect(resolveKey(ev("ArrowDown", "ArrowDown"), NONE, "other", "ctrl+shift+s")?.row.command).toBe("split:down");
    });

    it("resolves each Open chord in two steps, in a terminal too", () => {
        const wanted = { t: "open:terminal", f: "open:files", s: "open:swarm", k: "open:kanban", v: "open:vault", h: "open:history", i: "open:sysinfo", c: "app:connectors", m: "app:memory" };
        for (const ctx of [NONE, TERM, TYPING]) {
            const first = resolveKey(ev("O", "KeyO", { ctrlKey: true, shiftKey: true }), ctx, "other");
            expect(first?.chordStart).toBe(true);
            for (const [letter, command] of Object.entries(wanted)) {
                expect(resolveKey(ev(letter, `Key${letter.toUpperCase()}`), ctx, "other", "ctrl+shift+o")?.row.command).toBe(command);
            }
        }
        const mac = resolveKey(ev("O", "KeyO", { metaKey: true, shiftKey: true }), NONE, "mac");
        expect(mac?.chordStart).toBe(true);
        expect(resolveKey(ev("t", "KeyT"), NONE, "mac", "meta+shift+o")?.row.command).toBe("open:terminal");
    });

    it("keeps Back and Forward to the panes on keys that are not zoom", () => {
        expect(resolveKey(ev("-", "Minus", { ctrlKey: true, altKey: true }), TERM, "other")?.row.command).toBe("pane:history:back");
        expect(resolveKey(ev("_", "Minus", { ctrlKey: true, shiftKey: true }), TERM, "other")?.row.command).toBe("pane:history:forward");
        expect(resolveKey(ev("-", "Minus", { ctrlKey: true }), NONE, "other")?.row.command).toBe("view:zoom:out");
        expect(resolveKey(ev("-", "Minus", { ctrlKey: true }), NONE, "mac")?.row.command).toBe("pane:history:back");
        // In a terminal ⌃- is the shell's undo, so a Mac leaves it there.
        expect(resolveKey(ev("-", "Minus", { ctrlKey: true }), TERM, "mac")).toBeNull();
    });

    it("resolves the pane swap / resize, tab move and rename keys", () => {
        expect(resolveKey(ev("ArrowLeft", "ArrowLeft", { ctrlKey: true, altKey: true, shiftKey: true }), NONE, "other")?.row.command).toBe("pane:swap:left");
        expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true, shiftKey: true }), TERM, "other")?.row.command).toBe("pane:resize:up");
        expect(resolveKey(ev("ArrowUp", "ArrowUp", { altKey: true, shiftKey: true }), TYPING, "other")).toBeNull();
        expect(resolveKey(ev("PageUp", "PageUp", { ctrlKey: true, altKey: true, shiftKey: true }), NONE, "other")?.row.command).toBe("tab:moveLeft");
        expect(resolveKey(ev("F2", "F2"), NONE, "other")?.row.command).toBe("tab:rename");
        expect(resolveKey(ev("F2", "F2"), TERM, "other")).toBeNull();
    });

    it("Ctrl+L focuses the message box only in an agent pane", () => {
        expect(resolveKey(ev("l", "KeyL", { ctrlKey: true }), { ...TYPING, viewType: "agent" }, "other")?.row.command).toBe("agent:focusComposer");
        expect(resolveKey(ev("l", "KeyL", { ctrlKey: true }), { ...NONE, viewType: "files" }, "other")).toBeNull();
    });

    it("labels commands for menus", () => {
        expect(formatCommand("tab:new", "other")).toBe("Ctrl+Shift+T");
        expect(formatCommand("tab:new", "mac")).toBe("⌘T");
        expect(formatCommand("view:command-palette", "other")).toBe("Ctrl+Shift+P");
        expect(formatCommand("pane:refocus", "other")).toBe("");
    });
});

describe("pane keys in a text field", () => {
    const FOCUS_LEFT = ev("ArrowLeft", "ArrowLeft", { ctrlKey: true, shiftKey: true });
    const RESIZE_UP = ev("ArrowUp", "ArrowUp", { altKey: true, shiftKey: true });
    const EMPTY_FIELD: KeyContext = { ...TYPING, textInputFilled: false };

    it("move focus and resize from a field with nothing in it (a Shortcuts pane's filter holds the caret when it opens)", () => {
        expect(resolveKey(FOCUS_LEFT, EMPTY_FIELD, "other")?.row.command).toBe("pane:focus:left");
        expect(resolveKey(RESIZE_UP, EMPTY_FIELD, "other")?.row.command).toBe("pane:resize:up");
    });

    it("stay with the field once it holds text: they select a word or a line there", () => {
        expect(resolveKey(FOCUS_LEFT, TYPING, "other")).toBeNull();
        expect(resolveKey(RESIZE_UP, TYPING, "other")).toBeNull();
    });

    it("leave a plain-letter shortcut blocked in an empty field", () => {
        expect(resolveKey(ev("F2", "F2"), EMPTY_FIELD, "other")).toBeNull();
    });
});

describe("pane rows", () => {
    const FILES: KeyContext = { textInputFocus: false, textInputFilled: false, terminalFocus: false, viewType: "files", docTabsHost: false, agentMessageUp: false, agentMessageDown: false };
    const EDITOR: KeyContext = { textInputFocus: true, textInputFilled: true, terminalFocus: false, viewType: "editor", docTabsHost: true, agentMessageUp: false, agentMessageDown: false };

    it("a pane matches only its own rows", () => {
        expect(matchPaneKey(ev("N", "KeyN", { ctrlKey: true, shiftKey: true }), "files", "other")).toBe("files:newFolder");
        expect(matchPaneKey(ev("t", "KeyT", { ctrlKey: true }), "doctabs", "mac")).toBe("doctab:new");
        expect(matchPaneKey(ev("F", "KeyF", { ctrlKey: true, shiftKey: true }), "files", "other")).toBeNull();
    });

    it("the global dispatcher never runs a pane row; the global row is the fallback", () => {
        // In Files, the pane's own handler takes Ctrl+Shift+N first (new
        // folder) and marks it handled. When it doesn't (focus in its filter
        // box, say), the global row still applies.
        expect(resolveKey(ev("N", "KeyN", { ctrlKey: true, shiftKey: true }), FILES, "other")?.row.command).toBe("window:new");
        expect(resolveKey(ev("Tab", "Tab", { ctrlKey: true }), EDITOR, "other")?.row.command).toBe("tab:next");
        for (const c of _rowsForTests("other")) {
            if (c.row.pane) expect(resolveKey(ev("x", "KeyX"), NONE, "other")?.row.command).not.toBe(c.row.command);
        }
    });

    it("whenDisjoint understands flags, view types and docTabsHost", () => {
        expect(whenDisjoint("terminalFocus", "!terminalFocus")).toBe(true);
        expect(whenDisjoint("viewType == files", "viewType != files")).toBe(true);
        expect(whenDisjoint("viewType == files", "viewType == editor")).toBe(true);
        expect(whenDisjoint("docTabsHost", "viewType == files")).toBe(true);
        expect(whenDisjoint("!docTabsHost", "viewType == editor")).toBe(true);
        expect(whenDisjoint("docTabsHost", "viewType == editor")).toBe(false);
        expect(whenDisjoint("terminalFocus", "viewType == term")).toBe(false);
    });
});

describe("the keybindings setting", () => {
    afterEach(() => setUserKeybindings([]));

    it("takes a command by the name it is being renamed to", () => {
        const known = (id: string) => id === "open:swarm";
        expect(setUserKeybindings([{ key: "ctrl+shift+e", command: "open:fleet" }], known)).toEqual([]);
        expect(validEntries([{ key: "ctrl+shift+e", command: "-open:fleet" }])).toEqual([{ key: "ctrl+shift+e", command: "-open:swarm" }]);
        // A list not saved yet (an import) is judged the same way.
        expect(entryIssue({ key: "ctrl+shift+e", command: "open:fleet" })).toBeNull();
    });
    const CSE = ev("E", "KeyE", { ctrlKey: true, shiftKey: true });
    const CST = ev("T", "KeyT", { ctrlKey: true, shiftKey: true });

    it("adds a key alongside the defaults", () => {
        expect(setUserKeybindings([{ key: "ctrl+shift+e", command: "split:right" }])).toEqual([]);
        expect(resolveKey(CSE, NONE, "other")?.row.command).toBe("split:right");
        expect(resolveKey(ev("D", "KeyD", { ctrlKey: true, shiftKey: true }), NONE, "other")?.row.command).toBe("split:right");
    });

    it("a user key wins over a default on the same key", () => {
        setUserKeybindings([{ key: "ctrl+shift+t", command: "pane:new" }]);
        expect(resolveKey(CST, NONE, "other")?.row.command).toBe("pane:new");
    });

    it("-command unbinds every key, or just the one given", () => {
        setUserKeybindings([{ command: "-tab:new" }]);
        expect(resolveKey(CST, NONE, "other")).toBeNull();
        expect(formatCommand("tab:new", "other")).toBe("");
        setUserKeybindings([{ command: "-tab:next", key: "ctrl+Tab" }]);
        expect(resolveKey(ev("Tab", "Tab", { ctrlKey: true }), NONE, "other")).toBeNull();
        expect(resolveKey(ev("}", "BracketRight", { ctrlKey: true, shiftKey: true }), NONE, "other")?.row.command).toBe("tab:next");
    });

    it("applies only to the platform it names", () => {
        setUserKeybindings([{ key: "ctrl+shift+e", command: "split:right", platform: "mac" }]);
        expect(resolveKey(CSE, NONE, "other")).toBeNull();
        expect(resolveKey(CSE, NONE, "mac")?.row.command).toBe("split:right");
    });

    it("skips a bad entry with a warning and keeps the rest", () => {
        const warnings = setUserKeybindings([
            { key: "ctrl+hyper+e", command: "split:right" },
            { key: "ctrl+shift+e", command: "split:right", when: "nosuchflag" },
            { key: "ctrl+shift+e" },
            { key: "ctrl+shift+e", command: "pane:new" },
        ]);
        expect(warnings).toHaveLength(3);
        expect(resolveKey(CSE, NONE, "other")?.row.command).toBe("pane:new");
    });

    it("rejects a chord of more than two keys, and an empty key", () => {
        const warnings = setUserKeybindings([
            { key: "ctrl+k ctrl+s ctrl+d", command: "pane:new" },
            { key: " ", command: "pane:new" },
            { key: "", command: "-tab:new" },
        ]);
        expect(warnings).toHaveLength(3);
        expect(resolveKey(ev("k", "KeyK", { ctrlKey: true }), NONE, "other")).toBeNull();
        expect(resolveKey(CST, NONE, "other")?.row.command).toBe("tab:new");
    });

    it("rejects an unknown flag anywhere in when, not only before the first false term", () => {
        expect(setUserKeybindings([{ key: "ctrl+shift+e", command: "pane:new", when: "terminalFocus && nosuchflag" }])).toHaveLength(1);
        expect(() => resolveKey(CSE, TERM, "other")).not.toThrow();
    });

    it("unbinds by key, whatever the spelling", () => {
        setUserKeybindings([{ command: "-tab:next", key: "Ctrl+Tab" }]);
        expect(resolveKey(ev("Tab", "Tab", { ctrlKey: true }), NONE, "other")).toBeNull();
        setUserKeybindings([{ command: "-tab:new", key: "mod+t" }]);
        expect(resolveKey(ev("t", "KeyT", { metaKey: true }), NONE, "mac")).toBeNull();
    });

    it("a forwarded browser-pane key ignores a user row that can't apply there", () => {
        setUserKeybindings([{ key: "ctrl+shift+t", command: "term:clear", when: "terminalFocus" }]);
        expect(commandForKey("ctrl+shift+t", "other")).toBe("tab:new");
        setUserKeybindings([{ key: "ctrl+shift+t", command: "pane:close" }]);
        expect(commandForKey("ctrl+shift+t", "other")).toBe("pane:close");
    });

    it("an unbind removes your entries above it, not below", () => {
        setUserKeybindings([
            { key: "ctrl+shift+e", command: "split:right" },
            { command: "-split:right" },
            { key: "ctrl+shift+o", command: "split:right" },
        ]);
        expect(resolveKey(CSE, NONE, "other")).toBeNull();
        expect(resolveKey(ev("D", "KeyD", { ctrlKey: true, shiftKey: true }), NONE, "other")).toBeNull();
        expect(resolveKey(ev("O", "KeyO", { ctrlKey: true, shiftKey: true }), NONE, "other")?.row.command).toBe("split:right");
    });

    it("rejects an unknown command, so a typo can't disable a default key", () => {
        expect(setUserKeybindings([{ key: "ctrl+shift+t", command: "tab:ner" }])).toHaveLength(1);
        expect(resolveKey(CST, NONE, "other")?.row.command).toBe("tab:new");
        // A command the app knows outside the table (the command palette's) is fine.
        expect(setUserKeybindings([{ key: "ctrl+shift+e", command: "open:files" }], (id) => id === "open:files")).toEqual([]);
    });

    it("never binds a widget's command, so agents' RunCommand can't reach one", () => {
        const known = (id: string) => id === "ext:acme.prs/refresh";
        expect(setUserKeybindings([{ key: "ctrl+shift+e", command: "ext:acme.prs/refresh" }], known)).toEqual([
            `keybindings[0]: "ext:acme.prs/refresh" is a widget's command, which can't be bound to a key`,
        ]);
        expect(resolveKey(ev("E", "KeyE", { ctrlKey: true, shiftKey: true }), NONE, "other")?.row.command).not.toBe("ext:acme.prs/refresh");
    });

    it("bumps the version views follow", () => {
        const before = keybindingsVersion();
        setUserKeybindings([{ key: "ctrl+shift+e", command: "split:right" }]);
        expect(keybindingsVersion()).toBe(before + 1);
    });

    it("normalizes the space between chord steps", () => {
        setUserKeybindings([{ key: "ctrl+shift+e   ArrowDown", command: "split:down" }]);
        expect(() => helpSections("other")).not.toThrow();
        expect(formatCommand("split:down", "other")).toBe("Ctrl+Shift+E then ↓");
    });

    it("in a terminal: table commands keep their rule; others and terminalFocus keys apply", () => {
        setUserKeybindings(
            [
                { key: "ctrl+shift+e", command: "open:files" },
                { key: "ctrl+shift+o", command: "pane:voice", when: "terminalFocus" },
                { key: "ctrl+shift+u", command: "pane:voice" },
            ],
            (id) => id === "open:files"
        );
        expect(resolveKey(CSE, TERM, "other")?.row.command).toBe("open:files");
        expect(resolveKey(ev("O", "KeyO", { ctrlKey: true, shiftKey: true }), TERM, "other")?.row.command).toBe("pane:voice");
        expect(resolveKey(ev("U", "KeyU", { ctrlKey: true, shiftKey: true }), TERM, "other")).toBeNull();
    });

    it("shows in the help pane", () => {
        setUserKeybindings([{ key: "ctrl+shift+e", command: "split:right" }]);
        const panes = helpSections("other").find((s) => s.category === "Panes");
        expect(panes?.entries.find((e) => e.label === "Split right")?.keys).toContain("Ctrl+Shift+E");
    });
});
