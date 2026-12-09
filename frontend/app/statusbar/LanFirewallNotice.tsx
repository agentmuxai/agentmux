// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What Windows Firewall does to other computers reaching this one, where the person turns pairing on (Settings >
// Paired mobile devices, and the host popover that holds Pair a mobile device), with the one button that fixes it: AgentMux asks
// Windows for permission once, through the helper in its install folder
// (docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.2 and 4.3). srv takes `lan:firewall:setup` from the AgentMux window
// only, and nothing starts it but this click: a "no" to Windows' prompt is not asked again by itself.
// reactive-coverage: the verdict is `lanFirewallAtom`, which `laninstances:firewall` keeps current; the button's answer
// is read once, when the call returns.

import { createEffect, createSignal, Show, type JSX } from "solid-js";
import { Button, Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { lanFirewallAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { firewallMessage, type FirewallSurface } from "./lan-indicator";

/** The verdicts a click can fix: a rule that is missing, or a Block rule. A Public network and an administrator's policy
 *  are not the setup's to change (spec 4.3, 4.4). */
export function setupCanFix(status: string | null | undefined): boolean {
    return status === "needs-setup" || status === "blocked";
}

/** What to tell the person when the call itself failed (not when the helper said how it went). */
function failure(e: unknown): string {
    return t("lan.firewall.failed", { error: e instanceof Error ? e.message : String(e) });
}

/** The click's state: whether Windows' prompt is open, and how the last setup ended. */
export function createLanFirewallSetup(status?: () => string | null | undefined) {
    const [busy, setBusy] = createSignal(false);
    const [answer, setAnswer] = createSignal<string | null>(null);
    let watchdog: ReturnType<typeof setTimeout> | undefined;
    // One click's identity: an answer for a click the watchdog or the ok effect already ended must not
    // overwrite a later click's answer, and its finally must not clear that click's busy state.
    let click = 0;
    // Longer than the call's own 330 s, so a legitimately open Windows prompt is not cut off, but
    // finite: a transport that never settles must not leave the button spinning forever.
    const STOP_AFTER_MS = 6 * 60 * 1000;
    const stop = () => {
        if (watchdog !== undefined) clearTimeout(watchdog);
        watchdog = undefined;
        setBusy(false);
    };
    const settle = (id: number, text: string) => {
        if (id !== click) return;
        stop();
        setAnswer(text);
    };
    const end = (id: number, text: string) => {
        if (id !== click) return;
        click += 1;
        stop();
        setAnswer(text);
    };
    const run = () => {
        if (busy()) return;
        const id = ++click;
        setBusy(true);
        setAnswer(null);
        watchdog = setTimeout(() => end(id, t("lan.firewall.noAnswer")), STOP_AFTER_MS);
        RpcApi.LanFirewallSetupCommand(TabRpcClient, {}).then(
            (r) => settle(id, r.message),
            (e) => settle(id, failure(e)),
        );
    };
    // The watcher can prove LAN works while the helper is still open (another window ran it, or the
    // person answered Windows late): the click ends on the outcome, it does not keep spinning.
    createEffect(() => {
        if (status?.() === "ok" && busy()) {
            end(click, t("lan.firewall.on"));
        }
    });
    return { busy, answer, run };
}
export type LanFirewallSetup = ReturnType<typeof createLanFirewallSetup>;

/** The button, shown only for a verdict the setup can fix. */
export function LanFirewallSetupButton(props: { status: string | null | undefined; setup: LanFirewallSetup }): JSX.Element {
    return (
        <Show when={setupCanFix(props.status)}>
            <Button density="compact" busy={props.setup.busy()} onClick={props.setup.run} data-testid="lan-firewall-setup">
                {t("lan.firewall.setup")}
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

/** The whole verdict as a box, for Settings > Paired devices, where the Set up button sits beside it: the sentence must not
 *  send the person to a menu this surface does not have (Vmer's look check of #9240, task #49398). */
export function LanFirewallNotice(props: { surface?: FirewallSurface }): JSX.Element {
    const status = () => lanFirewallAtom()?.status;
    const setup = createLanFirewallSetup(status);
    // Settings is what this box is for; the popover has its own row (`host-popover-parts.tsx`).
    const notice = () => firewallMessage(status(), props.surface ?? "settings");
    return (
        <Show when={notice()}>
            {(message) => (
                <Notice tone="warning" class="lan-firewall-notice" actions={<LanFirewallSetupButton status={status()} setup={setup} />}>
                    <div data-testid="lan-firewall-notice">{message()}</div>
                    <Show when={setupCanFix(status()) && !setup.answer()}>
                        <div>{t("lan.firewall.willAsk")}</div>
                    </Show>
                    <div>
                        <LanFirewallSetupAnswer setup={setup} />
                    </div>
                </Notice>
            )}
        </Show>
    );
}
