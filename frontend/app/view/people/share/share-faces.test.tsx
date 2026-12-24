// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { Person } from "../people-model";
import { setShareApi, type ShareApi, type ShareTarget } from "./share-api";
import { ShareFaces } from "./share-faces";
import { SHARE_UNDO_MS } from "./share-state";

const who = (id: string, name: string, nickname = ""): Person => ({ person_id: id, name, nickname, sources: ["lan"], added_ms: 1, you_share: 0 });
const sam = who("acct:sam", "Sam Rivera");
const kit = who("acct:kit", "Kit Lee", "Kitty");
const ann = who("loc:ann", "Ann");
const bo = who("loc:bo", "Bo");

/** An in-memory table of the same rules: a revoke can be restored, a grant is for one kind and ref. */
function makeApi(people: Person[], shared: string[] = []) {
    const live = new Set(shared.map((id) => `${id}|kanban_board|board-1`));
    const gone = new Set<string>();
    const keyOf = (id: string, t: ShareTarget) => `${id}|${t.kind}|${t.ref}`;
    const listeners = new Set<() => void>();
    const api = {
        people: vi.fn(async () => people),
        sharedWith: vi.fn(async (t: ShareTarget) => people.map((p) => p.person_id).filter((id) => live.has(keyOf(id, t)))),
        refsSharedWith: vi.fn(async () => []),
        grant: vi.fn(async (id: string, t: ShareTarget) => void live.add(keyOf(id, t))),
        revoke: vi.fn(async (id: string, t: ShareTarget) => {
            gone.add(keyOf(id, t));
            return live.delete(keyOf(id, t));
        }),
        restore: vi.fn(async (id: string, t: ShareTarget) => {
            if (!gone.delete(keyOf(id, t))) return false;
            live.add(keyOf(id, t));
            return true;
        }),
        subscribe: (h: () => void) => {
            listeners.add(h);
            return () => listeners.delete(h);
        },
    } satisfies ShareApi;
    return { api, changed: () => listeners.forEach((h) => h()), listeners, live };
}

const board = () => <ShareFaces kind="kanban_board" thingRef="board-1" title="Release" />;
const openPanel = async () => {
    fireEvent.click(screen.getByTestId("share-open"));
    return await screen.findByTestId("share-panel");
};

beforeEach(() => vi.useRealTimers());
afterEach(() => {
    cleanup();
    vi.useRealTimers();
    setShareApi(null);
});

