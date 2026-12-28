// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Connectors and Memory panes (section-pane.tsx and the two manifests).
 * docs/specs/SPEC_RETIRE_ARMORY_CONNECTORS_AND_KNOWLEDGE_PANES_2026_10_05.md,
 * docs/specs/SPEC_REMOTES_INTO_CONNECTORS_2026_10_08.md.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setPlatform } from "@/util/platformutil";

vi.mock("@/app/view/connectors/connectors-list", () => ({
    ConnectorsList: () => <div data-testid="accounts-manager" />,
}));
vi.mock("@/app/view/connectors/assistants/assistants-section", () => ({
    AssistantsSection: () => <div data-testid="assistants-section" />,
}));
vi.mock("@/app/view/global-bundle/global-bundle-manager", () => ({
    GlobalBundleManager: () => <div data-testid="global-bundle-manager" />,
}));
vi.mock("@/app/view/native-memory/native-memory-manager", () => ({
    NativeMemoryManager: () => <div data-testid="native-memory-manager" />,
}));
vi.mock("@/app/view/dreams/dreams-manager", () => ({
    DreamsManager: () => <div data-testid="dreams-manager" />,
}));
vi.mock("@/app/view/dreams/history-layer-manager", () => ({
    HistoryLayerManager: () => <div data-testid="history-layer-manager" />,
}));
vi.mock("@/app/view/dreams/dream-metrics-manager", () => ({
    DreamMetricsManager: () => <div data-testid="dream-metrics-manager" />,
}));
vi.mock("@/app/view/mcp/mcp-manager", () => ({
    McpManager: () => <div data-testid="mcp-manager" />,
}));
vi.mock("@/app/view/skill/skill-manager", () => ({
    SkillManager: () => <div data-testid="skill-manager" />,
}));
vi.mock("@/app/view/pollination/pollination-tab", () => ({
    PollinationTab: () => <div data-testid="pollination-tab" />,
}));
vi.mock("@/app/view/memory/conversation-history-manager", () => ({
    ConversationHistoryManager: () => <div data-testid="conversation-history-manager" />,
}));
// The Remotes list, standing in: it shows what the section gave its model.
const remotesModels = vi.hoisted(() => [] as { blockId: string; expandRequest: () => string; disposed: boolean }[]);
vi.mock("@/app/view/remotes/remotes-model", () => ({
    RemotesViewModel: class {
        blockId: string;
        expandRequest: () => string;
        disposed = false;
        constructor(ctx: { blockId: string; meta?: () => Record<string, unknown> | undefined }) {
            this.blockId = ctx.blockId;
            this.expandRequest = () => (ctx.meta?.()?.["remotes:expand"] as string | undefined) ?? "";
            remotesModels.push(this);
        }
        dispose() {
            this.disposed = true;
        }
    },
}));
vi.mock("@/app/view/remotes/remotes-view", () => ({
    RemotesView: (props: { model: { blockId: string; expandRequest: () => string } }) => (
        <div data-testid="remotes-view" data-block={props.model.blockId} data-expand={props.model.expandRequest()} />
    ),
}));
vi.mock("@/app/store/block-component-registry", () => ({
    openOrFocusPaneByView: vi.fn(() => Promise.resolve()),
}));

