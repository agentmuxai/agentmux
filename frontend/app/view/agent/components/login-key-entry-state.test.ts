// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The panel's key entry exists for a sign-in-only provider too, so its "signs in through X only" line can show. */

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({ getBlockMetaKeyAtom: () => () => "agent-1" }));
vi.mock("../flows/login-key", () => ({
    savedKeyFor: vi.fn(async () => null),
    saveKey: vi.fn(),
    useSavedKey: vi.fn(),
}));

import type { LoginSubject } from "../flows/login-subject";
import { createLoginKeyEntry } from "./login-key-entry-state";

function entryFor(subject: LoginSubject | null) {
    return createRoot((dispose) => {
        const entry = createLoginKeyEntry(
            () => subject,
            () => "block-1",
            () => "Pi test",
            () => {},
        )();
        dispose();
        return entry;
    });
}

describe("createLoginKeyEntry", () => {
    it("gives a sign-in-only provider an entry that saves nothing", async () => {
        const entry = entryFor({ label: "GitHub Copilot", harness: "Pi", signInOnlyVia: "GitHub" });
        expect(entry).toBeDefined();
        expect(await entry!.onSave("anything")).toBeNull();
    });

    it("gives a key provider an entry", () => {
        expect(entryFor({ label: "Claude", harness: "Pi", apiKeyService: "anthropic" })).toBeDefined();
    });

    it("gives nothing when no provider was chosen", () => {
        expect(entryFor(null)).toBeUndefined();
    });
});
