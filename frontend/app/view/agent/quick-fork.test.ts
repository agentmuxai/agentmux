// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// vi.mock calls below are hoisted above this import by vitest — see
// open-history-tab.test.ts's own note on why this ordering is safe despite
// not using a dynamic import.
import { quickForkAgent } from "./quick-fork";

const getNodeByBlockId = vi.fn();
const openBlockInStack = vi.fn();
const closeBlockInStack = vi.fn();
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ getNodeByBlockId }),
    openBlockInStack: (...args: unknown[]) => openBlockInStack(...args),
    closeBlockInStack: (...args: unknown[]) => closeBlockInStack(...args),
}));

const getObjectValue = vi.fn();
const activeTabId = vi.fn();
const pushNotification = vi.fn();
vi.mock("@/app/store/global", () => ({
    atoms: { activeTabId: () => activeTabId() },
    pushNotification: (...args: unknown[]) => pushNotification(...args),
    MOS: {
        getObjectValue: (...args: unknown[]) => getObjectValue(...args),
        makeORef: (kind: string, id: string) => `${kind}:${id}`,
    },
}));

const forkAgentDefinitionCommand = vi.fn();
const listAgentIdentitiesCommand = vi.fn();
const setMetaCommand = vi.fn();
const copyForkHistoryCommand = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        CopyForkHistoryCommand: (...args: unknown[]) => copyForkHistoryCommand(...args),
        ForkAgentDefinitionCommand: (...args: unknown[]) => forkAgentDefinitionCommand(...args),
        ListAgentIdentitiesCommand: (...args: unknown[]) => listAgentIdentitiesCommand(...args),
        SetMetaCommand: (...args: unknown[]) => setMetaCommand(...args),
    },
}));

const rpcCall = vi.fn();
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: (...args: unknown[]) => rpcCall(...args) },
}));

const deleteBlock = vi.fn();
vi.mock("@/app/store/services", () => ({
    ObjectService: { DeleteBlock: (...args: unknown[]) => deleteBlock(...args) },
}));

const holdLeafRevealGate = vi.fn();
const scheduleLeafRevealLift = vi.fn();
vi.mock("@/app/store/tab-reveal", () => ({
    holdLeafRevealGate: (...args: unknown[]) => holdLeafRevealGate(...args),
    scheduleLeafRevealLift: (...args: unknown[]) => scheduleLeafRevealLift(...args),
}));

const resolveEffectiveLaunchProvider = vi.fn();
vi.mock("@/app/view/agent/agent-launch-env", () => ({
    resolveEffectiveLaunchProvider: (...args: unknown[]) => resolveEffectiveLaunchProvider(...args),
}));

const resolveProviderAlias = vi.fn();
vi.mock("@/app/view/agent/providers", () => ({
    PROVIDERS: {
        claude: { id: "claude" },
        codex: { id: "codex" },
    },
    resolveProviderAlias: (...args: unknown[]) => resolveProviderAlias(...args),
}));

const setNotificationAction = vi.fn();
vi.mock("@/app/notification/usenotification", () => ({
    setNotificationAction: (...args: unknown[]) => setNotificationAction(...args),
}));

const unlockKeyring = vi.fn(async () => ({}));
vi.mock("@/app/view/accounts/muxbus-keyring-unlock", () => ({ unlockMuxBusKeyring: () => unlockKeyring() }));

vi.mock("@/app/view/vault/vault-store", () => ({ loadVaultKeyring: vi.fn() }));

