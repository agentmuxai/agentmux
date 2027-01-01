// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PR #2647: a failed "add private skill" must not silently discard the
// name/content the user just typed — `addPrivate` never rejects (errors go
// to errorAtom), so a naive `.then(() => clearForm())` ran regardless.

import { cleanup, render, screen } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = { muxEventSubscribe: vi.fn(() => () => {}) };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SkillCatalogListForBundleCommand: vi.fn(),
        SkillCatalogBindToBundleCommand: vi.fn(),
        SkillCatalogUnbindFromBundleCommand: vi.fn(),
        SkillCatalogUpsertForBundleCommand: vi.fn(),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { RpcApi } from "@/app/store/rpc-api";
import { unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { BundleSkillsSection } from "./BundleSkillsSection";

afterEach(() => cleanup());

beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(RpcApi.SkillCatalogListForBundleCommand).mockResolvedValue([]);
});

function getInputs() {
    return {
        name: screen.getByPlaceholderText("Skill name") as HTMLInputElement,
        content: screen.getByPlaceholderText(/Skill content/) as HTMLTextAreaElement,
        submit: screen.getByRole("button", { name: /Add private skill/ }) as HTMLButtonElement,
    };
}

describe("BundleSkillsSection — add-private form", () => {
    test("a failed add does NOT clear the typed name/content", async () => {
        vi.mocked(RpcApi.SkillCatalogUpsertForBundleCommand).mockRejectedValue(
            new Error("skill name 'X' already bound to this bundle"),
        );
        render(() => <BundleSkillsSection bundleId="bundle-1" />);
        const user = userEvent.setup();
        const { name, content, submit } = getInputs();

        await user.type(name, "My Skill");
        await user.type(content, "Do the thing");
        await user.click(submit);

        await screen.findByText(/Add failed/);
        expect(name.value).toBe("My Skill");
        expect(content.value).toBe("Do the thing");
    });

    test("a successful add DOES clear the form", async () => {
        vi.mocked(RpcApi.SkillCatalogUpsertForBundleCommand).mockResolvedValue({
            id: "new-1", name: "My Skill", trigger: "", skill_type: "prompt",
            description: "", content: "Do the thing", is_global: false, created_at: 0, updated_at: 0,
        } as any);
        render(() => <BundleSkillsSection bundleId="bundle-1" />);
        const user = userEvent.setup();
        const { name, content, submit } = getInputs();

        await user.type(name, "My Skill");
        await user.click(submit);

        await vi.waitFor(() => expect(name.value).toBe(""));
        expect(content.value).toBe("");
    });
});

describe("BundleSkillsSection — a private skill half typed", () => {
    test("is unsaved text of its pane, until it is cleared", async () => {
        render(() => (
            <div data-blockid="pane-private">
                <BundleSkillsSection bundleId="bundle-1" />
            </div>
        ));
        const user = userEvent.setup();
        const { content } = getInputs();
        await Promise.resolve();
        expect(unsavedBlocks()).toEqual([]);
        await user.type(content, "Do the thing");
        expect(unsavedBlocks()).toEqual(["pane-private"]);
        await user.clear(content);
        expect(unsavedBlocks()).toEqual([]);
    });
});
