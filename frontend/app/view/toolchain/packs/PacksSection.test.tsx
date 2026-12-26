// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpcCall = vi.hoisted(() => vi.fn());
const showOpenFolderDialog = vi.hoisted(() => vi.fn());
const decidePack = vi.hoisted(() => vi.fn(async () => {}));
const removePack = vi.hoisted(() => vi.fn(async () => {}));

vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: { rpcCall } }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}) }));
vi.mock("@/store/global", () => ({
    getApi: () => ({ showOpenFolderDialog, approvals: { decidePack, removePack } }),
}));

import { CEF_HOST_CAPS, NO_HOST_CAPS } from "@/util/host-caps";
import { PacksSection } from "./PacksSection";
import type { PackAsk, PackList, PackRow } from "./packs-api";
import { refreshPacks, resetPacksForTests, startPacks } from "./packs-store";

const signed = { state: "signed" as const, publisher: "acme", fingerprint: "ab12", pinned: "ab12" };
const unsigned = { state: "unsigned" as const, publisher: "acme", fingerprint: null, pinned: null };

function row(over: Partial<PackRow> = {}): PackRow {
    return {
        id: "acme.desk",
        name: "Acme Desk",
        summary: "A made-up pack",
        version: "1.0.0",
        icon: null,
        skills: [],
        plan: null,
        hash: "h1",
        signature: signed,
        unknownMaker: false,
        source: "C:/packs/acme-desk",
        newer: null,
        previous: null,
        state: "ok",
        error: null,
        sourceProblem: null,
        canKeepData: true,
        widgets: [
            { id: "acme.board", name: "Board", version: "1.0.0", permissions: ["agents:read"], hasData: true },
        ],
        ...over,
    };
}

function ask(over: Partial<PackAsk> = {}): PackAsk {
    return {
        id: "acme.desk",
        name: "Acme Desk",
        summary: "A made-up pack",
        version: "1.1.0",
        icon: null,
        skills: [],
        plan: null,
        rollback: false,
        source: "C:/packs/acme-desk",
        hash: "h2",
        signature: signed,
        unknownMaker: false,
        change: "update",
        fromVersion: "1.0.0",
        question: "q1",
        widgets: [
            {
                id: "acme.board",
                name: "Board",
                version: "1.1.0",
                permissions: ["agents:read", "storage"],
                hasData: true,
                change: "updated",
                addedPermissions: ["storage"],
                droppedPermissions: [],
                replacesInstalledWidget: false,
            },
        ],
        removedWidgets: [],
        stagedBy: null,
        otherFiles: [],
        skipped: [],
        ...over,
    };
}

/** srv's answers: the list, and what staging says. */
function srv(list: Partial<PackList>, staged?: PackAsk | Error) {
    rpcCall.mockImplementation(async (command: string) => {
        if (command === "packs.list") return { packs: [], waiting: [], ...list };
        if (staged instanceof Error) throw staged;
        return { ask: staged };
    });
}

function show() {
    const [openKey, setOpenKey] = createSignal<string | null>(null);
    render(() => <PacksSection filter={() => ""} openKey={openKey} setOpenKey={setOpenKey} />);
    startPacks();
}

const open = async () => fireEvent.click(await screen.findByRole("button", { name: /Acme Desk/ }));
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const host = (caps: object) => ((window as unknown as { api: unknown }).api = { getHostCaps: () => caps });

beforeEach(() => {
    resetPacksForTests();
    host(CEF_HOST_CAPS);
    for (const f of [rpcCall, showOpenFolderDialog, decidePack, removePack]) f.mockClear();
});
afterEach(() => cleanup());

