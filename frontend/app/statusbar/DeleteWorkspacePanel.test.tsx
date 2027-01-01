// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UserWorkspaceInfo } from "@/app/store/services";

const { deleted, list } = vi.hoisted(() => ({ deleted: vi.fn(async () => {}), list: { current: [] as UserWorkspaceInfo[] } }));
vi.mock("@/app/store/user-workspace", async (original) => ({
    ...(await original<typeof import("@/app/store/user-workspace")>()),
    workspaceList: () => list.current,
}));
vi.mock("@/app/window/workspaces", () => ({ deleteWorkspace: deleted }));

import { DeleteWorkspacePanel } from "./DeleteWorkspacePanel";
import { requestWorkspacePanel, useWorkspacePanelRequest } from "./workspace-panel-request";

const ws = (id: string, name: string, current = false): UserWorkspaceInfo => ({ id, name, current, opened_at: 1, windows: 2, closed: 1 });

beforeEach(() => {
    list.current = [ws("a", "Default Workspace", true), ws("b", "Reviews")];
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("DeleteWorkspacePanel", () => {
    it("lists only the workspaces that are not open, then asks about the one picked", () => {
        render(() => <DeleteWorkspacePanel done={() => {}} />);
        const items = screen.getAllByTestId("workspace-picker-item");
        expect(items).toHaveLength(1);
        expect(items[0]).toHaveTextContent("Reviews");
        fireEvent.click(items[0]);
        expect(screen.getByRole("group", { name: "Delete “Reviews”?" })).toHaveTextContent("Its 3 windows and their tabs and panes are deleted.");
        expect(document.querySelector('[role="dialog"][aria-modal="true"]')).toBeNull();
    });

    it("deletes only on the confirm, and Cancel leaves every workspace", async () => {
        const done = vi.fn();
        render(() => <DeleteWorkspacePanel done={done} />);
        fireEvent.click(screen.getByTestId("workspace-picker-item"));
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(done).toHaveBeenCalledTimes(1);
        expect(deleted).not.toHaveBeenCalled();
        cleanup();

        render(() => <DeleteWorkspacePanel done={done} />);
        fireEvent.click(screen.getByTestId("workspace-picker-item"));
        fireEvent.click(screen.getByRole("button", { name: "Delete workspace" }));
        await vi.waitFor(() => expect(deleted).toHaveBeenCalledWith(expect.objectContaining({ id: "b" })));
        expect(done).toHaveBeenCalledTimes(2);
    });
});

describe("DeleteWorkspacePanel in a popover with its own height", () => {
    it("brings itself into view when it opens and again when the taller confirm replaces the list", async () => {
        const scrolled = vi.fn();
        Element.prototype.scrollIntoView = scrolled;
        render(() => <DeleteWorkspacePanel done={() => {}} />);
        await vi.waitFor(() => expect(scrolled).toHaveBeenCalledWith({ block: "nearest" }));
        scrolled.mockClear();
        fireEvent.click(screen.getByTestId("workspace-picker-item"));
        await vi.waitFor(() => expect(scrolled).toHaveBeenCalledWith({ block: "nearest" }));
    });
});

describe("the panel's workspace requests", () => {
    it("hands a request to the open panel, and the panel opens if it is closed", () => {
        const seen: string[] = [];
        const opened = vi.fn();
        window.addEventListener("agentmux:open-version-panel", opened);
        const [shown, setShown] = createSignal(true);
        render(() => <>{shown() ? <Taker seen={seen} /> : null}</>);
        requestWorkspacePanel("rename");
        requestWorkspacePanel("delete");
        expect(seen).toEqual(["rename", "delete"]);
        expect(opened).toHaveBeenCalledTimes(2);
        setShown(false);
        window.removeEventListener("agentmux:open-version-panel", opened);
    });
});

function Taker(props: { seen: string[] }) {
    useWorkspacePanelRequest({ rename: () => props.seen.push("rename"), delete: () => props.seen.push("delete") });
    return null;
}
