// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Default shell, Custom: the path and arguments fields stay while the path is being saved. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const listed = "/usr/bin/fish";
const shellList = vi.fn(async () => ({
    shells: [{ path: listed, name: "fish", kind: "fish" }],
    automatic: listed,
    effective: { path: listed, source: "automatic" },
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ShellListCommand: () => shellList() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/block-layout-actions", () => ({ createNewPaneBlock: async () => {} }));

const [saved, setSaved] = createSignal<Record<string, unknown>>({});
vi.mock("@/app/store/global", () => ({ settingsAtom: () => saved() }));
// The write does not land by itself: each test says when srv's new settings arrive.
const written: Array<[string, unknown]> = [];
vi.mock("../settings-controls", () => ({ set: (key: string, value: unknown) => written.push([key, value]) }));

import { DefaultShellSetting } from "./default-shell";

const path = () => screen.getByPlaceholderText(/path/i) as HTMLInputElement;
const args = () => screen.queryByPlaceholderText(/argument/i) as HTMLInputElement | null;

async function pickCustom() {
    render(() => <DefaultShellSetting />);
    await screen.findByRole("option", { name: "fish" });
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "custom" } });
}

describe("DefaultShellSetting, Custom", () => {
    beforeEach(() => {
        written.length = 0;
        setSaved({});
        shellList.mockClear();
    });
    afterEach(() => cleanup());

    it("keeps the arguments field, and what is typed in it, while the path is being saved", async () => {
        await pickCustom();
        fireEvent.input(path(), { target: { value: "/opt/nu" } });
        const field = args()!;
        fireEvent.blur(path());
        field.focus();
        fireEvent.input(field, { target: { value: "-l" } });
        expect(written).toEqual([["term:localshellpath", "/opt/nu"]]);
        expect(args()).toBe(field);
        setSaved({ "term:localshellpath": "/opt/nu" });
        expect(args()).toBe(field);
        expect(field.value).toBe("-l");
        expect(document.activeElement).toBe(field);
    });

    it("shows the listed shell once a typed path turns out to be one", async () => {
        await pickCustom();
        fireEvent.input(path(), { target: { value: listed } });
        fireEvent.blur(path());
        setSaved({ "term:localshellpath": listed });
        await waitFor(() => expect(args()).toBeNull());
        expect((screen.getByRole("combobox") as HTMLSelectElement).value).toBe(listed);
    });

    it("asks srv for the shells again only when the shell setting changes", async () => {
        await pickCustom();
        setSaved({ "term:fontsize": 14 });
        expect(shellList).toHaveBeenCalledTimes(1);
    });
});