describe("AgentMux Packs", () => {
    it("says what a pack is when none is installed", async () => {
        srv({});
        show();
        await screen.findByText("A pack is a set of panes you install, update and remove together.");
        expect(button("Install from a folder…")).toBeInTheDocument();
    });

    it("shows the icon a pack gave, and a box for one that gave none", async () => {
        srv({ packs: [row({ icon: "rocket" }), row({ id: "acme.other", name: "Acme Other" })] });
        show();
        const given = await screen.findByRole("button", { name: /Acme Desk/ });
        expect(given.querySelector("i.fa-rocket")).not.toBeNull();
        expect(button(/Acme Other/).querySelector("i.fa-box")).not.toBeNull();
    });

    it("says what srv says when a pack change was left unfinished", async () => {
        srv({ notice: "A change to Acme Desk was cut short and couldn't be finished." });
        show();
        expect(await screen.findByText(/couldn't be finished/)).toBeTruthy();
    });

    it("installs from a folder with the person's answer", async () => {
        srv({}, ask({ change: "install", fromVersion: null }));
        showOpenFolderDialog.mockResolvedValue("C:/packs/acme-desk");
        show();
        fireEvent.click(await screen.findByRole("button", { name: "Install from a folder…" }));

        await screen.findByText("Install Acme Desk 1.1.0?");
        expect(rpcCall).toHaveBeenCalledWith("packs.stage", { path: "C:/packs/acme-desk" }, expect.anything());
        expect(showOpenFolderDialog).toHaveBeenCalledWith("Choose a pack's folder");
        expect(decidePack).not.toHaveBeenCalled();
        fireEvent.click(button("Install"));
        await waitFor(() => expect(decidePack).toHaveBeenCalledWith("acme.desk", "q1", "h2", true, "ab12"));
    });

    it("shows what an installed pack brought, and asks before updating with new permissions on their own", async () => {
        srv({ packs: [row({ newer: "1.1.0" })] }, ask());
        show();
        await open();
        expect(await screen.findByText("Board")).toBeInTheDocument();
        fireEvent.click(button("Update to 1.1.0…"));

        await screen.findByText("Update Acme Desk from 1.0.0 to 1.1.0?");
        expect(rpcCall).toHaveBeenCalledWith("packs.stage", { path: "C:/packs/acme-desk" }, expect.anything());
        expect(screen.getByText("New permissions")).toBeInTheDocument();
        fireEvent.click(button("Cancel"));
        await waitFor(() => expect(decidePack).toHaveBeenCalledWith("acme.desk", "q1", "h2", false, "ab12"));
    });

    it("shows a question that was already waiting, and what going back may cost", async () => {
        srv({ waiting: [ask({ change: "downgrade", version: "0.9.0" })] });
        show();
        await screen.findByText("Go back from Acme Desk 1.0.0 to 0.9.0?");
        expect(screen.getByText("The older version may not understand data the newer one saved.")).toBeInTheDocument();
        // Going back to an older pane is not an update of it.
        expect(screen.getByText("changed")).toBeInTheDocument();
        expect(screen.queryByText("updated")).toBeNull();
    });

    it("says on the open card that a pane has no permissions, as the question does", async () => {
        srv({ packs: [row({ widgets: [{ id: "acme.jar", name: "Jar", version: "1.0.0", permissions: [], hasData: false }] })] });
        show();
        await open();
        expect(await screen.findByText("No permissions")).toBeInTheDocument();
    });

    it("says who asked, and warns of another key", async () => {
        const other = { state: "key_changed" as const, publisher: "acme", fingerprint: "cd34", pinned: "ab12" };
        const waiting = ask({ change: "install", fromVersion: null, signature: other, stagedBy: "Robin" });
        srv({ waiting: [waiting] });
        show();
        await screen.findByText("Robin asked for this.");
        expect(screen.getByText(/a different key than acme/)).toBeInTheDocument();
        expect(button("Install anyway")).toBeInTheDocument();
    });

    it("says why an answer was refused, under the question as it is now", async () => {
        const list = { waiting: [ask()] };
        srv(list);
        decidePack.mockImplementationOnce(async () => {
            list.waiting = [ask({ question: "q2", version: "1.2.0" })];
            throw new Error("something changed since you were asked");
        });
        show();
        fireEvent.click(await screen.findByRole("button", { name: "Update" }));
        await screen.findByText("Update Acme Desk from 1.0.0 to 1.2.0?");
        expect(screen.getByRole("alert")).toHaveTextContent("something changed since you were asked");
        fireEvent.click(button("Update"));
        await waitFor(() => expect(decidePack).toHaveBeenLastCalledWith("acme.desk", "q2", "h2", true, "ab12"));
    });

    it("shows a refusal as srv words it", async () => {
        srv({}, new Error("This isn't from the maker of the pack you have."));
        showOpenFolderDialog.mockResolvedValue("C:/packs/other");
        show();
        fireEvent.click(await screen.findByRole("button", { name: "Install from a folder…" }));
        expect(await screen.findByRole("alert")).toHaveTextContent("This isn't from the maker of the pack you have.");
    });

    it("keeps what a signed pack's panes saved unless the person says otherwise", async () => {
        srv({ packs: [row()] });
        show();
        await open();
        fireEvent.click(button("Remove…"));
        expect(screen.getByRole("checkbox")).not.toBeChecked();
        fireEvent.click(button("Remove pack"));
        await waitFor(() => expect(removePack).toHaveBeenCalledWith("acme.desk", false));
    });

    it("says when a pack's saved data cannot be kept, and sends only the person's tick", async () => {
        srv({ packs: [row({ signature: unsigned, canKeepData: false })] });
        show();
        await open();
        fireEvent.click(button("Remove…"));
        expect(screen.queryByRole("checkbox")).toBeNull();
        expect(screen.getByText(/Anything they saved is deleted/)).toBeInTheDocument();
        fireEvent.click(button("Remove pack"));
        await waitFor(() => expect(removePack).toHaveBeenCalledWith("acme.desk", false));
    });

    it("keeps the data of a damaged pack whose signature and saved data can't be read", async () => {
        const widgets = [{ id: "acme.board", name: "Board", version: "1.0.0", permissions: [], hasData: null }];
        srv({ packs: [row({ state: "broken", signature: null, canKeepData: null, widgets })] });
        show();
        await open();
        fireEvent.click(button("Remove…"));
        expect(screen.getByText(/Anything they saved is kept/)).toBeInTheDocument();
        expect(screen.queryByText("They have saved nothing.")).toBeNull();
        fireEvent.click(button("Remove pack"));
        await waitFor(() => expect(removePack).toHaveBeenCalledWith("acme.desk", false));
    });

    it("does not say nothing was saved by a damaged pack that lists no panes", async () => {
        srv({ packs: [row({ state: "broken", signature: null, canKeepData: null, widgets: [] })] });
        show();
        await open();
        fireEvent.click(button("Remove…"));
        expect(screen.queryByText("They have saved nothing.")).toBeNull();
        expect(screen.getByText(/Anything they saved is kept/)).toBeInTheDocument();
    });

    it("speaks of no data being deleted when there is none", async () => {
        const widgets = [{ id: "acme.board", name: "Board", version: "1.0.0", permissions: [], hasData: false }];
        srv({ packs: [row({ signature: unsigned, canKeepData: false, widgets })] });
        show();
        await open();
        fireEvent.click(button("Remove…"));
        expect(screen.getByText("They have saved nothing.")).toBeInTheDocument();
        expect(screen.queryByText(/is deleted/)).toBeNull();
    });

    it("shows a waiting question however the pane is filtered", async () => {
        srv({ waiting: [ask()] });
        render(() => <PacksSection filter={() => "node"} openKey={() => null} setOpenKey={() => {}} />);
        startPacks();
        await screen.findByText("Update Acme Desk from 1.0.0 to 1.1.0?");
    });

    it("says when the folder a pack came from is gone", async () => {
        srv({ packs: [row({ sourceProblem: "missing" })] });
        show();
        await open();
        expect(await screen.findByText(/The folder it was installed from is gone/)).toBeInTheDocument();
    });

    it("shows the pack as it is now in a card and a question that are already open", async () => {
        srv({ packs: [row({ newer: "1.1.0" })] });
        show();
        await open();
        expect(await screen.findByRole("button", { name: "Update to 1.1.0…" })).toBeInTheDocument();
        fireEvent.click(button("Remove…"));
        await screen.findByText("Its panes go: Board.");

        const updated = { id: "acme.board", name: "Planner", version: "1.1.0", permissions: [], hasData: true };
        srv({ packs: [row({ version: "1.1.0", widgets: [updated] })] });
        await refreshPacks();

        await waitFor(() => expect(screen.queryByRole("button", { name: "Update to 1.1.0…" })).toBeNull());
        expect(screen.getByText("Planner")).toBeInTheDocument();
        expect(screen.getByText("Its panes go: Planner.")).toBeInTheDocument();
    });

    it("in a browser offers nothing that would need the app, and says so", async () => {
        host(NO_HOST_CAPS);
        srv({ packs: [row({ newer: "1.1.0" })], waiting: [ask()] });
        show();
        await open();
        expect(screen.getByText(/needs the AgentMux app/)).toBeInTheDocument();
        for (const name of ["Install from a folder…", "Update to 1.1.0…", "Remove…", "Update"]) {
            expect(screen.queryByRole("button", { name })).toBeNull();
        }
    });
});
