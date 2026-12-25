// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host popover's AgentMux Away block (HostPopover.tsx): the switch "Allow AgentMux Away" (off until the person turns it
 * on), "Pair a browser" and the browsers paired from this computer, each with Disconnect. A browser is paired only by the
 * person here: nothing is offered while the switch is off.
 */

import { settingsAtom } from "@/store/global";
import { Button, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createEffect, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";
import type { AwayPairingInfo } from "@/types/rpc/AwayPairingInfo";
import { AWAY_SETTING, countdownText, createAwayPanel, setAwayAllowed, SETTLE_MS, type AwayPanel } from "./host-popover-away-state";

/** Whether the person turned AgentMux Away on. Absent means off. */
const awayAllowed = (): boolean => settingsAtom()?.[AWAY_SETTING] === true;

const when = (ms: number): string => new Date(ms).toLocaleString();

/** A larger target for the two buttons that decide a pairing (they were 15 px tall). */
const HIT = { "min-height": "24px", padding: "4px 8px" } as const;

/** The check code's six groups as two halves of three, to be shown together on one line or broken between the halves. */
const halves = (code: string): [string, string] => {
    const groups = code.split(" ");
    return [groups.slice(0, 3).join(" "), groups.slice(3).join(" ")];
};

/**
 * An unconfirmed pairing: the check code in six groups, to be compared with the browser's, and "It matches" to confirm. A panel in
 * the popover, not a modal. Until the person confirms, the browser is not let in.
 */
function CheckPanel(props: { pairing: AwayPairingInfo; away: AwayPanel }): JSX.Element {
    // "It matches" can be pressed once this code has been here, in this place, for `SETTLE_MS`.
    const [settled, setSettled] = createSignal(false);
    createEffect(
        on([() => props.pairing.check_code, props.away.places], () => {
            setSettled(false);
            const timer = setTimeout(() => setSettled(true), SETTLE_MS);
            onCleanup(() => clearTimeout(timer));
        }),
    );
    return (
        <div
            class="status-bar-popover-row"
            data-testid="away-check"
            style={{ "flex-direction": "column", "align-items": "flex-start", "padding-left": "12px", "padding-top": "4px", "padding-bottom": "8px" }}
        >
            <Show
                when={props.pairing.check_code}
                fallback={<span style={{ "font-size": "0.85em" }}>{t("statusBar.hostPanel.awayWaiting")}</span>}
            >
                {(code) => (
                    <>
                        <span style={{ "font-size": "0.85em" }}>{t("statusBar.hostPanel.awayCheckHelp")}</span>
                        <span class="status-bar-popover-mono" data-testid="away-check-code" style={{ "font-size": "1.1em", "letter-spacing": "0.08em" }}>
                            {/* Three groups and three: a narrow popover breaks between the halves, never leaving the sixth group alone. */}
                            <span style={{ "white-space": "nowrap" }}>{halves(code())[0]}</span> <span style={{ "white-space": "nowrap" }}>{halves(code())[1]}</span>
                        </span>
                        <span data-testid="away-unconfirmed" style={{ "font-size": "0.85em" }}>
                            {t("statusBar.hostPanel.awayUnconfirmed")}
                        </span>
                        <span data-testid="away-no-match-help" style={{ "font-size": "0.85em" }}>
                            {t("statusBar.hostPanel.awayNoMatchHelp")}
                        </span>
                        {/* They wrap rather than scroll sideways when the popover is too narrow for both (about 245 px). */}
                        <div data-testid="away-check-buttons" style={{ display: "flex", "flex-wrap": "wrap", gap: "4px 12px" }}>
                            <Button variant="link" data-testid="away-matches" style={HIT} disabled={!settled()} onClick={() => props.away.confirm(props.pairing.pairing_id, code())}>
                                {t("statusBar.hostPanel.awayMatches")}
                            </Button>
                            <Button variant="link" data-testid="away-no-match" style={HIT} onClick={() => props.away.noMatch(props.pairing.pairing_id)}>
                                {t("statusBar.hostPanel.awayNoMatch")}
                            </Button>
                        </div>
                    </>
                )}
            </Show>
        </div>
    );
}

/**
 * One paired browser: Disconnect, always (also with the setting off), and under it what there is to do: compare the check code,
 * pair again when this pairing can't finish, or let a browser the person stopped watch again. A pairing stopped for safety says
 * so, and stays until the person has dismissed it.
 */
function PairedRow(props: { pairing: AwayPairingInfo; away: AwayPanel }): JSX.Element {
    // What the row says when it is pressed: only a row that says it was stopped for safety is dismissed.
    const end = () => {
        const { pairing_id: id, stopped_for_safety: stopped } = props.pairing;
        return stopped ? props.away.dismiss(id) : props.away.disconnect(id);
    };
    const open = () => awayAllowed() && !props.pairing.ended_here && !props.pairing.stopped_for_safety;
    const label = () => {
        if (props.pairing.stopped_for_safety) return "statusBar.hostPanel.awayStoppedForSafety";
        return props.pairing.ended_here ? "statusBar.hostPanel.awayEnding" : "statusBar.hostPanel.awayPairedAt";
    };
    return (
        <div class="status-bar-away-browser">
            <div class="status-bar-popover-row status-bar-away-wraps" data-testid="away-paired" style={{ "flex-wrap": "wrap" }}>
                <span>{t(label(), { when: when(props.pairing.created_ms) })}</span>
                <Button
                    variant="link"
                    data-testid="away-disconnect"
                    style={{ "margin-left": "auto" }}
                    onClick={() => end()}
                >
                    {t(props.pairing.revoked ? "statusBar.hostPanel.awayDismiss" : "statusBar.hostPanel.awayDisconnect")}
                </Button>
            </div>
            <Show when={open() && props.pairing.stopped_device}>
                {(device) => (
                    <div class="status-bar-popover-row status-bar-away-wraps" data-testid="away-stopped" style={{ "padding-left": "12px", "flex-wrap": "wrap" }}>
                        <span style={{ "font-size": "0.85em" }}>{t("statusBar.hostPanel.awayStopped")}</span>
                        <Button
                            variant="link"
                            data-testid="away-allow-viewing"
                            style={{ ...HIT, "margin-left": "auto", "padding-right": "0" }}
                            onClick={() => props.away.allowViewing(device())}
                        >
                            {t("statusBar.hostPanel.awayAllowViewing")}
                        </Button>
                    </div>
                )}
            </Show>
            <Show when={open() && !props.pairing.confirmed && !props.pairing.revoked}>
                <Show
                    when={!props.pairing.pair_again}
                    fallback={
                        <div class="status-bar-popover-row" data-testid="away-pair-again" style={{ "padding-left": "12px" }}>
                            <span style={{ "font-size": "0.85em" }}>{t("statusBar.hostPanel.awayPairAgain")}</span>
                        </div>
                    }
                >
                    <CheckPanel pairing={props.pairing} away={props.away} />
                </Show>
            </Show>
        </div>
    );
}

export function AwayRows(): JSX.Element {
    const away = createAwayPanel(awayAllowed);
    // The switch's own failure shows under it, apart from a pairing's.
    const [switchError, setSwitchError] = createSignal<string | null>(null);

    // Reads the list on open and whenever the switch changes; turned off, the code and the polling end.
    createEffect(
        on(awayAllowed, (allowed) => {
            if (!allowed) away.turnedOff();
            void away.refresh();
        }),
    );

    const toggle = async (next: boolean) => {
        setSwitchError(null);
        setSwitchError(await setAwayAllowed(next));
    };

    // Every control here is the person's consent (allow, pair, compare the code, watch again), so an agent's UI tool is refused.
    return (
        <div data-operator-only style={{ display: "contents" }}>
            <div class="status-bar-popover-row" data-testid="away-allow">
                <span class="status-bar-popover-label">{t("statusBar.hostPanel.away")}</span>
                <span class="status-bar-toggle" data-tip={t("statusBar.hostPanel.awayTip")} style={{ "margin-left": "auto" }}>
                    <Switch
                        density="compact"
                        ariaLabel={t("statusBar.hostPanel.away")}
                        checked={awayAllowed()}
                        onChange={(on) => void toggle(on)}
                    />
                </span>
            </div>
            <Show when={switchError()}>
                <div
                    class="status-bar-popover-row"
                    data-testid="away-switch-error"
                    style={{ "padding-left": "12px", "font-size": "0.85em", color: "var(--warning-text-color)" }}
                >
                    <span>⚠ {switchError()}</span>
                </div>
            </Show>
            <Show when={awayAllowed()}>
                <div class="status-bar-popover-row" data-testid="away-pair-row" style={{ "justify-content": "flex-end" }}>
                    <Button variant="link" data-testid="away-pair" disabled={away.busy()} onClick={() => away.pair()}>
                        {t("statusBar.hostPanel.awayPair")}
                    </Button>
                </div>
                <Show when={away.code()}>
                    {(shown) => (
                        <div class="status-bar-popover-row" data-testid="away-code" style={{ "flex-direction": "column", "align-items": "flex-start" }}>
                            <span style={{ "font-size": "0.85em" }}>{t("statusBar.hostPanel.awayCodeHelp")}</span>
                            <span class="status-bar-popover-mono" style={{ "font-size": "1.4em", "letter-spacing": "0.12em" }}>
                                {shown().code}
                            </span>
                            <span class="status-bar-popover-label" style={{ "font-size": "0.85em" }}>
                                {t("statusBar.hostPanel.awayCodeNote", { left: countdownText(away.left()) })}
                            </span>
                        </div>
                    )}
                </Show>
            </Show>
            <Show when={away.error()}>
                <div
                    class="status-bar-popover-row"
                    data-testid="away-error"
                    style={{ "padding-left": "12px", "font-size": "0.85em", color: "var(--warning-text-color)" }}
                >
                    <span>⚠ {away.error()}</span>
                </div>
            </Show>
            <Show when={away.listError()}>
                {(reason) => (
                    <div
                        class="status-bar-popover-row"
                        data-testid="away-list-error"
                        style={{ "padding-left": "12px", "font-size": "0.85em", color: "var(--warning-text-color)" }}
                    >
                        <span>⚠ {t("statusBar.hostPanel.awayListUnread", { reason: reason() })}</span>
                    </div>
                )}
            </Show>
            <Show when={away.pairings().length > 0}>
                <div class="status-bar-popover-row" data-testid="away-paired-title" style={{ "padding-top": "8px" }}>
                    <span class="status-bar-popover-label">{t("statusBar.hostPanel.awayPaired")}</span>
                </div>
                <For each={away.pairings()}>{(pairing) => <PairedRow pairing={pairing} away={away} />}</For>
            </Show>
        </div>
    );
}
