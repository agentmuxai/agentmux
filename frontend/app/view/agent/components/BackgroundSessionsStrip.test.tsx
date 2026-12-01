// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The strip that tells the person which browser pages an agent has open with no window
 * (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §4.1): it shows nothing without a session, names each
 * session's site, and its Show button asks srv to bring that session into view.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const live = vi.hoisted(() => ({ url: {} as Record<string, string>, title: {} as Record<string, string> }));
const show = vi.hoisted(() => vi.fn());

vi.mock("@/app/store/block-atom-cache", () => ({
    getBlockMetaKeyAtom: (pane: string, key: string) => () => (key === "url" ? live.url[pane] : live.title[pane]),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { BrowserSessionShowCommand: show } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { BackgroundSessionsStrip, sessionsIn, siteOf } from "./BackgroundSessionsStrip";

beforeEach(() => {
    live.url = { s1: "https://example.com/a/b?c=d", s2: "https://docs.example.org/" };
    live.title = { s1: "Example page" };
    show.mockReset();
    show.mockResolvedValue({ shown: true });
});

afterEach(() => {
    cleanup();
});

describe("sessionsIn and siteOf", () => {
    it("reads only a list of non-empty ids", () => {
        expect(sessionsIn(undefined)).toEqual([]);
        expect(sessionsIn({ view: "agent" } as MetaType)).toEqual([]);
        expect(sessionsIn({ "agent:bgsessions": "s1" } as unknown as MetaType)).toEqual([]);
        expect(sessionsIn({ "agent:bgsessions": ["s1", "", 4, "s2"] } as unknown as MetaType)).toEqual(["s1", "s2"]);
    });

    it("names the site, and falls back to the text when it is not an address", () => {
        expect(siteOf("https://example.com/a/b?c=d")).toBe("example.com");
        expect(siteOf("not a url")).toBe("not a url");
        expect(siteOf(undefined)).toBe("");
    });
});

describe("BackgroundSessionsStrip", () => {
    it("renders nothing when the pane holds no session", () => {
        const [meta] = createSignal<MetaType | undefined>({ view: "agent" });
        render(() => <BackgroundSessionsStrip meta={meta} />);
        expect(screen.queryByRole("status")).toBeNull();
    });

    it("names each session by the page it is on now, and follows the meta as it changes", () => {
        const [meta, setMeta] = createSignal<MetaType | undefined>({ "agent:bgsessions": ["s1", "s2"] } as unknown as MetaType);
        render(() => <BackgroundSessionsStrip meta={meta} />);
        expect(screen.getByRole("status")).toBeInTheDocument();
        expect(screen.getByText("example.com")).toBeInTheDocument();
        expect(screen.getByText("Example page")).toBeInTheDocument();
        expect(screen.getByText("docs.example.org")).toBeInTheDocument();
        expect(screen.getAllByRole("button", { name: "Show" })).toHaveLength(2);

        setMeta({ "agent:bgsessions": ["s2"] } as unknown as MetaType);
        expect(screen.queryByText("example.com")).toBeNull();
        setMeta({ view: "agent" } as MetaType);
        expect(screen.queryByRole("status")).toBeNull();
    });

    it("asks srv to show the session whose Show button is pressed", async () => {
        const [meta] = createSignal<MetaType | undefined>({ "agent:bgsessions": ["s1", "s2"] } as unknown as MetaType);
        render(() => <BackgroundSessionsStrip meta={meta} />);
        fireEvent.click(screen.getAllByRole("button", { name: "Show" })[1]);
        await waitFor(() => expect(show).toHaveBeenCalledWith({}, { pane: "s2" }));
        expect(show).toHaveBeenCalledTimes(1);
    });

    it("says why when the session could not be shown", async () => {
        show.mockRejectedValue(new Error("NOT_FLOATING: the window is not open"));
        const [meta] = createSignal<MetaType | undefined>({ "agent:bgsessions": ["s1"] } as unknown as MetaType);
        render(() => <BackgroundSessionsStrip meta={meta} />);
        fireEvent.click(screen.getByRole("button", { name: "Show" }));
        expect(await screen.findByRole("alert")).toHaveTextContent("NOT_FLOATING: the window is not open");
    });
});
