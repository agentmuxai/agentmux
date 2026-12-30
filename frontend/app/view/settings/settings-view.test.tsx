// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for the Settings section tabs (`SettingsView`) — no test coverage existed
 * for this view before; added alongside the dynamic-pane-title fix (see
 * docs/specs/SPEC_SECTIONED_PANE_DYNAMIC_TITLE_2026_08_12.md §3.2, §8) since
 * that fix touches this file and there was nothing to catch a regression.
 * Mirrors section-pane.test.tsx / drone-pane.sections.render.test.tsx's structure where it
 * applies; Settings has no per-pane zoom and no meta-backed section state
 * (SettingsViewModel has no blockAtom), so there's no zoom `describe` block
 * and section switches are asserted via `model.activeSection()` directly
 * rather than an RPC mock.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
const devMode = vi.hoisted(() => ({ on: false }));
// The build's default: this test runs as a release build, so dev mode is off.
vi.mock("@/app/store/misc-utils", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/misc-utils")>()),
    isDev: () => devMode.on,
}));

// importOriginal, not a bare replacement object: each section file now also
// exports a *_SETTINGS search-index registry (SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md
// §3.2) that settings-index.ts aggregates and SettingsSearchBar reads — a
// bare `{ AppearanceSection: ... }` mock would strip that export out from
// under settings-index.ts too, since it replaces the whole module.
const opened = vi.hoisted(() => ({ openOrFocusPaneIdByView: vi.fn(async () => "swarm-block" as string | undefined) }));
vi.mock("@/app/store/block-component-registry", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    openOrFocusPaneIdByView: opened.openOrFocusPaneIdByView,
}));
vi.mock("./sections/appearance-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    AppearanceSection: () => <div data-testid="appearance-section" />,
}));
vi.mock("./sections/window-panes-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    WindowPanesSection: () => <div data-testid="window-section" />,
}));
vi.mock("./sections/terminal-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    TerminalSection: () => <div data-testid="terminal-section" />,
}));
vi.mock("./sections/sounds-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    SoundsSection: () => <div data-testid="sounds-section" />,
}));
vi.mock("./sections/notifications-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    NotificationsSection: () => <div data-testid="notifications-section" />,
}));
vi.mock("./sections/recording-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    RecordingSection: () => <div data-testid="recording-section" />,
}));
vi.mock("./sections/devices-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    DevicesSection: () => <div data-testid="devices-section" />,
}));
vi.mock("./sections/widgets-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    WidgetsSection: () => <div data-testid="widgets-section" />,
}));
vi.mock("./sections/agents-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    AgentsSection: () => <div data-testid="agents-section" />,
}));
vi.mock("./sections/advanced-section", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    AdvancedSection: () => <div data-testid="advanced-section" />,
}));

import { createRoot, createSignal } from "solid-js";
import { create as createSettings } from "./settings-instance";
import { SettingsView } from "./settings-view";
import { SettingsViewModel } from "./settings-model";
import { TERMINAL_SETTINGS } from "./sections/terminal-settings-index";
import { setPlatform } from "@/util/platformutil";

