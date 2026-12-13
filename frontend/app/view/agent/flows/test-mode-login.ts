// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sign-in test mode (setting `browser:signintestmode`, off by default): an agent's Log in opens its sign-in page in an
 * AgentMux browser pane that agent owns, instead of the person's own browser, so a test can sign in with nobody present.
 *
 * Three parts, all off unless the setting is on and the login is for a named agent:
 *   - the page opens through srv (`auth.openpane`), which makes the pane as `Browser open` does for that agent;
 *   - a harness that has a code-entry sign-in is started in that mode, which prints a link and a code and needs no
 *     web address on this computer (Codex: `--device-auth`; Grok and Copilot already start that way);
 *   - the agent is the one whose pane the login runs in: `AGENTMUX_AGENT_ID` of the pane's launch environment.
 * A login with no agent (the Accounts view's Connect, a pane that never launched) opens as it always did.
 */

import { getSettingsKeyAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

export function signInTestMode(): boolean {
    return getSettingsKeyAtom("browser:signintestmode")() === true;
}

/** The agent a login runs for: the launch environment's `AGENTMUX_AGENT_ID`, when there is one. */
export function agentOfLogin(authEnv: Record<string, string>): string | undefined {
    const id = authEnv["AGENTMUX_AGENT_ID"]?.trim();
    return id ? id : undefined;
}

/** Harnesses whose login has a code-entry mode, and the argument that turns it on. */
const CODE_ENTRY_ARGS: Record<string, string> = {
    codex: "--device-auth",
};

/** `loginArgs` for a login in test mode: the harness's code-entry sign-in where it has one, unchanged otherwise. */
export function testModeLoginArgs(providerId: string, loginArgs: string[]): string[] {
    const extra = CODE_ENTRY_ARGS[providerId];
    return extra && !loginArgs.includes(extra) ? [...loginArgs, extra] : loginArgs;
}

/** Open `url` in the agent's own browser pane. Throws if srv will not (setting off, no pane): the caller opens it the usual way. */
export async function openInAgentPane(agentId: string, url: string): Promise<void> {
    await RpcApi.AuthOpenPaneCommand(TabRpcClient, { agentId, url });
}
