// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TurnPhase } from "@/app/store/agent-pane-state/types";

const hub = vi.hoisted(() => ({
    nextPromptSuggestion: vi.fn(),
    updateMeta: vi.fn(),
    args: [] as string[],
    env: {} as Record<string, string>,
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        NextPromptSuggestionCommand: (...args: unknown[]) => hub.nextPromptSuggestion(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (type: string, id: string) => `${type}:${id}`,
    getMuxObjectAtom: () => () => ({ meta: { "cmd:args": hub.args, "cmd:env": hub.env } }),
}));
vi.mock("@/app/store/services", () => ({
    ObjectService: { UpdateObjectMeta: (...args: unknown[]) => hub.updateMeta(...args) },
}));
vi.mock("@/app/store/token-usage", () => ({ recordTurn: vi.fn() }));

import { setFullConfigAtom } from "@/app/store/config-signals";
import { noteCliPromptSuggestion } from "./cli-prompt-suggestion";
import { forgetSuggestionFeedback } from "./next-prompt-feedback";
import { useNextPromptSuggestion } from "./useNextPromptSuggestion";

const BLOCK_ID = "cli-b";

beforeEach(() => {
    hub.args = [];
    hub.env = {};
    setFullConfigAtom(null);
    hub.nextPromptSuggestion.mockReset().mockResolvedValue({ suggestion: "Show the diff", tokens: null });
    hub.updateMeta.mockReset().mockResolvedValue(undefined);
});
afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
    setFullConfigAtom(null);
    forgetSuggestionFeedback(BLOCK_ID);
});

function setup() {
    let setPhase!: (phase: TurnPhase) => void;
    let bumpTurnEnded!: () => void;
    let dispose: () => void = () => {};
    createRoot((done) => {
        dispose = done;
        const [phase, setP] = createSignal<TurnPhase>({ kind: "Idle" });
        const [turnEnded, setTurnEnded] = createSignal(0);
        setPhase = setP;
        bumpTurnEnded = () => setTurnEnded((n) => n + 1);
        useNextPromptSuggestion({
            blockId: BLOCK_ID,
            turnPhase: phase,
            turnJustEndedAtom: turnEnded,
            isComposerEmpty: () => true,
        });
    });
    return { setPhase, bumpTurnEnded, dispose };
}

async function finishTurn(setPhase: (phase: TurnPhase) => void, bumpTurnEnded: () => void): Promise<void> {
    setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "look at the diff", hidden: false });
    await Promise.resolve();
    setPhase({ kind: "Done", outcome: "completed", finishedAt: 2 });
    bumpTurnEnded();
    for (let i = 0; i < 8; i++) await Promise.resolve();
}