describe("SettingsView section tabs", () => {
    afterEach(() => {
        setPlatform("darwin");
        cleanup();
    });

    function renderSettings() {
        const model = new SettingsViewModel();
        const result = render(() => <SettingsView model={model} />);
        return { ...result, model };
    }

    it("orders the tabs as Appearance, Animations, Window & Panes, Browser, Terminal, Keyboard shortcuts, Sounds, Notifications & Tray, Recording, Paired devices, Widgets, Agents, Supervisor, Kanban, Advanced", () => {
        // Windows' and Linux's name for the notifications tab: macOS says menu bar.
        setPlatform("linux");
        renderSettings();
        const tabs = screen.getByRole("tablist", { name: "Settings section" });
        const labels = Array.from(tabs.querySelectorAll('[role="tab"]')).map((el) => el.textContent);
        expect(labels).toEqual(["Appearance", "Animations", "Window & Panes", "Browser", "Terminal", "Keyboard shortcuts", "Sounds", "Notifications & Tray", "Recording", "Paired devices", "Widgets", "Agents", "Supervisor", "Kanban", "Advanced"]);
    });

    it("defaults to the Appearance section visible", () => {
        renderSettings();
        expect(screen.getByTestId("appearance-section")).toBeInTheDocument();
        expect(screen.queryByTestId("terminal-section")).not.toBeInTheDocument();
    });

    // One tablist, along the top at every width
    // (SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md §5.4), before the
    // content it controls.
    it("renders one tablist, before the content it controls", () => {
        renderSettings();
        expect(screen.getAllByRole("tablist")).toHaveLength(1);
        const tablist = screen.getByRole("tablist", { name: "Settings section" });
        const panel = screen.getByRole("tabpanel");
        expect(tablist.compareDocumentPosition(panel) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        expect(panel.getAttribute("aria-labelledby")).toBe(screen.getByRole("tab", { name: "Appearance" }).id);
    });

    it("with a block, switches at once, saves to meta, and follows a section asked for from outside", async () => {
        const [meta, setMetaSignal] = createSignal<Record<string, unknown>>({ "settings:section": "browser" });
        let saved: Record<string, unknown> | null = null;
        // The meta write comes back later, like the real RPC.
        const block = { meta, setMeta: async (patch: Record<string, unknown>) => void (saved = patch) };
        const model = createRoot(() => new SettingsViewModel(block as never));
        expect(model.activeSection()).toBe("browser");
        model.setSection("widgets");
        expect(model.activeSection()).toBe("widgets");
        expect(saved).toEqual({ "settings:section": "widgets" });
        setMetaSignal({ "settings:section": "terminal" });
        await Promise.resolve();
        expect(model.activeSection()).toBe("terminal");
    });

    // The scroller is a wrapper around the section, one per section (SPEC_SETTINGS_WIDE_PANE_COLUMNS_2026_11_20.md 3.2):
    // a section that flows into columns has an auto height inside it, and a section picked next starts at the top.
    it("puts the section in its own scroll wrapper, a new one for each section", () => {
        const { model } = renderSettings();
        const first = screen.getByTestId("appearance-section").closest(".settings-scroll");
        expect(first).not.toBeNull();
        model.setSection("terminal");
        const second = screen.getByTestId("terminal-section").closest(".settings-scroll");
        expect(second).not.toBeNull();
        expect(second).not.toBe(first);
        expect(document.querySelectorAll(".settings-scroll")).toHaveLength(1);
    });

    it("clicking a tab switches the visible section", () => {
        const { model } = renderSettings();
        screen.getByRole("tab", { name: "Terminal" }).click();
        expect(model.activeSection()).toBe("terminal");
        expect(screen.getByTestId("terminal-section")).toBeInTheDocument();
        expect(screen.queryByTestId("appearance-section")).not.toBeInTheDocument();
    });

    // REPORT_FOCUS_ON_OPEN_AUDIT_2026_10_08.md: switching sections with the
    // mouse used to leave the caret on the tab, so typing didn't search.
    it("a tab picked with the mouse hands the caret back to the search, its text selected", async () => {
        const { model } = renderSettings();
        model.setQuery("font");
        const tab = screen.getByRole("tab", { name: "Terminal" });
        fireEvent.pointerDown(tab);
        tab.focus();
        tab.click();
        await Promise.resolve();
        await Promise.resolve();
        const search = screen.getByTestId("settings-search-input") as HTMLInputElement;
        expect(document.activeElement).toBe(search);
        expect([search.selectionStart, search.selectionEnd]).toEqual([0, search.value.length]);
    });

    it("arrow keys in the tab list keep the caret on the tabs", async () => {
        renderSettings();
        const tab = screen.getByRole("tab", { name: "Appearance" });
        tab.focus();
        fireEvent.keyDown(tab, { key: "ArrowRight" });
        await Promise.resolve();
        await Promise.resolve();
        expect(document.activeElement).toBe(screen.getByRole("tab", { name: "Animations" }));
    });
});

describe("SettingsView pane title", () => {
    afterEach(() => {
        cleanup();
    });

    it("defaults viewName() to 'Appearance'", () => {
        const model = new SettingsViewModel();
        expect(model.viewName()).toBe("Appearance");
    });

    it("viewName() reflects the active section after setSection", () => {
        const model = new SettingsViewModel();
        model.setSection("sounds");
        expect(model.viewName()).toBe("Sounds");
    });

    it("clicking a tab updates viewName() to match", () => {
        const model = new SettingsViewModel();
        render(() => (
            <SettingsView model={model} />
        ));
        screen.getByRole("tab", { name: "Advanced" }).click();
        expect(model.viewName()).toBe("Advanced");
    });
});

// SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md §3.5/§6.
describe("SettingsView search bar", () => {
    afterEach(() => cleanup());

    function renderSettings() {
        const model = new SettingsViewModel();
        render(() => (
            <SettingsView model={model} />
        ));
        return { model };
    }

    it("shows no results dropdown when the query is empty", () => {
        renderSettings();
        expect(screen.queryByTestId("settings-search-results")).not.toBeInTheDocument();
    });

    it("finds the Dev mode setting always, and the block ID option only in dev mode", () => {
        const found = (query: string) => {
            renderSettings();
            fireEvent.input(screen.getByTestId("settings-search-input"), { target: { value: query } });
            const labels = screen.queryAllByTestId("settings-search-result").map((r) => r.textContent ?? "");
            cleanup();
            return labels;
        };
        expect(found("devtools").some((l) => l.includes("Dev mode"))).toBe(true);
        expect(found("blockheader:showblockids").some((l) => l.includes("Show block IDs"))).toBe(false);
        devMode.on = true;
        try {
            expect(found("blockheader:showblockids").some((l) => l.includes("Show block IDs"))).toBe(true);
        } finally {
            devMode.on = false;
        }
    });

    it("finds a setting by a curated synonym, not just its literal label", () => {
        renderSettings();
        const input = screen.getByTestId("settings-search-input");
        fireEvent.input(input, { target: { value: "dark mode" } });
        const results = screen.getAllByTestId("settings-search-result");
        expect(results[0]).toHaveTextContent("Theme");
    });

    it("switches section and clears the query when a cross-section result is selected", () => {
        const { model } = renderSettings();
        expect(model.activeSection()).toBe("appearance");
        const input = screen.getByTestId("settings-search-input");
        // "clipboard" only matches a Terminal-section setting (Copy on
        // select) — not anything in the default Appearance section — so
        // selecting it must switch sections, not just filter within one.
        fireEvent.input(input, { target: { value: "clipboard" } });
        const result = screen.getAllByTestId("settings-search-result")[0];
        expect(result).toHaveTextContent("Copy on select");
        fireEvent.click(result);
        expect(model.activeSection()).toBe("terminal");
        expect(model.query()).toBe("");
        expect(screen.queryByTestId("settings-search-results")).not.toBeInTheDocument();
    });

    // A result in the last column of a section is the last row in the DOM: the jump is the same one, by id, and it needs
    // only some scrollable ancestor (SPEC_SETTINGS_WIDE_PANE_COLUMNS_2026_11_20.md 3.4).
    it("scrolls a chosen row to the middle of the view and highlights it, wherever it is in the section", async () => {
        const scrollIntoView = vi.fn();
        const original = Element.prototype.scrollIntoView;
        Element.prototype.scrollIntoView = scrollIntoView;
        // The row the mocked Terminal section does not draw.
        const row = document.createElement("div");
        row.id = `setting-${TERMINAL_SETTINGS.copyOnSelect.id}`;
        document.body.appendChild(row);
        try {
            const { model } = renderSettings();
            fireEvent.input(screen.getByTestId("settings-search-input"), { target: { value: "clipboard" } });
            const result = screen.getAllByTestId("settings-search-result")[0];
            expect(result).toHaveTextContent("Copy on select");
            fireEvent.click(result);
            // The jump runs in a microtask, once the section it is in has drawn.
            await Promise.resolve();
            expect(model.activeSection()).toBe("terminal");
            expect(scrollIntoView.mock.contexts[0]).toBe(row);
            expect(scrollIntoView).toHaveBeenCalledWith({ block: "center" });
            expect(row.classList.contains("setting-row--search-highlight")).toBe(true);
        } finally {
            Element.prototype.scrollIntoView = original;
            row.remove();
        }
    });

    it("opens the Supervisor section itself for a Supervisor result, on the row that matched", async () => {
        const original = Element.prototype.scrollIntoView;
        Element.prototype.scrollIntoView = vi.fn();
        try {
            const { model } = renderSettings();
            const input = screen.getByTestId("settings-search-input");
            fireEvent.input(input, { target: { value: "fleet budget" } });
            const result = screen.getAllByTestId("settings-search-result")[0];
            expect(result).toHaveTextContent("Fleet budget (judge calls and continuations per hour)");
            fireEvent.click(result);
            expect(model.activeSection()).toBe("supervisor");
            // Nothing opens in the Swarm any more: the settings are here.
            expect(opened.openOrFocusPaneIdByView).not.toHaveBeenCalled();
            await vi.waitFor(() => expect(document.getElementById("setting-supervisor.hourly")).not.toBeNull());
            await vi.waitFor(() => expect(Element.prototype.scrollIntoView).toHaveBeenCalled());
            expect(model.query()).toBe("");
        } finally {
            Element.prototype.scrollIntoView = original;
        }
    });

    it("lists an exact setting name alone, not the settings that only look like it", () => {
        renderSettings();
        const input = screen.getByTestId("settings-search-input");
        fireEvent.input(input, { target: { value: "Message accepted" } });
        const results = screen.getAllByTestId("settings-search-result");
        expect(results).toHaveLength(1);
        expect(results[0]).toHaveTextContent("Message accepted");
    });

    it("still finds a setting through a typo", () => {
        renderSettings();
        const input = screen.getByTestId("settings-search-input");
        fireEvent.input(input, { target: { value: "Copy on selct" } });
        expect(screen.getAllByTestId("settings-search-result")[0]).toHaveTextContent("Copy on select");
    });

    it("shows an empty state for a query with no match", () => {
        renderSettings();
        const input = screen.getByTestId("settings-search-input");
        fireEvent.input(input, { target: { value: "xyzzy_nonexistent_setting" } });
        expect(screen.getByTestId("settings-search-empty")).toBeInTheDocument();
    });
});

describe("Settings pane: the section to open at", () => {
    // The host passes meta as an accessor; reading it as an object silently
    // opened every Settings pane at Appearance (a browser pane's Manage
    // profiles… asks for Browser).
    function openWith(meta: Record<string, unknown>): string {
        return createRoot((dispose) => {
            const inst = createSettings({
                blockId: "b1",
                meta: () => meta as MetaType,
                setMeta: async () => {},
                isFocused: () => true,
                visibility: () => "active",
            });
            const title = inst.liveTitle!().text;
            dispose();
            return title;
        });
    }

    it("opens at the section its block asks for", () => {
        expect(openWith({ view: "settings", "settings:section": "browser" })).toBe("Browser");
    });

    it("opens at Appearance when none, or an unknown one, is asked for", () => {
        expect(openWith({ view: "settings" })).toBe("Appearance");
        expect(openWith({ view: "settings", "settings:section": "nope" })).toBe("Appearance");
    });
});

describe("SettingsView zoom", () => {
    afterEach(() => cleanup());

    it("zooms the whole view with the pane's shared zoom", () => {
        const [meta] = createSignal<Record<string, unknown>>({ "term:zoom": 1.25 });
        const block = { meta, setMeta: async () => {} };
        const { container } = render(() => <SettingsView model={new SettingsViewModel(block as never)} />);
        expect((container.querySelector(".settings-view-container") as HTMLElement).style.zoom).toBe("1.25");
    });

    it("stays at 100% without a block", () => {
        const { container } = render(() => <SettingsView model={new SettingsViewModel()} />);
        expect((container.querySelector(".settings-view-container") as HTMLElement).style.zoom).toBe("1");
    });
});
