// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An empty tab's words and sign-in reach a pane that is already open, and wait while nobody is signed in. */

import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { recycleBlockers } from "@/app/store/recycle-blockers";
import { giveWords } from "@/app/store/words-for-pane";

import { HandedWords } from "./HandedWords";

afterEach(cleanup);

describe("what an empty tab hands to an open pane", () => {
    it("starts the sign-in and holds the words, shown, until it is done", async () => {
        const [signedOut, setSignedOut] = createSignal(true);
        const signIn = vi.fn();
        const send = vi.fn();
        render(() => (
            <HandedWords blockId="open-pane" loading={() => false} signedOut={signedOut} signIn={signIn} send={send} />
        ));

        await giveWords("open-pane", "fix the build", true);

        await waitFor(() => expect(signIn).toHaveBeenCalledTimes(1));
        expect(send).not.toHaveBeenCalled();
        expect(screen.getByRole("status").textContent).toContain("fix the build");

        setSignedOut(false);
        expect(send).toHaveBeenCalledWith("fix the build");
        expect(screen.queryByRole("status")).toBeNull();
    });

    it("keeps the window from reloading itself while it holds words", async () => {
        render(() => (
            <HandedWords blockId="signed-out-pane" loading={() => false} signedOut={() => true} signIn={vi.fn()} send={vi.fn()} />
        ));
        expect(recycleBlockers()).toEqual([]);
        await giveWords("signed-out-pane", "fix the build");
        await waitFor(() => expect(recycleBlockers()).toHaveLength(1));
    });
});