import type { PaneTabHostContext, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { create as createConnectors } from "@/app/view/connectors/connectors-instance";
import { create as createMemory } from "@/app/view/memory/memory-instance";

// The panes' real instances: their manifests are lazy (lazy-pane-tab.tsx) and
// would only give a stand-in until the code loads.
const connectorsPaneTab = { create: createConnectors } as unknown as PaneTabManifest;
const memoryPaneTab = { create: createMemory } as unknown as PaneTabManifest;

// A real signal behind the host context, so a setMeta write flows back into
// the pane the way the backend's meta push does.
const [blockMeta, setBlockMeta] = createSignal<Record<string, unknown>>({});
const setMetaMock = vi.fn((patch: Record<string, unknown>) => {
    setBlockMeta((prev) => ({ ...prev, ...patch }));
    return Promise.resolve();
});

function makeCtx(): PaneTabHostContext {
    return {
        blockId: "test-block",
        meta: blockMeta as unknown as PaneTabHostContext["meta"],
        setMeta: setMetaMock,
        isFocused: () => false,
        visibility: () => "active",
    };
}

function mount(manifest: PaneTabManifest, meta: Record<string, unknown> = {}) {
    setBlockMeta(meta);
    const instance = createRoot(() => manifest.create(makeCtx()));
    const ctx = makeCtx();
    const result = render(() => instance.component({ ctx }));
    return { ...result, instance, title: () => instance.liveTitle!().text };
}

function tabLabels(container: HTMLElement): string[] {
    return Array.from(container.querySelectorAll('[role="tab"] .ui-tab-label')).map((s) => s.textContent ?? "");
}

function visiblePane(container: HTMLElement): string | null {
    const pane = container.querySelector(".bundle-manager-section > .bundle-manager-pane:not(.is-hidden)");
    return pane?.querySelector("[data-testid]")?.getAttribute("data-testid") ?? null;
}

afterEach(() => {
    cleanup();
    setMetaMock.mockClear();
    setBlockMeta({});
    remotesModels.length = 0;
});

describe("Connectors pane", () => {
    it("has the sections Accounts, MCP servers, Remotes and Assistants, on Accounts by default", () => {
        const { container, title } = mount(connectorsPaneTab);
        expect(tabLabels(container)).toEqual(["Accounts", "MCP servers", "Remotes", "Assistants"]);
        expect(visiblePane(container)).toBe("accounts-manager");
        expect(title()).toBe("Connectors · Accounts");
    });

    it("opens on the section in connectors:section", () => {
        const { container, title } = mount(connectorsPaneTab, { "connectors:section": "mcp" });
        expect(visiblePane(container)).toBe("mcp-manager");
        expect(title()).toBe("Connectors · MCP servers");
    });

    it("falls back to Accounts for an unknown section", () => {
        const { container } = mount(connectorsPaneTab, { "connectors:section": "skills" });
        expect(visiblePane(container)).toBe("accounts-manager");
    });

    it("clicking a section writes connectors:section and shows it", () => {
        const { container, title } = mount(connectorsPaneTab);
        fireEvent.click(screen.getByRole("tab", { name: "MCP servers" }));
        expect(setMetaMock).toHaveBeenCalledWith({ "connectors:section": "mcp" });
        expect(visiblePane(container)).toBe("mcp-manager");
        expect(title()).toBe("Connectors · MCP servers");
    });
});

describe("Connectors → Remotes", () => {
    it("shows the Remotes list on this pane's block", () => {
        const { container, title } = mount(connectorsPaneTab, { "connectors:section": "remotes" });
        expect(visiblePane(container)).toBe("remotes-view");
        expect(title()).toBe("Connectors · Remotes");
        expect(container.querySelector('[data-testid="remotes-view"]')!.getAttribute("data-block")).toBe("test-block");
    });

    it("passes the pane's meta on, so another pane's link reaches the list", () => {
        const { container } = mount(connectorsPaneTab, { "connectors:section": "remotes" });
        setBlockMeta((m) => ({ ...m, "remotes:expand": "db1" }));
        expect(container.querySelector('[data-testid="remotes-view"]')!.getAttribute("data-expand")).toBe("db1");
    });

    it("builds the list only once Remotes is shown, then keeps it", () => {
        const { container } = mount(connectorsPaneTab);
        expect(remotesModels).toHaveLength(0);
        fireEvent.click(screen.getByRole("tab", { name: "Remotes" }));
        expect(remotesModels).toHaveLength(1);
        fireEvent.click(screen.getByRole("tab", { name: "Accounts" }));
        fireEvent.click(screen.getByRole("tab", { name: "Remotes" }));
        expect(remotesModels).toHaveLength(1);
        expect(visiblePane(container)).toBe("remotes-view");
    });

    it("disposes the list's model with the pane", () => {
        const { unmount } = mount(connectorsPaneTab, { "connectors:section": "remotes" });
        expect(remotesModels).toHaveLength(1);
        unmount();
        expect(remotesModels[0].disposed).toBe(true);
    });
});

describe("Mind pane (view id memory)", () => {
    it("has Workspace instructions, Agent memory, Skills, Dreams, Pollination and Conversation history, on Workspace instructions by default", () => {
        const { container, title } = mount(memoryPaneTab);
        expect(tabLabels(container)).toEqual([
            "Workspace instructions",
            "Agent memory",
            "Skills",
            "Dreams",
            "Pollination",
            "Conversation history",
        ]);
        expect(visiblePane(container)).toBe("global-bundle-manager");
        expect(title()).toBe("Mind · Workspace instructions");
    });

    it.each([
        ["skills", "skill-manager"],
        ["global", "global-bundle-manager"],
        ["personal", "native-memory-manager"],
        ["dreams", "dreams-manager"],
        ["pollination", "pollination-tab"],
        ["conversation-history", "conversation-history-manager"],
    ])("opens on memory:section=%s", async (section, testId) => {
        const { container } = mount(memoryPaneTab, { "memory:section": section });
        await vi.waitFor(() => expect(visiblePane(container)).toBe(testId));
    });

    it.each([
        ["history", "history"],
        ["metrics", "metrics"],
    ])("redirects the old %s section to Dreams opened at its %s group", async (section, group) => {
        const { container, title } = mount(memoryPaneTab, { "memory:section": section });
        expect(visiblePane(container)).toBe("dreams-manager");
        expect(title()).toBe("Mind · Dreams");
        await vi.waitFor(() =>
            expect(setMetaMock).toHaveBeenCalledWith({ "memory:section": "dreams", "memory:dreamsGroup": group })
        );
    });

    it("opens a pane saved on the old Bundles section on Workspace instructions", () => {
        const { container } = mount(memoryPaneTab, { "memory:section": "bundles" });
        expect(visiblePane(container)).toBe("global-bundle-manager");
    });

    it("keeps every section mounted, hiding all but the selected one", () => {
        const { container } = mount(memoryPaneTab);
        expect(container.querySelectorAll(".bundle-manager-section > .bundle-manager-pane")).toHaveLength(6);
        expect(container.querySelectorAll(".bundle-manager-section > .bundle-manager-pane.is-hidden")).toHaveLength(5);
    });

    it("clicking a tab writes memory:section", () => {
        const { container, title } = mount(memoryPaneTab);
        fireEvent.click(screen.getByRole("tab", { name: "Dreams" }));
        expect(setMetaMock).toHaveBeenCalledWith({ "memory:section": "dreams" });
        expect(visiblePane(container)).toBe("dreams-manager");
        expect(title()).toBe("Mind · Dreams");
    });

    // One tablist (element/ui TabbedPane) that is a rail or top tabs by width,
    // instead of a rail plus a hidden tab bar. It still precedes the sections,
    // so at narrow widths it sits at the top of the pane
    // (SPEC_RESPONSIVE_TAB_BAR_TOP_POSITION_2026_08_24.md).
    it("renders one tablist, before the sections", () => {
        const { container } = mount(memoryPaneTab);
        expect(screen.getAllByRole("tablist")).toHaveLength(1);
        const tablist = screen.getByRole("tablist", { name: "Memory section" });
        const panel = container.querySelector(".bundle-manager-section")!;
        expect(panel.getAttribute("role")).toBe("tabpanel");
        expect(tablist.compareDocumentPosition(panel) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("gives no tab a standing accent", () => {
        const { container } = mount(memoryPaneTab);
        const tabs = Array.from(container.querySelectorAll('[role="tab"]'));
        expect(tabs.map((el) => el.textContent)).not.toContain("Bundles");
        expect(tabs.filter((el) => el.className.includes("highlight"))).toEqual([]);
    });
});

describe("section pane zoom", () => {
    const wheel = (el: Element, init: WheelEventInit) =>
        el.dispatchEvent(new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init }));

    it("applies term:zoom as CSS zoom", () => {
        const { container } = mount(connectorsPaneTab, { "term:zoom": 1.2 });
        expect((container.querySelector(".section-pane-view") as HTMLElement).style.zoom).toBe("1.2");
    });

    // No zoom handler of its own: Ctrl+wheel is not stopped here, so it reaches the
    // window's shared handler (AppZoomHandler, app.tsx), which steps every pane the
    // same way and shows the indicator. SPEC_SYSINFO_TEXT_ZOOM_DENSITY_AND_ONE_ZOOM_PATH_2026_10_18.md §3.
    it("leaves Ctrl+Wheel to the window's shared zoom handler", () => {
        setPlatform("win32");
        const { container } = mount(memoryPaneTab);
        const view = container.querySelector(".section-pane-view")!;
        const seen = vi.fn();
        window.addEventListener("wheel", seen);
        const ev = new WheelEvent("wheel", { ctrlKey: true, deltaY: 100, bubbles: true, cancelable: true });
        view.dispatchEvent(ev);
        window.removeEventListener("wheel", seen);
        expect(seen).toHaveBeenCalledTimes(1);
        expect(ev.defaultPrevented).toBe(false);
        expect(setMetaMock).not.toHaveBeenCalled();
    });

    it("leaves a plain wheel and Ctrl+Shift+Wheel (all panes) alone", () => {
        const { container } = mount(memoryPaneTab);
        const view = container.querySelector(".section-pane-view")!;
        wheel(view, { deltaY: 100 });
        wheel(view, { ctrlKey: true, shiftKey: true, deltaY: 100 });
        expect(setMetaMock).not.toHaveBeenCalled();
    });
});
