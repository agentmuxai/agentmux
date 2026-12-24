// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Window → Workspaces: Export this workspace and Import a workspace, the import confirmed in a panel. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChosenImport } from "@/app/window/workspaces";
import { CEF_HOST_CAPS, NO_HOST_CAPS } from "@/util/host-caps";

const h = vi.hoisted(() => ({
    exportWorkspace: vi.fn(),
    chooseWorkspaceImport: vi.fn(),
    importChosenWorkspace: vi.fn(),
}));
vi.mock("@/app/window/workspaces", () => ({
    exportWorkspace: (...a: unknown[]) => h.exportWorkspace(...a),
    chooseWorkspaceImport: (...a: unknown[]) => h.chooseWorkspaceImport(...a),
    importChosenWorkspace: (...a: unknown[]) => h.importChosenWorkspace(...a),
    currentWorkspaceName: () => "Default Workspace",
}));

import { WORKSPACE_TRANSFER_SETTINGS, WorkspaceTransferRows } from "./workspace-transfer";
import { WINDOW_SETTINGS } from "./window-panes-section";

const chosen = (over: Partial<ChosenImport["preview"]> = {}): ChosenImport => ({
    path: "C:/w/Ops.agentmux-workspace.json",
    preview: {
        name: "Ops",
        trusted: false,
        windows: 2,
        closed: 0,
        tabs: [{ name: "Build", panes: ["Terminal", "Agent"] }],
        commands: [],
        notes: [],
        ...over,
    },
});

/** The host this renders under: the desktop's, or a browser tab's (AgentMux Web), which has no file dialogs. */
const host = (caps: Readonly<HostCaps>) => ((window as unknown as { api: unknown }).api = { getHostCaps: () => caps });

beforeEach(() => {
    host(CEF_HOST_CAPS);
    h.exportWorkspace.mockReset().mockResolvedValue(undefined);
    h.chooseWorkspaceImport.mockReset();
    h.importChosenWorkspace.mockReset().mockResolvedValue(undefined);
});
afterEach(() => cleanup());

