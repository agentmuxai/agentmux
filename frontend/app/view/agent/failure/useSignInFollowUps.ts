// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a pane owes the person once a sign-in is over that its own sign-in row did not see to. */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import type { SignInState } from "@/app/store/agent-sign-in";
import type { Accessor } from "solid-js";
import type { UseAgentControllerStatus } from "../hooks/useAgentControllerStatus";
import { useKeptSendReturn } from "./useKeptSendReturn";
import { useSignInDoneElsewhere } from "./useSignInDoneElsewhere";

export function useSignInFollowUps(opts: {
    blockId: string;
    paneModel: AgentPaneModel;
    loginStatus: Accessor<SignInState>;
    status: Pick<UseAgentControllerStatus, "loginWaiting" | "signInPending" | "endSignInDoneElsewhere">;
    declareAuthHealthy: (provesAuth?: boolean) => void;
}): void {
    const { blockId, paneModel, status } = opts;
    // A refused message whose sign-in row went away with no Retry or Dismiss.
    useKeptSendReturn({ blockId, loginWaiting: status.loginWaiting, paneModel });
    // Signed in from outside while this pane's own sign-in was pending.
    useSignInDoneElsewhere({
        blockId,
        paneModel,
        signedOut: () => opts.loginStatus() === "unauthenticated",
        signInPending: status.signInPending,
        onSignedIn: () => {
            status.endSignInDoneElsewhere();
            opts.declareAuthHealthy(true);
        },
    });
}