vi.mock("@/util/logger", () => ({
    Logger: { warn: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

describe("quickForkAgent", () => {
    const launchAgentDefinition = vi.fn();
    const model: { blockId: string; launchAgentDefinition: typeof launchAgentDefinition; launchError?: string | null } = {
        blockId: "source-block",
        launchAgentDefinition,
    };

    beforeEach(() => {
        vi.clearAllMocks();
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["source-block"] } });
        getObjectValue.mockReturnValue({ meta: { view: "agent", agentId: "source-def", "agent:sessionid": "sid-parent" } });
        activeTabId.mockReturnValue("tab-1");
        forkAgentDefinitionCommand.mockResolvedValue({ id: "forked-def", name: "X #2", agent_type: "host" });
        openBlockInStack.mockResolvedValue("new-block-1");
        launchAgentDefinition.mockResolvedValue(true);
        resolveEffectiveLaunchProvider.mockResolvedValue("claude");
        resolveProviderAlias.mockImplementation((id: string) => id);
        listAgentIdentitiesCommand.mockResolvedValue([]);
        setMetaCommand.mockResolvedValue(undefined);
        copyForkHistoryCommand.mockResolvedValue({ copied: true, reason: "", bytes: 10 });
        closeBlockInStack.mockResolvedValue(undefined);
        deleteBlock.mockResolvedValue(undefined);
        holdLeafRevealGate.mockReturnValue(1);
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("returns false when the pane has no live agent to fork", async () => {
        getObjectValue.mockReturnValue(undefined);
        expect(await quickForkAgent(model)).toBe(false);
        expect(forkAgentDefinitionCommand).not.toHaveBeenCalled();
    });

    it("returns false when the pane's own layout node can't be found", async () => {
        getNodeByBlockId.mockReturnValue(undefined);
        expect(await quickForkAgent(model)).toBe(false);
        expect(forkAgentDefinitionCommand).not.toHaveBeenCalled();
    });

    it("forks the definition, pushes the new block onto THIS pane's own stack (not a new window tab), and launches with history carryover", async () => {
        listAgentIdentitiesCommand.mockResolvedValue([{ account_id: "acct-1", provider: "claude" }]);
        const result = await quickForkAgent(model);

        expect(forkAgentDefinitionCommand).toHaveBeenCalledWith(
            expect.anything(),
            { source_id: "source-def", branch_label: "", carries_history: true },
        );
        // A tab of the source block's own pane — the same primitive Agent
        // History and the "+" new-tab button use, NOT a WorkspaceService.CreateTab call.
        // Created already naming its agent, so the tab opens on the
        // conversation, never on the picker ("My Agents").
        expect(openBlockInStack).toHaveBeenCalledWith(expect.anything(), { blockId: "source-block" }, "agent", {
            view: "agent",
            agentId: "forked-def",
            agentName: "X #2",
            agentProvider: "claude",
        });
        expect(launchAgentDefinition).toHaveBeenCalledTimes(1);
        const [forkedDef, overrides, targetBlockId, targetTabId] = launchAgentDefinition.mock.calls[0];
        expect(forkedDef).toEqual({ id: "forked-def", name: "X #2", agent_type: "host" });
        expect(overrides.continueSessionId).toBe("sid-parent");
        expect(overrides.forkSession).toBe(true);
        // Always inherits the source's own bound account (spec §5, revised
        // 2026-08-22) — no separate unbound/opt-in variant.
        expect(overrides.accountId).toBe("acct-1");
        expect(targetBlockId).toBe("new-block-1");
        expect(targetTabId).toBe("tab-1");
        expect(result).toBe(true);
    });

    describe("a fork is an exact copy: its pane opens with the parent's history", () => {
        it("copies the parent's history into the fork before the fork's pane opens", async () => {
            const order: string[] = [];
            copyForkHistoryCommand.mockImplementation(async () => {
                order.push("copy");
                return { copied: true, reason: "", bytes: 10 };
            });
            openBlockInStack.mockImplementation(async () => {
                order.push("open");
                return "new-block-1";
            });
            await quickForkAgent(model);
            expect(copyForkHistoryCommand).toHaveBeenCalledWith(expect.anything(), {
                fork_id: "forked-def",
                source_id: "source-def",
                session_id: "sid-parent",
                provider: "claude",
            });
            expect(order).toEqual(["copy", "open"]);
        });

        it("copies nothing when the fork starts fresh: a provider that can't continue the conversation, or no session", async () => {
            resolveEffectiveLaunchProvider.mockResolvedValue("codex");
            await quickForkAgent(model);
            getObjectValue.mockReturnValue({ meta: { view: "agent", agentId: "source-def" } });
            resolveEffectiveLaunchProvider.mockResolvedValue("claude");
            await quickForkAgent(model);
            expect(copyForkHistoryCommand).not.toHaveBeenCalled();
            expect(launchAgentDefinition).toHaveBeenCalledTimes(2);
        });

        it("still launches the fork when the copy fails", async () => {
            copyForkHistoryCommand.mockRejectedValue(new Error("store busy"));
            expect(await quickForkAgent(model)).toBe(true);
            expect(launchAgentDefinition).toHaveBeenCalledTimes(1);
        });

        /** What was written into the fork's pane about its history. */
        const said = () => setMetaCommand.mock.calls.map((call) => call[1].meta["quickfork:historyNotCopied"]).filter(Boolean);

        it.each([
            ["a locked keyring", "KEYRING_LOCKED: The keyring is locked. Unlock it first, then fork.", "The keyring is locked. Unlock it first, then fork."],
            ["any other failure", "copyforkhistory: copy transcript: disk is full", "copy transcript: disk is full"],
        ])("says in the fork's pane why its history wasn't copied: %s", async (_, error, reason) => {
            copyForkHistoryCommand.mockRejectedValue(new Error(error));
            expect(await quickForkAgent(model)).toBe(true);
            expect(said()).toEqual([{ agentId: "forked-def", reason }]);
        });

        it.each(["not_the_last_session", "no_parent_history"])("says so when srv found no record of the conversation (%s)", async (reason) => {
            copyForkHistoryCommand.mockResolvedValue({ copied: false, reason, bytes: 0 });
            await quickForkAgent(model);
            expect(said()).toEqual([{ agentId: "forked-def", reason: "no saved record of that conversation was found." }]);
        });

        it("says nothing when the fork has its history", async () => {
            await quickForkAgent(model);
            copyForkHistoryCommand.mockResolvedValue({ copied: false, reason: "fork_has_history", bytes: 0 });
            await quickForkAgent(model);
            expect(said()).toEqual([]);
        });
    });

    describe("a locked keyring that would leave the history behind", () => {
        const source = (more: Record<string, unknown>) =>
            getObjectValue.mockReturnValue({ meta: { view: "agent", agentId: "source-def", ...more } });
        const asked = () => forkAgentDefinitionCommand.mock.calls.map((call) => call[1].carries_history);

        it("tells srv when it asks for a fork that is to carry history, and for no other", async () => {
            source({ agentProvider: "claude", "agent:sessionid": "sid-parent" });
            await quickForkAgent(model);
            source({ agentProvider: "codex", "agent:sessionid": "sid-parent" });
            await quickForkAgent(model);
            source({ agentProvider: "claude" });
            await quickForkAgent(model);
            expect(asked()).toEqual([true, undefined, undefined]);
        });

        it("opens and launches nothing, says why, and the button beside it unlocks", async () => {
            forkAgentDefinitionCommand.mockRejectedValue(
                new Error("KEYRING_LOCKED: The keyring is locked. Unlock it first, then fork.")
            );
            expect(await quickForkAgent(model)).toBe(false);
            expect(openBlockInStack).not.toHaveBeenCalled();
            expect(launchAgentDefinition).not.toHaveBeenCalled();
            expect(copyForkHistoryCommand).not.toHaveBeenCalled();
            const notice = pushNotification.mock.calls[0][0] as NotificationType;
            expect(notice.message).toBe("The keyring is locked. Unlock it first, then fork.");
            expect(notice.actions).toEqual([
                { label: "Unlock", actionKey: "quick-fork-unlock-keyring", operatorOnly: expect.stringContaining("person") },
            ]);
            const [actionKey, run] = setNotificationAction.mock.calls[0];
            expect(actionKey).toBe("quick-fork-unlock-keyring");
            expect(unlockKeyring).not.toHaveBeenCalled();
            run();
            expect(unlockKeyring).toHaveBeenCalledTimes(1);
        });

        it("offers no unlock for any other refusal, whatever its words", async () => {
            forkAgentDefinitionCommand.mockRejectedValue(new Error("the keyring is locked, or so it says"));
            await quickForkAgent(model);
            expect((pushNotification.mock.calls[0][0] as NotificationType).actions).toBeUndefined();
        });
    });

    it("a fork whose launch is refused says why, and leaves nothing behind for the picker to say again", async () => {
        launchAgentDefinition.mockImplementation(async () => {
            model.launchError = "X #2's environment is sealed with the Vault key.";
            return false;
        });
        await quickForkAgent(model);
        expect((pushNotification.mock.calls[0][0] as NotificationType).message).toBe(
            "X #2's environment is sealed with the Vault key."
        );
        expect(model.launchError).toBeNull();
    });

    describe("the fork starts as the source is RUNNING", () => {
        const launchedOverrides = async (meta: Record<string, unknown>) => {
            getObjectValue.mockReturnValue({ meta: { view: "agent", agentId: "source-def", "agent:sessionid": "sid-parent", ...meta } });
            await quickForkAgent(model);
            return launchAgentDefinition.mock.calls[0][1];
        };

        it("carries the source's model, effort and mode, not the defaults", async () => {
            const o = await launchedOverrides({ "agent:runtime": { model: "opus", effort: "xhigh", permissionMode: "plan" } });
            expect(o.carryOverRuntime).toEqual({ model: "opus", effort: "xhigh", permissionMode: "plan" });
        });

        it("carries what the source actually runs: its definition's own --model wins over the stored selection", async () => {
            const o = await launchedOverrides({
                "agent:runtime": { model: "sonnet", effort: "high", permissionMode: "bypass" },
                "agent:provider_flags": "--model opus --effort low",
            });
            expect(o.carryOverRuntime).toMatchObject({ model: "opus", effort: "low" });
        });

        it("carries the model and effort picked on an ACP harness pane, which the runtime cannot hold", async () => {
            const o = await launchedOverrides({ "agent:harness-choice": { model: "grok-4", effort: "minimal" } });
            expect(o.harnessChoice).toEqual({ model: "grok-4", effort: "minimal" });
        });

        it("carries no harness choice when the source has none", async () => {
            const o = await launchedOverrides({});
            expect(o.harnessChoice).toBeUndefined();
        });

        it("a source with no runtime of its own forks onto the defaults it was showing", async () => {
            const o = await launchedOverrides({});
            expect(o.carryOverRuntime).toMatchObject({ model: "sonnet", effort: "high", permissionMode: "bypass" });
        });
    });

    // No leaf reveal gate: it hid the whole pane (black) until the main thread
    // went quiet, which a long copied history keeps busy. The new tab is created
    // naming its agent and mounts behind its own loading cover instead.
    it("never hides the pane while it forks", async () => {
        await quickForkAgent(model);
        launchAgentDefinition.mockResolvedValue(false);
        await quickForkAgent(model);
        forkAgentDefinitionCommand.mockRejectedValue(new Error("boom"));
        await quickForkAgent(model);
        expect(holdLeafRevealGate).not.toHaveBeenCalled();
        expect(scheduleLeafRevealLift).not.toHaveBeenCalled();
    });

    // Codex's review of PR #2746: the several RPCs this function awaits
    // (fork, identity lookup, pane.open, launch) leave a window for the
    // user to switch window tabs mid-flight. launchAgentDefinition's
    // ControllerResyncCommand would otherwise resolve "the active tab" at its
    // own execution time (possibly AFTER the switch), registering the new
    // block under the wrong tab — so the active tab id is captured ONCE,
    // synchronously, before any await. pane.open no longer needs it: with
    // stack_onto_block_id the server takes the tab from the pane's own block.
    it("places the new block by the pane's own block and launches it under the tab captured before any await", async () => {
        activeTabId.mockReturnValue("tab-original");
        let resolveForkCommand: (v: unknown) => void;
        forkAgentDefinitionCommand.mockReturnValue(
            new Promise((resolve) => { resolveForkCommand = resolve; }),
        );

        const pending = quickForkAgent(model);
        // Simulate the user switching window tabs while the fork RPC is
        // still in flight — a later read of activeTabId() must NOT affect
        // this in-progress call.
        activeTabId.mockReturnValue("tab-switched-to");
        resolveForkCommand!({ id: "forked-def", name: "X #2", agent_type: "host" });
        await pending;

        expect(openBlockInStack).toHaveBeenCalledWith(
            expect.anything(),
            { blockId: "source-block" },
            "agent",
            expect.anything()
        );
        const [, , , targetTabId] = launchAgentDefinition.mock.calls[0];
        expect(targetTabId).toBe("tab-original");
    });

    it("returns the launch result even when launchAgentDefinition itself reports failure (best-effort logging, not a thrown error)", async () => {
        launchAgentDefinition.mockResolvedValue(false);
        expect(await quickForkAgent(model)).toBe(false);
    });

    // Codex P2 on PR #2746: a failed launch previously left the new block
    // pushed onto the stack and active, stranding the user on a blank/
    // broken pane-stack tab with no visible way to recover.
    it("pops the new block back out of the stack and returns false when launchAgentDefinition reports failure", async () => {
        launchAgentDefinition.mockResolvedValue(false);
        expect(await quickForkAgent(model)).toBe(false);
        expect(closeBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "new-block-1");
    });

    it("does not push closeBlockInStack when the launch succeeds", async () => {
        await quickForkAgent(model);
        expect(closeBlockInStack).not.toHaveBeenCalled();
    });

    // Codex's second-round review of PR #2746: the cleanup above is
    // otherwise silent — without a notification, the fork just flashes in
    // and back out with no indication anything went wrong.
    it("pushes a failure notification when launchAgentDefinition reports failure", async () => {
        launchAgentDefinition.mockResolvedValue(false);
        await quickForkAgent(model);
        expect(pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ type: "error", title: "Quick Fork failed" }),
        );
    });

    it("tells the person to open the fork from the picker when it is held for a folder a container agent can write, and drops the held ask", async () => {
        const held = { sharedFolder: { hostName: "X #2", overlaps: [], launch: {} } as unknown };
        const heldModel = { blockId: "source-block", launchAgentDefinition, ...held };
        launchAgentDefinition.mockResolvedValue(false);
        expect(await quickForkAgent(heldModel as never)).toBe(false);
        expect(heldModel.sharedFolder).toBeNull();
        const [notice] = pushNotification.mock.calls[0];
        expect(notice.message).toContain("A container agent can write the folder X #2 works in");
        expect(notice.message).toContain("agent picker");
    });

    it("does not push a failure notification when the launch succeeds", async () => {
        await quickForkAgent(model);
        expect(pushNotification).not.toHaveBeenCalled();
    });

    it("logs but does not throw when closeBlockInStack itself rejects on a failed launch", async () => {
        launchAgentDefinition.mockResolvedValue(false);
        closeBlockInStack.mockRejectedValue(new Error("boom"));
        expect(await quickForkAgent(model)).toBe(false);
    });

    it("returns false and pushes a notification if ForkAgentDefinitionCommand rejects", async () => {
        forkAgentDefinitionCommand.mockRejectedValue(new Error("boom"));
        expect(await quickForkAgent(model)).toBe(false);
        expect(launchAgentDefinition).not.toHaveBeenCalled();
        // No block was ever created at this point — nothing to clean up.
        expect(closeBlockInStack).not.toHaveBeenCalled();
        expect(deleteBlock).not.toHaveBeenCalled();
    });

    // Codex's third-round review of PR #2746: launchAgentDefinition's own
    // doc comment claims it never throws, but several of its awaited calls
    // (resolveEffectiveLaunchProvider, checkNodejsForProvider, ensureAuthDir)
    // run unguarded before its own internal try/catches — so it CAN reject,
    // not just resolve to false, and by then the block has already been
    // pushed onto the stack.
    it("pops the new block back out of the stack when launchAgentDefinition itself REJECTS (not just resolves false)", async () => {
        launchAgentDefinition.mockRejectedValue(new Error("boom"));
        expect(await quickForkAgent(model)).toBe(false);
        expect(closeBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "new-block-1");
        expect(pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ type: "error", title: "Quick Fork failed" }),
        );
    });

    it("deletes the orphaned block directly (not closeBlockInStack) if the source pane is ALSO gone when launchAgentDefinition rejects", async () => {
        launchAgentDefinition.mockRejectedValue(new Error("boom"));
        getNodeByBlockId
            .mockReturnValueOnce({ id: "node-1", data: { blockStack: ["source-block"] } }) // initial check
            .mockReturnValueOnce(undefined); // catch-block cleanup lookup
        expect(await quickForkAgent(model)).toBe(false);
        expect(closeBlockInStack).not.toHaveBeenCalled();
        expect(deleteBlock).toHaveBeenCalledWith("new-block-1");
    });

    it("returns false without launching if the pane closed while the RPCs were in flight", async () => {
        // openBlockInStack has already deleted the new block in this case.
        openBlockInStack.mockResolvedValue(null);
        expect(await quickForkAgent(model)).toBe(false);
        expect(launchAgentDefinition).not.toHaveBeenCalled();
        expect(closeBlockInStack).not.toHaveBeenCalled();
        expect(deleteBlock).not.toHaveBeenCalled();
    });

    // Spec §5 (revised 2026-08-22): always inherit the source's own bound
    // account — there's no separate "unbound" variant to opt out into,
    // since binding never copies the underlying credential anyway (it's
    // shared by account_id regardless of which agent links to it).
    describe("identity inheritance", () => {
        it("resolves the source definition's bound account for the fork's own provider and passes it as accountId, unconditionally", async () => {
            listAgentIdentitiesCommand.mockResolvedValue([{ account_id: "acct-1", provider: "claude" }]);
            await quickForkAgent(model);
            expect(listAgentIdentitiesCommand).toHaveBeenCalledWith(
                expect.anything(),
                { agent_id: "source-def" },
            );
            const overrides = launchAgentDefinition.mock.calls[0][1];
            expect(overrides.accountId).toBe("acct-1");
        });

        it("filters to the link matching the fork's own effective provider, ignoring other-provider links", async () => {
            listAgentIdentitiesCommand.mockResolvedValue([
                { account_id: "github-acct", provider: "github" },
                { account_id: "claude-acct", provider: "claude" },
            ]);
            await quickForkAgent(model);
            const overrides = launchAgentDefinition.mock.calls[0][1];
            expect(overrides.accountId).toBe("claude-acct");
        });

        it("picks the LAST canonical-equivalent row when both a canonical and legacy-alias row exist, not the first", async () => {
            listAgentIdentitiesCommand.mockResolvedValue([
                { account_id: "acct-alias", provider: "claude-code" },
                { account_id: "acct-canonical", provider: "claude" },
            ]);
            await quickForkAgent(model);
            const overrides = launchAgentDefinition.mock.calls[0][1];
            expect(overrides.accountId).toBe("acct-canonical");
        });

        // Codex's review of PR #2756: silently proceeding unbound on a
        // lookup failure would let launchAgentDefinition report success
        // while the backend's OAuth layer-3 spawn gate blocks the new
        // agent's actual first turn (no resolved binding at all) --
        // contradicting quick-fork's own "always inherits identity"
        // promise. Aborts the whole fork instead, same cleanup +
        // notification path as any other mid-flight failure.
        it("aborts the fork (cleans up the pushed block, notifies) when ListAgentIdentitiesCommand rejects, rather than proceeding unbound", async () => {
            listAgentIdentitiesCommand.mockRejectedValue(new Error("boom"));
            const result = await quickForkAgent(model);
            expect(result).toBe(false);
            expect(launchAgentDefinition).not.toHaveBeenCalled();
            // No block was ever created at this point — nothing to clean up.
            expect(closeBlockInStack).not.toHaveBeenCalled();
            expect(deleteBlock).not.toHaveBeenCalled();
            expect(pushNotification).toHaveBeenCalledWith(
                expect.objectContaining({ type: "error", title: "Quick Fork failed" }),
            );
        });

        it("falls back to empty when the source has no linked identity at all", async () => {
            listAgentIdentitiesCommand.mockResolvedValue([]);
            await quickForkAgent(model);
            const overrides = launchAgentDefinition.mock.calls[0][1];
            expect(overrides.accountId).toBe("");
        });
    });

    describe("non-Claude fallback meta flag", () => {
        it("sets the fallback meta flag when the forked provider doesn't support --fork-session and there was a session to lose", async () => {
            resolveEffectiveLaunchProvider.mockResolvedValue("codex");
            await quickForkAgent(model);
            expect(setMetaCommand).toHaveBeenCalledWith(
                expect.anything(),
                { oref: "block:new-block-1", meta: { "quickfork:noHistoryFallback": true } },
            );
        });

        it("does not set the flag when the forked provider is claude", async () => {
            resolveEffectiveLaunchProvider.mockResolvedValue("claude");
            await quickForkAgent(model);
            expect(setMetaCommand).not.toHaveBeenCalled();
        });

        it("does not set the flag when there was no parent session to lose in the first place", async () => {
            getObjectValue.mockReturnValue({ meta: { view: "agent", agentId: "source-def" } });
            resolveEffectiveLaunchProvider.mockResolvedValue("codex");
            await quickForkAgent(model);
            expect(setMetaCommand).not.toHaveBeenCalled();
        });

        it("does not set the flag when launchAgentDefinition itself reports failure", async () => {
            resolveEffectiveLaunchProvider.mockResolvedValue("codex");
            launchAgentDefinition.mockResolvedValue(false);
            await quickForkAgent(model);
            expect(setMetaCommand).not.toHaveBeenCalled();
        });

        it("logs but does not throw when SetMetaCommand itself rejects", async () => {
            resolveEffectiveLaunchProvider.mockResolvedValue("codex");
            setMetaCommand.mockRejectedValue(new Error("boom"));
            const result = await quickForkAgent(model);
            expect(result).toBe(true);
        });
    });
});