describe("ShareFaces", () => {
    it("shows the faces of the people the thing is shared with, and +n past three", async () => {
        const t = makeApi([sam, kit, ann, bo], ["acct:sam", "acct:kit", "loc:ann", "loc:bo"]);
        setShareApi(t.api);
        const { container } = render(board);
        await waitFor(() => expect(container.querySelectorAll(".share-face").length).toBe(4));
        const faces = [...container.querySelectorAll(".share-face")].map((f) => f.textContent);
        expect(faces).toEqual(["S", "K", "A", "+1"]);
        expect(container.querySelector(".share-faces__stack")?.getAttribute("data-hover-tip")).toBe("Shared with Sam Rivera, Kitty, Ann, Bo");
    });

    it("keeps the Share button first and the faces after it, so a face added does not push the button sideways", async () => {
        const t = makeApi([sam, kit], ["acct:sam", "acct:kit"]);
        setShareApi(t.api);
        const { container } = render(board);
        await waitFor(() => expect(container.querySelectorAll(".share-face").length).toBe(2));
        const root = container.querySelector(".share-faces") as HTMLElement;
        expect(root.firstElementChild?.classList.contains("share-faces__anchor")).toBe(true);
        expect(root.lastElementChild?.classList.contains("share-faces__stack")).toBe(true);
    });

    it("takes the board id from an expression, and follows the board when it changes", async () => {
        const t = makeApi([sam]);
        setShareApi(t.api);
        const [id, setId] = createSignal("board-1");
        render(() => <ShareFaces kind="kanban_board" thingRef={id()} title="Release" />);
        await waitFor(() => expect(t.api.sharedWith).toHaveBeenCalledWith({ kind: "kanban_board", ref: "board-1" }));
        await openPanel();
        setId("board-2");
        fireEvent.click(await screen.findByRole("switch", { name: "Share with Sam Rivera" }));
        await waitFor(() => expect(t.api.grant).toHaveBeenCalledWith("acct:sam", { kind: "kanban_board", ref: "board-2" }));
    });

    it("shows no faces and still offers Share when nothing is shared", async () => {
        setShareApi(makeApi([sam]).api);
        const { container } = render(board);
        await waitFor(() => expect(screen.getByTestId("share-open")).toBeTruthy());
        expect(container.querySelector(".share-face")).toBeNull();
    });

    it("lists your people with a switch each, on for the ones it is shared with", async () => {
        setShareApi(makeApi([sam, kit], ["acct:kit"]).api);
        render(board);
        const panel = await openPanel();
        await waitFor(() => expect(panel.querySelectorAll('[role="switch"]').length).toBe(2));
        expect(screen.getByRole("switch", { name: "Share with Sam Rivera" }).getAttribute("aria-checked")).toBe("false");
        expect(screen.getByRole("switch", { name: "Share with Kitty" }).getAttribute("aria-checked")).toBe("true");
        expect(panel.textContent).toContain("They can look. They cannot change anything.");
    });

    it("a switch on grants it for this board only and the face appears", async () => {
        const t = makeApi([sam, kit]);
        setShareApi(t.api);
        const { container } = render(board);
        await openPanel();
        fireEvent.click(await screen.findByRole("switch", { name: "Share with Sam Rivera" }));
        await waitFor(() => expect(t.api.grant).toHaveBeenCalledWith("acct:sam", { kind: "kanban_board", ref: "board-1" }));
        await waitFor(() => expect(container.querySelectorAll(".share-faces__stack .share-face").length).toBe(1));
        expect(screen.getByRole("switch", { name: "Share with Sam Rivera" }).getAttribute("aria-checked")).toBe("true");
        expect(screen.getByRole("switch", { name: "Share with Kitty" }).getAttribute("aria-checked")).toBe("false");
    });

    it("a switch off revokes it, says so with an Undo, and Undo puts the same share back", async () => {
        const t = makeApi([sam], ["acct:sam"]);
        setShareApi(t.api);
        render(board);
        await openPanel();
        fireEvent.click(await screen.findByRole("switch", { name: "Share with Sam Rivera" }));
        const line = await screen.findByText("Stopped sharing with Sam Rivera.");
        expect(line).toBeTruthy();
        expect(t.live.size).toBe(0);
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        await waitFor(() => expect(t.api.restore).toHaveBeenCalledWith("acct:sam", { kind: "kanban_board", ref: "board-1" }));
        await waitFor(() => expect(screen.queryByText("Stopped sharing with Sam Rivera.")).toBeNull());
        expect(t.live.size).toBe(1);
    });

    it("the Undo goes away after ten seconds", async () => {
        const t = makeApi([sam], ["acct:sam"]);
        setShareApi(t.api);
        render(board);
        await openPanel();
        const sw = await screen.findByRole("switch", { name: "Share with Sam Rivera" });
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        fireEvent.click(sw);
        await vi.waitFor(() => expect(screen.queryByText("Stopped sharing with Sam Rivera.")).toBeTruthy());
        vi.advanceTimersByTime(SHARE_UNDO_MS + 1);
        await vi.waitFor(() => expect(screen.queryByText("Stopped sharing with Sam Rivera.")).toBeNull());
    });

    it("reads the table again when people change, so the page and the pane agree", async () => {
        const t = makeApi([sam]);
        setShareApi(t.api);
        const { container } = render(board);
        await waitFor(() => expect(t.api.sharedWith).toHaveBeenCalledTimes(1));
        t.live.add("acct:sam|kanban_board|board-1");
        t.changed();
        await waitFor(() => expect(container.querySelectorAll(".share-faces__stack .share-face").length).toBe(1));
    });

    it("says sharing could not be changed when srv refuses, and shows the real state", async () => {
        const t = makeApi([sam]);
        t.api.grant.mockRejectedValueOnce(new Error("no"));
        setShareApi(t.api);
        const { container } = render(board);
        await openPanel();
        fireEvent.click(await screen.findByRole("switch", { name: "Share with Sam Rivera" }));
        expect((await screen.findByRole("alert")).textContent).toBe("Sharing could not be changed.");
        expect(container.querySelector(".share-faces__stack")).toBeNull();
    });

    it("keeps the failure line after the re-read that follows it", async () => {
        const t = makeApi([sam]);
        t.api.grant.mockRejectedValueOnce(new Error("no"));
        setShareApi(t.api);
        render(board);
        await openPanel();
        const reads = t.api.sharedWith.mock.calls.length;
        fireEvent.click(await screen.findByRole("switch", { name: "Share with Sam Rivera" }));
        await waitFor(() => expect(t.api.sharedWith.mock.calls.length).toBeGreaterThan(reads));
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.getByRole("alert").textContent).toBe("Sharing could not be changed.");
    });

    it("reads again when the pane moves to another board, so the faces are that board's", async () => {
        const t = makeApi([sam], ["acct:sam"]);
        setShareApi(t.api);
        const [id, setId] = createSignal("board-1");
        const { container } = render(() => <ShareFaces kind="kanban_board" thingRef={id()} title="Release" />);
        await waitFor(() => expect(container.querySelectorAll(".share-face").length).toBe(1));
        setId("board-2");
        await waitFor(() => expect(t.api.sharedWith).toHaveBeenCalledWith({ kind: "kanban_board", ref: "board-2" }));
        await waitFor(() => expect(container.querySelectorAll(".share-face").length).toBe(0));
        setId("board-1");
        await waitFor(() => expect(container.querySelectorAll(".share-face").length).toBe(1));
    });

    it("offers no Undo on another board when the pane moved before the revoke landed", async () => {
        const t = makeApi([sam], ["acct:sam"]);
        let land = () => {};
        const landed = new Promise<void>((resolve) => (land = resolve));
        const revoke = t.api.revoke.getMockImplementation()!;
        t.api.revoke.mockImplementation(async (id, target) => {
            await landed;
            return revoke(id, target);
        });
        setShareApi(t.api);
        const [id, setId] = createSignal("board-1");
        render(() => <ShareFaces kind="kanban_board" thingRef={id()} title="Release" />);
        await openPanel();
        const sw = await screen.findByRole("switch", { name: "Share with Sam Rivera" });
        await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
        fireEvent.click(sw);
        setId("board-2");
        const reads = t.api.sharedWith.mock.calls.length;
        land();
        // The read that follows the revoke shows it has landed.
        await waitFor(() => expect(t.api.sharedWith.mock.calls.length).toBeGreaterThan(reads));
        expect(screen.queryByText("Stopped sharing with Sam Rivera.")).toBeNull();
        expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    });

    it("says there is no one yet when you have no people", async () => {
        setShareApi(makeApi([]).api);
        render(board);
        const panel = await openPanel();
        await waitFor(() => expect(panel.textContent).toContain("No one yet. Add a person in People to share with."));
    });

    it("stops listening when it is removed", async () => {
        const t = makeApi([sam]);
        setShareApi(t.api);
        render(board);
        await waitFor(() => expect(t.listeners.size).toBe(1));
        cleanup();
        expect(t.listeners.size).toBe(0);
    });
});
