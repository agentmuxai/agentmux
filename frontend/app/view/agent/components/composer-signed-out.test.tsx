// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A signed-out agent sends nothing, so what the person types is not taken out of the box: the composer, the pane's real
 * send path and its kept-message return together.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentInput: vi.fn() }));

vi.mock("@/app/store/rpc-api", async (orig) => {
    const real = (await orig()) as { RpcApi: object };
    const calls = {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        SetMetaCommand: async () => {},
        ShellExecCommand: async () => ({ stdout: "", stderr: "", exit_code: 0 }),
        AttachmentsInfoCommand: async (_c: unknown, d: { ids: string[] }) => ({ items: d.ids.map((id) => ({ id, name: "notes.txt", bytes: 5, kind: id.startsWith("p") ? "image" : "text" })) }),
    };
    return { ...real, RpcApi: { ...real.RpcApi, ...calls } };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/hook/useVoiceInput", () => ({ getVoiceSession: () => ({ isListening: () => false, currentTargetId: () => null }) }));
vi.mock("@/app/store/focusManager", () => ({ focusManager: { claimFocusOnMount: () => {}, refocusNode: () => {} } }));
vi.mock("../hooks/useAgentDropAttach", () => ({ spliceComposerTokens: () => {} }));

import type { AgentViewModel } from "../agent-model";
import { getAttachmentDraft } from "../attachments/attachment-draft";
import { forgetRefusedSend, refusedSendOf } from "../failure/refused-send";
import { raiseFailure, clearFailure } from "../failure/failure-writer";
import { useKeptSendReturn } from "../failure/useKeptSendReturn";
import { useAgentCommands } from "../hooks/useAgentCommands";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { AgentComposerRegion } from "./AgentPaneRegions";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";

let seq = 0;
let blockId = "";
let model: AgentPaneModel;

/** The failure the pane raises before any turn when it finds no sign-in (useSyntheticAuthRow). */
const signedOutRow = () =>
    raiseFailure(model, {
        source: "command",
        failure: { code: "auth", title: "Not signed in", detail: "Sign in first.", retryable: false },
        at: Date.now(),
        turnAttempted: false,
        system: true,
    });

/** The composer over the pane's own send path. `signedOut` is what the launch's sign-in check found. */
function mount(start: { signedOut: boolean; working?: boolean }) {
    const [signedOut, setSignedOut] = createSignal(start.signedOut);
    let commands!: ReturnType<typeof useAgentCommands>;
    const vm = {
        blockId,
        blockAtom: () => ({ meta: {} }) as never,
        voiceTargetRef: { current: null },
        focusTargetRef: { current: null },
        giveFocus: () => true,
    } as unknown as AgentViewModel;
    const view = render(() => {
        commands = useAgentCommands({
            blockId,
            model,
            block: () => undefined,
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            setAuthUrl: () => {},
            canRetry: signedOut,
            loginWaiting: () => false,
            setAuthNotice: () => {},
            notifyControllerHealthy: () => {},
            forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {},
            endRecoveryFlow: () => {},
            isCancelled: () => false,
            resetCancelled: () => {},
            isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true,
            backToPicker: async () => {},
        });
        useKeptSendReturn({ blockId, loginWaiting: () => false, paneModel: model });
        return (
            <AgentComposerRegion
                commands={commands}
                offline={{ submit: (text: string) => commands.sendWithState(text) } as never}
                model={vm}
                agentName={() => "Test"}
                onTyping={() => {}}
                isComposerEmptyRef={() => {}}
            />
        );
    });
    const box = view.container.querySelector("textarea") as HTMLTextAreaElement;
    const type = async (text: string) => {
        fireEvent.input(box, { target: { value: text } });
        fireEvent.keyDown(box, { key: "Enter" });
        await vi.advanceTimersByTimeAsync(2_000);
    };
    return { ...view, box, type, commands: () => commands, setSignedOut };
}

const sent = () => hub.agentInput.mock.calls.map((c) => (c[1] as { message: string }).message);

beforeEach(() => {
    vi.useFakeTimers();
    hub.agentInput.mockReset();
    hub.agentInput.mockResolvedValue(undefined);
    blockId = `signed-out-${seq++}`;
    model = registerPane(blockId, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
});
afterEach(() => {
    cleanup();
    vi.useRealTimers();
    forgetRefusedSend(blockId);
    setComposerDraft(blockId, "");
    unregisterPane(blockId);
    resetDocSlots();
    resetPaneStateSlots();
});

describe("Enter on a signed-out agent", () => {
    it("keeps the words in the box, says why, and sends nothing", async () => {
        signedOutRow();
        const pane = mount({ signedOut: true });
        await pane.type("Summarize the release notes.");
        expect(pane.box.value).toBe("Summarize the release notes.");
        expect(sent()).toEqual([]);
        expect(refusedSendOf(blockId)).toBeUndefined();
        expect(pane.container.textContent).toContain("Not sent: this agent is signed out.");
    });

    it("holds them after a turn was refused for its sign-in too", async () => {
        raiseFailure(model, { source: "command", failure: { code: "auth", title: "Sign-in refused", detail: "401", retryable: false }, at: Date.now() });
        const pane = mount({ signedOut: false });
        await pane.type("go on");
        expect(pane.box.value).toBe("go on");
        expect(sent()).toEqual([]);
    });

    it("sends them once after the sign-in", async () => {
        signedOutRow();
        const pane = mount({ signedOut: true });
        await pane.type("go on");
        pane.setSignedOut(false);
        clearFailure(model, { reason: "recovered", system: true });
        await vi.advanceTimersByTimeAsync(2_000);
        expect(sent()).toEqual([]);
        fireEvent.keyDown(pane.box, { key: "Enter" });
        await vi.advanceTimersByTimeAsync(2_000);
        expect(sent()).toEqual(["go on"]);
        expect(pane.box.value).toBe("");
    });

    it.each(["/help", "!ls"])("still runs %s, which the pane runs itself", async (command) => {
        signedOutRow();
        const pane = mount({ signedOut: true });
        await pane.type(command);
        expect(pane.box.value).toBe("");
        expect(sent()).toEqual([]);
    });

    it.each(["/foo", "/compact", "/Users/me/notes.md is the file"])("holds %s, which would go to the agent", async (words) => {
        signedOutRow();
        const pane = mount({ signedOut: true });
        await pane.type(words);
        expect(pane.box.value).toBe(words);
        expect(refusedSendOf(blockId)).toBeUndefined();
    });

    it("holds /help with an image, which goes to the agent with it", async () => {
        signedOutRow();
        const pane = mount({ signedOut: true });
        const tray = getAttachmentDraft(blockId);
        await tray.restoreRefs([{ id: "p1", name: "shot.png" }]);
        await pane.type("/help with this picture");
        expect(pane.box.value).toBe("/help with this picture");
        expect(tray.refs()).toEqual([{ id: "p1", name: "shot.png" }]);
        expect(sent()).toEqual([]);
    });

    it.each(["!ls -a"])("holds %s with a file, which goes to the agent with it", async (words) => {
        signedOutRow();
        const pane = mount({ signedOut: true });
        const tray = getAttachmentDraft(blockId);
        await tray.restoreRefs([{ id: "a1", name: "notes.txt" }]);
        await pane.type(words);
        expect(pane.box.value).toBe(words);
        expect(tray.refs()).toEqual([{ id: "a1", name: "notes.txt" }]);
        expect(refusedSendOf(blockId)).toBeUndefined();
    });
});

describe("a message held while the agent worked, refused because its sign-in went", () => {
    it("comes back to the box, once", async () => {
        const pane = mount({ signedOut: false });
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "first" }, "user");
        await pane.type("and then this");
        expect(pane.box.value).toBe("");
        // The turn fails on the sign-in; the panel stands in for its row.
        raiseFailure(model, { source: "command", failure: { code: "auth", title: "Sign-in refused", detail: "401", retryable: false }, at: Date.now() });
        await pane.commands().flushHeldMessages();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(sent()).toEqual([]);
        expect(pane.box.value || getComposerDraft(blockId)).toBe("and then this");
        expect(refusedSendOf(blockId)).toBeUndefined();
    });
});
