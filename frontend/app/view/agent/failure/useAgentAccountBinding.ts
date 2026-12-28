// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getBlockMetaKeyAtom } from "@/app/store/global";
import type { Accessor } from "solid-js";
import type { Account } from "@/app/view/identity/identity-model";
import type { PrepMeta } from "./prep-window";
import { agyRoute } from "../unavailable/cloud-project";
import type { RunIdentity } from "../components/run-identity";
import { useAccountBinding } from "./useAccountBinding";

/**
 * `useAccountBinding` for an agent pane: the agent it acts for, and the switch queued for it
 * (`agent:pending_account`) and the window the agent has to prepare for it (`agent:prep`), are read from the pane's block meta.
 */
export function useAgentAccountBinding(opts: {
    blockId: string;
    providerId: Accessor<string | undefined>;
    bindExistingAccount: (account: Account) => Promise<void>;
    /** The agent is signed out, and the action its chip menu's "Log in" runs. */
    signedOut?: Accessor<boolean>;
    onLogin?: () => void;
    /** The pane is working: "Sign in again" waits for the turn to end (see useAccountBinding). */
    busy?: Accessor<boolean>;
}) {
    const meta = (key: "agentId" | "agentName" | "agent:pending_account") => () =>
        getBlockMetaKeyAtom(opts.blockId, key)() as string | undefined;
    // Only an Antigravity launch notes one; a pane since moved to another harness must not show it.
    const runIdentity = (): RunIdentity | undefined =>
        opts.providerId() === "agy" ? (getBlockMetaKeyAtom(opts.blockId, "agent:run_identity")() ?? undefined) : undefined;
    const binding = useAccountBinding({
        blockId: opts.blockId,
        agentDefinitionId: meta("agentId"),
        providerId: opts.providerId,
        bindExistingAccount: opts.bindExistingAccount,
        runIdentity,
        pendingAccountId: meta("agent:pending_account"),
        prep: () => getBlockMetaKeyAtom(opts.blockId, "agent:prep")() as PrepMeta | undefined,
        agentName: meta("agentName"),
        signedOut: opts.signedOut,
        onLogin: opts.onLogin,
        busy: opts.busy,
        route: () => (opts.providerId() === "agy" ? agyRoute(getBlockMetaKeyAtom(opts.blockId, "cmd:env")()) : undefined),
    });
    return { ...binding, runIdentity };
}
