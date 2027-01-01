// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { toolFilesOf } from "../../../agent-model/tool-files";
import type { ToolNode } from "../../../agent-model/types";

const h = vi.hoisted(() => ({
    open: vi.fn(async (_path: string, _opts: unknown) => {}),
    list: vi.fn(async (_client: unknown, _data: { path: string }, _opts: unknown): Promise<unknown> => ({})),
    said: vi.fn((_n: { message: string }) => {}),
    pane: vi.fn(async (_client: unknown, _data: Record<string, unknown>, _opts: unknown) => ({})),
}));
vi.mock("@/app/element/link-destinations", () => ({ openPathLink: h.open }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { FsListCommand: h.list, PaneOpenCommand: h.pane } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ pushNotification: h.said, atoms: {} }));
vi.mock("./ToolBlockOverlay", () => ({ ToolBlockOverlay: () => null }));

import { AgentPaneFilesProvider, type AgentPaneFiles } from "../agent-open-in-editor";
import { PEEK_ENTER_DELAY_MS } from "./hover-anchor";
import { ToolBlock } from "./ToolBlock";

const call = (toolName: string, params: Record<string, unknown>, over: Partial<ToolNode> = {}): ToolNode => ({
    type: "tool",
    id: "tc-1",
    tool: (["Read", "Write", "Edit", "Grep"].includes(toolName) ? toolName : "Other") as ToolNode["tool"],
    toolName,
    params,
    status: "success",
    collapsed: true,
    summary: toolName,
    ...over,
});

const HOST: AgentPaneFiles = { blockId: "pane-1", baseDir: "/work" };

function row(node: ToolNode, files: AgentPaneFiles | undefined) {
    const toggle = vi.fn();
    const view = render(() => (
        <AgentPaneFilesProvider files={() => files}>
            <ToolBlock node={node} pinned={false} onTogglePin={toggle} />
        </AgentPaneFilesProvider>
    ));
    const links = () => [...view.container.querySelectorAll<HTMLElement>(".agent-tool-file-link")];
    return { view, toggle, links };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => vi.clearAllMocks());
afterEach(cleanup);

describe("which files a tool call names", () => {
    const paths = (node: ToolNode) => toolFilesOf(node).map((f) => [f.path, f.shown, f.line]);

    it("reads each harness's own path field", () => {
        expect(paths(call("Read", { file_path: "/a.ts", offset: 40, limit: 5 }))).toEqual([["/a.ts", "/a.ts", 40]]);
        expect(paths(call("Write", { file_path: "/b.ts", content: "x\ny" }))).toEqual([["/b.ts", "/b.ts", undefined]]);
        expect(paths(call("Edit", { file_path: "/c.ts" }, { result: { patch: [{ start: 12, end: 14 }] } as never }))).toEqual([["/c.ts", "/c.ts", 12]]);
        expect(paths(call("NotebookEdit", { notebook_path: "/n.ipynb" }))).toEqual([["/n.ipynb", "/n.ipynb", undefined]]);
        expect(paths(call("view_file", { AbsolutePath: "/v.txt" }))).toEqual([["/v.txt", "/v.txt", undefined]]);
        expect(paths(call("StrReplaceFile", { path: "/k.py" }))).toEqual([["/k.py", "/k.py", undefined]]);
    });

    it("names every file of a patch, by name when there are several", () => {
        const node = call("FileChange", { changes: [{ path: "/p/src/one.ts" }, { path: "/p/src/two.ts" }] });
        expect(paths(node)).toEqual([["/p/src/one.ts", "one.ts", undefined], ["/p/src/two.ts", "two.ts", undefined]]);
    });

    it("never takes a path from what a tool printed", () => {
        expect(paths(call("Bash", { command: "cat /etc/passwd" }, { result: { content: "/etc/passwd" } as never }))).toEqual([]);
        expect(paths(call("Read", {}, { result: { file_path: "/etc/passwd" } as never }))).toEqual([]);
    });
});

describe("the file link on a tool row", () => {
    it("opens the file at the call's line without opening or closing the row", async () => {
        h.list.mockResolvedValue({ error: { kind: "not_a_directory" } });
        const { links, toggle } = row(call("Read", { file_path: "src/a.ts", offset: 7 }), HOST);
        fireEvent.click(links()[0]);
        await settle();
        // Beside the agent pane, so a magnified pane doesn't hide the editor.
        expect(h.pane.mock.calls[0][1]).toMatchObject({ file: "/work/src/a.ts", line: 7, split_reference_block_id: "pane-1", from_link: true });
        fireEvent.keyDown(links()[0], { key: "Enter" });
        await settle();
        expect(h.pane).toHaveBeenCalledTimes(2);
        expect(toggle).not.toHaveBeenCalled();
    });

    it("opens a folder in Files", async () => {
        h.list.mockResolvedValue({});
        const { links } = row(call("Grep", { pattern: "x", path: "/p/src" }), HOST);
        fireEvent.click(links()[0]);
        await settle();
        expect(h.open).toHaveBeenCalledWith("/p/src", { floating: false, line: undefined });
        expect(h.pane).not.toHaveBeenCalled();
    });

    // Opening can un-magnify the pane, which moves the row away with no mouse-leave: the card would stay.
    it("closes the row's hover card on the click", async () => {
        const { view, links } = row(call("Read", { file_path: "/a.ts" }), HOST);
        fireEvent.mouseEnter(view.container.querySelector(".agent-tool-summary")!);
        await new Promise((r) => setTimeout(r, PEEK_ENTER_DELAY_MS + 50));
        expect(document.querySelector(".agent-node-peek-tooltip-body")).not.toBeNull();
        fireEvent.click(links()[0]);
        await settle();
        expect(document.querySelector(".agent-node-peek-tooltip-body")).toBeNull();
    });

    it("says a file is not there instead of opening an empty editor", async () => {
        h.list.mockResolvedValue({ error: { kind: "not_found" } });
        const { links } = row(call("Write", { file_path: "/gone.ts" }, { status: "failed" }), HOST);
        fireEvent.click(links()[0]);
        await settle();
        expect(h.open).not.toHaveBeenCalled();
        expect(h.said.mock.calls[0][0].message).toBe("/gone.ts was never written: the call didn't go through.");
    });

    it("does not say a failed read never wrote its file", async () => {
        h.list.mockResolvedValue({ error: { kind: "not_found" } });
        const { links } = row(call("Read", { file_path: "/no.ts" }, { status: "failed" }), HOST);
        fireEvent.click(links()[0]);
        await settle();
        expect(h.said.mock.calls[0][0].message).toBe("/no.ts isn't there.");
    });

    it("leaves a container agent's file to srv, and reads nothing here", async () => {
        const { links } = row(call("Read", { file_path: "/workspace/a.ts" }), { ...HOST, confined: true });
        fireEvent.click(links()[0]);
        await settle();
        expect(h.list).not.toHaveBeenCalled();
        expect(h.open).toHaveBeenCalledWith("/workspace/a.ts", { floating: false, line: undefined, owner: { confined: true, blockId: "pane-1" } });
    });

    it("is plain text for an agent whose files are not on this computer", () => {
        const { links, view } = row(call("Read", { file_path: "/a.ts" }), undefined);
        expect(links()).toHaveLength(0);
        expect(view.container.querySelector(".agent-tool-detail")?.textContent).toBe("/a.ts");
    });
});
