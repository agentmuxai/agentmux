// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What Windows Firewall does to other computers reaching this one, where the person turns pairing on (Settings >
// Paired devices, and the host popover that holds Pair a device), with the one button that fixes it: AgentMux asks
// Windows for permission once, through the helper in its install folder
// (docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.2 and 4.3). srv takes `lan:firewall:setup` from the AgentMux window
// only, and nothing starts it but this click: a "no" to Windows' prompt is not asked again by itself.
// reactive-coverage: the verdict is `lanFirewallAtom`, which `laninstances:firewall` keeps current; the button's answer
// is read once, when the call returns.

import { createSignal, Show, type JSX } from "solid-js";
import { Button, Notice } from "@/app/element/ui";
import { lanFirewallAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { firewallMessage } from "./lan-indicator";

/** The verdicts a click can fix: a rule that is missing, or a Block rule. A Public network and an administrator's policy
 *  are not the setup's to change (spec 4.3, 4.4). */
export function setupCanFix(status: string | null | undefined): boolean {
    return status === "needs-setup" || status === "blocked";
}

/** What to tell the person when the call itself failed (not when the helper said how it went). */
function failure(e: unknown): string {
    return `The setup could not be started: ${e instanceof Error ? e.message : String(e)}`;
}

/** The click's state: whether Windows' prompt is open, and how the last setup ended. */
export function createLanFirewallSetup() {
    const [busy, setBusy] = createSignal(false);
    const [answer, setAnswer] = createSignal<string | null>(null);
    const run = () => {
        if (busy()) return;
        setBusy(true);
        setAnswer(null);
        RpcApi.LanFirewallSetupCommand(TabRpcClient, {})
            .then(
                (r) => setAnswer(r.message),
                (e) => setAnswer(failure(e)),
            )
            .finally(() => setBusy(false));
    };
    return { busy, answer, run };
}
export type LanFirewallSetup = ReturnType<typeof createLanFirewallSetup>;

/** The button, shown only for a verdict the setup can fix. */
export function LanFirewallSetupButton(props: { status: string | null | undefined; setup: LanFirewallSetup }): JSX.Element {
    return (
        <Show when={setupCanFix(props.status)}>
            <Button density="compact" busy={props.setup.busy()} onClick={props.setup.run} data-testid="lan-firewall-setup">
                Set up
            </Button>
        </Show>
    );
}

/** What the last setup said, in place of the sentence that announced it. */
export function LanFirewallSetupAnswer(props: { setup: LanFirewallSetup }): JSX.Element {
    return (
        <Show when={props.setup.answer()}>
            <span data-testid="lan-firewall-answer">{props.setup.answer()}</span>
        </Show>
    );
}

/** The whole verdict as a box, for Settings > Paired devices. */
export function LanFirewallNotice(): JSX.Element {
    const status = () => lanFirewallAtom()?.status;
    const setup = createLanFirewallSetup();
    return (
        <Show when={firewallMessage(status())}>
            {(message) => (
                <Notice tone="warning" class="lan-firewall-notice" actions={<LanFirewallSetupButton status={status()} setup={setup} />}>
                    <div data-testid="lan-firewall-notice">{message()}</div>
                    <Show when={setupCanFix(status()) && !setup.answer()}>
                        <div>
                            AgentMux will ask Windows for permission to accept connections from other devices on your
                            private network.
                        </div>
                    </Show>
                    <div>
                        <LanFirewallSetupAnswer setup={setup} />
                    </div>
                </Notice>
            )}
        </Show>
    );
}