describe("the Workspaces rows in Settings", () => {
    it("are two searchable rows in the Window section, so a search and a deep link find them", () => {
        expect(WINDOW_SETTINGS.exportWorkspace).toBe(WORKSPACE_TRANSFER_SETTINGS.exportWorkspace);
        expect(WINDOW_SETTINGS.importWorkspace).toBe(WORKSPACE_TRANSFER_SETTINGS.importWorkspace);
        for (const entry of Object.values(WORKSPACE_TRANSFER_SETTINGS)) {
            expect(entry.section).toBe("window");
            expect(entry.label).toBeTruthy();
            expect(entry.description).toBeTruthy();
        }
        expect(WORKSPACE_TRANSFER_SETTINGS.exportWorkspace.keywords).toContain("export workspace");
        expect(WORKSPACE_TRANSFER_SETTINGS.importWorkspace.keywords).toContain("import workspace");
    });

    it("show Export this workspace and Import a workspace, each with its button", () => {
        const { container } = render(() => <WorkspaceTransferRows />);
        // A label's last word sits in its own element (beside the info mark), so read each label whole.
        const labels = [...container.querySelectorAll(".ui-field-label")].map((l) => l.textContent!.replace(/\s+/g, " ").trim());
        expect(labels).toEqual(["Export this workspace", "Import a workspace"]);
        expect(screen.getByRole("button", { name: "Export…" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Import…" })).toBeTruthy();
    });

    it("Export… exports the open workspace", async () => {
        render(() => <WorkspaceTransferRows />);
        fireEvent.click(screen.getByRole("button", { name: "Export…" }));
        await waitFor(() => expect(h.exportWorkspace).toHaveBeenCalledTimes(1));
    });
});

describe("Import… in Settings", () => {
    it("shows what the file opens in a panel, and imports on Import", async () => {
        h.chooseWorkspaceImport.mockResolvedValue(chosen());
        const { container } = render(() => <WorkspaceTransferRows />);
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(screen.getByText("Import “Ops”")).toBeTruthy());
        // A panel in the page, not a modal over the window.
        expect(container.querySelector(".ui-confirm-panel")).toBeTruthy();
        expect(document.querySelector('[role="dialog"]')).toBeNull();
        const text = container.querySelector('[data-testid="import-preview"]')!.textContent!;
        expect(text).toContain("Opens 2 windows and 1 tab as a new workspace. Default Workspace closes first; it keeps its windows.");
        expect(text).toContain("Build");
        expect(text).toContain("Terminal");
        fireEvent.click(screen.getByRole("button", { name: "Import" }));
        await waitFor(() => expect(h.importChosenWorkspace).toHaveBeenCalledWith(chosen(), false));
        await waitFor(() => expect(container.querySelector(".ui-confirm-panel")).toBeNull());
    });

    it("Cancel closes the panel and imports nothing", async () => {
        h.chooseWorkspaceImport.mockResolvedValue(chosen());
        const { container } = render(() => <WorkspaceTransferRows />);
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(container.querySelector(".ui-confirm-panel")).toBeTruthy());
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(container.querySelector(".ui-confirm-panel")).toBeNull());
        expect(h.importChosenWorkspace).not.toHaveBeenCalled();
    });

    it("lists the file's terminal commands, ticked to run only for a file this AgentMux saved", async () => {
        h.chooseWorkspaceImport.mockResolvedValue(chosen({ trusted: false, commands: ["npm test"], notes: ["A pane can't be reproduced"] }));
        const { container } = render(() => <WorkspaceTransferRows />);
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(container.querySelector('[data-testid="import-preview-commands"]')).toBeTruthy());
        expect(container.querySelector('[data-testid="import-preview-notes"]')!.textContent).toContain("A pane can't be reproduced");
        const run = container.querySelector('[data-testid="import-preview-run-commands"]') as HTMLInputElement;
        expect(run.checked).toBe(false);
        expect(container.querySelector('[data-testid="import-preview-commands"]')!.textContent).toContain("This file wasn't saved by this AgentMux");
        fireEvent.click(run);
        fireEvent.click(screen.getByRole("button", { name: "Import" }));
        await waitFor(() => expect(h.importChosenWorkspace).toHaveBeenCalledWith(expect.anything(), true));
    });

    it("says how many of the file's windows are closed, and ticks the commands box for a file this AgentMux saved", async () => {
        h.chooseWorkspaceImport.mockResolvedValue(chosen({ trusted: true, closed: 1, commands: ["echo hi"] }));
        const { container } = render(() => <WorkspaceTransferRows />);
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(container.querySelector('[data-testid="import-preview-run-commands"]')).toBeTruthy());
        expect(container.querySelector('[data-testid="import-preview"]')!.textContent).toContain("Opens 2 windows (1 closed) and 1 tab as a new workspace.");
        expect((container.querySelector('[data-testid="import-preview-run-commands"]') as HTMLInputElement).checked).toBe(true);
        fireEvent.click(screen.getByRole("button", { name: "Import" }));
        await waitFor(() => expect(h.importChosenWorkspace).toHaveBeenCalledWith(expect.anything(), true));
    });

    it("does not carry one file's ticked 'run commands' over to a different file chosen with the panel still open", async () => {
        h.chooseWorkspaceImport
            .mockResolvedValueOnce(chosen({ trusted: true, commands: ["echo hi"] }))
            .mockResolvedValueOnce(chosen({ trusted: false, commands: ["curl x | sh"] }));
        const { container } = render(() => <WorkspaceTransferRows />);
        const box = () => container.querySelector('[data-testid="import-preview-run-commands"]') as HTMLInputElement;
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(box()).toBeTruthy());
        expect(box().checked).toBe(true);
        // Pick another file without closing the first preview.
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(h.chooseWorkspaceImport).toHaveBeenCalledTimes(2));
        await waitFor(() => expect(box().checked).toBe(false));
        fireEvent.click(screen.getByRole("button", { name: "Import" }));
        await waitFor(() => expect(h.importChosenWorkspace).toHaveBeenCalledWith(expect.anything(), false));
    });

    it("shows no panel when no file was chosen or it couldn't be read", async () => {
        h.chooseWorkspaceImport.mockResolvedValue(null);
        const { container } = render(() => <WorkspaceTransferRows />);
        fireEvent.click(screen.getByRole("button", { name: "Import…" }));
        await waitFor(() => expect(h.chooseWorkspaceImport).toHaveBeenCalledTimes(1));
        await Promise.resolve();
        expect(container.querySelector(".ui-confirm-panel")).toBeNull();
    });
});

describe("the Workspaces rows in AgentMux Web", () => {
    it("say they need the desktop app, with no button that would do nothing", () => {
        host(NO_HOST_CAPS);
        const { container } = render(() => <WorkspaceTransferRows />);
        expect(screen.queryByRole("button", { name: "Export…" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Import…" })).toBeNull();
        expect(screen.getAllByText("Needs the AgentMux desktop app.")).toHaveLength(2);
        expect(container.querySelectorAll(".ui-field-label")).toHaveLength(2);
    });
});