describe("useNextPromptSuggestion — a suggestion from the CLI", () => {
    it("sends the CLI's suggestion once, and writes only the answer that comes back", async () => {
        const { setPhase, bumpTurnEnded, dispose } = setup();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "look at the diff", hidden: false });
        await Promise.resolve();
        noteCliPromptSuggestion(BLOCK_ID, "Show the diff");
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2 });
        bumpTurnEnded();
        for (let i = 0; i < 8; i++) await Promise.resolve();

        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).toEqual(expect.objectContaining({ candidate: "Show the diff" }));
        expect(hub.updateMeta).toHaveBeenCalledWith(
            "block:cli-b",
            expect.objectContaining({ "term:next_prompt_suggestion": "Show the diff" }),
        );
        dispose();
    });

    it("keeps our suggestion when the CLI gave none and the launch has no flag", async () => {
        hub.nextPromptSuggestion.mockResolvedValue({ suggestion: "next thing", tokens: null });
        const { setPhase, bumpTurnEnded, dispose } = setup();
        noteCliPromptSuggestion(BLOCK_ID, "stale from a reload");
        await finishTurn(setPhase, bumpTurnEnded);

        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).not.toHaveProperty("candidate");
        expect(hub.updateMeta).toHaveBeenCalledWith(
            "block:cli-b",
            expect.objectContaining({ "term:next_prompt_suggestion": "next thing" }),
        );
        dispose();
    });

    it("asks us five seconds after the turn settles when the first turn sends none", async () => {
        vi.useFakeTimers();
        hub.args = ["--prompt-suggestions"];
        hub.env = { CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" };
        hub.nextPromptSuggestion.mockResolvedValue({ suggestion: "next thing", tokens: null });
        const { setPhase, bumpTurnEnded, dispose } = setup();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "look at the diff", hidden: false });
        await Promise.resolve();
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2 });
        bumpTurnEnded();
        await vi.advanceTimersByTimeAsync(1500);
        expect(hub.nextPromptSuggestion).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(3500);

        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).not.toHaveProperty("candidate");
        expect(hub.updateMeta).toHaveBeenCalledWith(
            "block:cli-b",
            expect.objectContaining({ "term:next_prompt_suggestion": "next thing" }),
        );
        noteCliPromptSuggestion(BLOCK_ID, "too late");
        await vi.advanceTimersByTimeAsync(5000);
        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("uses a CLI line that arrives during the wait, and does not ask twice", async () => {
        vi.useFakeTimers();
        hub.args = ["--prompt-suggestions"];
        hub.env = { CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" };
        const { setPhase, bumpTurnEnded, dispose } = setup();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "look at the diff", hidden: false });
        await Promise.resolve();
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2 });
        bumpTurnEnded();
        await vi.advanceTimersByTimeAsync(1400);
        expect(hub.nextPromptSuggestion).not.toHaveBeenCalled();
        noteCliPromptSuggestion(BLOCK_ID, "apply this to my function");
        await vi.advanceTimersByTimeAsync(100);

        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).toEqual(
            expect.objectContaining({ candidate: "apply this to my function" }),
        );
        await vi.advanceTimersByTimeAsync(5000);
        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("asks us at once when the flag is explicitly false", async () => {
        vi.useFakeTimers();
        hub.args = ["--prompt-suggestions", "false"];
        hub.env = { CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" };
        hub.nextPromptSuggestion.mockResolvedValue({ suggestion: "next thing", tokens: null });
        const { setPhase, bumpTurnEnded, dispose } = setup();
        await finishTurn(setPhase, bumpTurnEnded);
        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).not.toHaveProperty("candidate");
        dispose();
    });

    it("asks us at once when the person set the variable false", async () => {
        vi.useFakeTimers();
        hub.args = ["--prompt-suggestions"];
        hub.env = { CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "false" };
        hub.nextPromptSuggestion.mockResolvedValue({ suggestion: "next thing", tokens: null });
        const { setPhase, bumpTurnEnded, dispose } = setup();
        await finishTurn(setPhase, bumpTurnEnded);
        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).not.toHaveProperty("candidate");
        dispose();
    });

    it("does not ask us when suggestions are switched off", async () => {
        vi.useFakeTimers();
        setFullConfigAtom({ settings: { "agent:promptsuggestions": false } } as never);
        hub.args = ["--prompt-suggestions"];
        hub.env = { CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" };
        const { setPhase, bumpTurnEnded, dispose } = setup();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "look at the diff", hidden: false });
        await Promise.resolve();
        noteCliPromptSuggestion(BLOCK_ID, "apply this to my function");
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2 });
        bumpTurnEnded();
        await vi.advanceTimersByTimeAsync(5000);
        expect(hub.nextPromptSuggestion).not.toHaveBeenCalled();
        dispose();
    });

    it("clears the ghost text when the CLI's suggestion is withheld, and does not ask again", async () => {
        hub.nextPromptSuggestion.mockResolvedValue({ suggestion: "", tokens: null });
        const { setPhase, bumpTurnEnded, dispose } = setup();
        setPhase({ kind: "Submitting", submittedAt: 1, pendingContent: "look at the diff", hidden: false });
        await Promise.resolve();
        noteCliPromptSuggestion(BLOCK_ID, "Publish the release");
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 2 });
        bumpTurnEnded();
        for (let i = 0; i < 8; i++) await Promise.resolve();

        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).toEqual(expect.objectContaining({ candidate: "Publish the release" }));
        const shown = hub.updateMeta.mock.calls.map(([, patch]) => patch["term:next_prompt_suggestion"]);
        expect(shown.some((text) => text)).toBe(false);
        dispose();
    });

    it("takes a CLI line from a turn that starts streaming, without a composer submit", async () => {
        const { setPhase, bumpTurnEnded, dispose } = setup();
        await finishTurn(setPhase, bumpTurnEnded);
        hub.nextPromptSuggestion.mockClear();
        hub.args = ["--prompt-suggestions"];
        hub.env = { CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" };
        setPhase({ kind: "Streaming", bufferSize: 0, toolsActive: 0, lastEventMs: 0 });
        await Promise.resolve();
        noteCliPromptSuggestion(BLOCK_ID, "from outside the composer");
        setPhase({ kind: "Done", outcome: "completed", finishedAt: 3 });
        bumpTurnEnded();
        for (let i = 0; i < 8; i++) await Promise.resolve();

        expect(hub.nextPromptSuggestion).toHaveBeenCalledTimes(1);
        expect(hub.nextPromptSuggestion.mock.calls[0][1]).toEqual(
            expect.objectContaining({ candidate: "from outside the composer" }),
        );
        dispose();
    });
});
