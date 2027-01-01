// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One connector's card in Connectors' list (docs/specs/SPEC_CONNECTORS_ONE_LIST_2026_11_19.md §4.2): an icon, the
// name, one line, and one control. A card that is not connected says what the connector is for and has Connect, which a
// click anywhere on the card does too; a connected one says its state in words and opens its details when clicked. Connect stays on a connected card, to add
// another account, except AgentMux Cloud's, which has one sign-in (§4.10). The control is a square at the card's right
// edge, an icon with its name as the accessible name and the tooltip; a connected card's chevron sits just left of it.
// The disclosure and the control are separate buttons, never nested (§4.7). The layout follows the card's own width (connector-card.scss), not the window's.

import { Show, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, StatusDot, type StatusTone } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { ProviderLogo } from "@/element/ProviderLogo";
import type { ConnectorEntry, StateParts } from "./connector-entries";
import "./connector-card.scss";

interface ConnectorCardProps {
    entry: ConnectorEntry;
    /** Its details (or, before it is connected, its Connect section) are showing. */
    open: boolean;
    /** It has just connected: it shows "Connected" in place for a moment (§4.9). */
    flash?: boolean;
    /** Its Connect section is showing (a connected card's, to add another account). */
    adding?: boolean;
    /** The id of the panel it opens, for `aria-controls`. */
    detailId: string;
    onToggle: () => void;
    onConnect: () => void;
    onReconnect: () => void;
}

/** What the card's control does, which a click anywhere on a card that is not connected does too. */
function press(props: ConnectorCardProps): void {
    if (props.entry.control === "reconnect") props.onReconnect();
    else if (props.entry.control === "connect") props.onConnect();
    // The system's own dialog. A call that fails opens the details, which say where the keyring stands.
    else if (props.entry.control === "unlock") void unlockMuxBusKeyring().catch(() => props.onToggle());
    else props.onToggle();
}

/** The click ends a drag that selected some of the card's words: reading them is not asking for anything. */
function selectedIn(card: Element): boolean {
    const selection = window.getSelection();
    return !!selection && !selection.isCollapsed && card.contains(selection.anchorNode);
}

function Control(props: ConnectorCardProps): JSX.Element {
    const e = () => props.entry;
    const label = () => {
        switch (e().control) {
            case "connect":
                return t("connectors.control.connect");
            case "howto":
                return t("connectors.control.howTo");
            case "unlock":
                return t("muxbusDelivery.unlock");
            default:
                return t("connectors.control.reconnect");
        }
    };
    const named = () => {
        switch (e().control) {
            case "connect":
                return e().connected
                    ? t("connectors.control.addNamed", { name: e().name })
                    : t("connectors.control.connectNamed", { name: e().name });
            case "howto":
                return t("connectors.control.howToNamed", { name: e().name });
            case "unlock":
                return t("muxbusDelivery.unlock");
            default:
                return t("connectors.control.reconnectNamed", { name: e().name });
        }
    };
    // What the square shows: the word does not fit in it at the chrome zoom range, so the name is its label and tooltip.
    const icon = () => {
        switch (e().control) {
            case "connect":
                return e().connected ? "plus" : "plug";
            case "howto":
                return "circle-question";
            case "unlock":
                return "lock-open";
            default:
                return "rotate-right";
        }
    };
    const chevron = () => (
        <span class="connector-card-chevron" aria-hidden="true" data-open={props.open ? "" : undefined} />
    );
    // What the button opens: a card's Connect section, or its details for the one that has no Connect section.
    const expanded = () => (e().control === "connect" && e().connected ? props.adding : props.open);
    return (
        <Show
            when={!props.flash}
            fallback={
                <span class="connector-card-flash" aria-hidden="true">
                    {t("connectors.flash.connected")}
                </span>
            }
        >
            <Show when={e().control !== "open"} fallback={chevron()}>
                <Show when={e().connected}>{chevron()}</Show>
                {/* The open details have the unlock themselves: one at a time. */}
                <Show when={e().control !== "unlock" || !props.open}>
                    <Button
                        class="connector-card-square"
                        density="comfortable"
                        tone={e().control === "howto" ? "neutral" : "accent"}
                        icon={icon()}
                        aria-label={named()}
                        aria-expanded={e().control === "reconnect" ? undefined : expanded() ? "true" : "false"}
                        aria-controls={e().control === "reconnect" ? undefined : props.detailId}
                        data-operator-only={
                            e().control === "unlock"
                                ? "Only the person at this computer unlocks the keyring."
                                : undefined
                        }
                        onClick={() => press(props)}
                        {...tip(label())}
                    />
                </Show>
            </Show>
        </Show>
    );
}

/**
 * A state in parts (connector-card.scss): the dot, what comes first and the address on one side, the service names on
 * the other. The " · " before the names is read but not drawn: the styles draw it, so none is left at a line's end.
 */
function Parts(props: { parts: StateParts; tone: StatusTone; label: string }): JSX.Element {
    const p = () => props.parts;
    return (
        <>
            <span class="connector-card-head" classList={{ "has-who": !!p().who }}>
                <StatusDot tone={props.tone} label={props.label} />
                <Show when={p().who} fallback={<span class="connector-card-lead">{p().lead}</span>}>
                    <span class="connector-card-lead">{p().lead} · </span>
                    <span class="connector-card-address" {...tip(p().who)}>
                        {p().who}
                    </span>
                </Show>
                <Show when={p().services}>
                    <span class="connector-card-sep"> · </span>
                </Show>
            </span>
            <Show when={p().services}>
                <span class="connector-card-services">{p().services}</span>
            </Show>
        </>
    );
}

export function ConnectorCard(props: ConnectorCardProps): JSX.Element {
    const e = () => props.entry;
    const text = (): JSX.Element => (
        <>
            <span class="connector-card-name">{e().name}</span>
            <span class="connector-card-line" classList={{ "has-parts": !!e().parts }} data-tone={e().connected ? e().tone : undefined}>
                <Show when={e().connected} fallback={e().line}>
                    <Show
                        when={e().parts}
                        fallback={
                            <>
                                <StatusDot tone={e().tone} label={e().state ?? ""} />
                                {e().state}
                            </>
                        }
                    >
                        {(parts) => <Parts parts={parts()} tone={e().tone} label={e().state ?? ""} />}
                    </Show>
                </Show>
            </span>
        </>
    );
    return (
        <div
            class="connector-card"
            classList={{
                "is-open": props.open,
                "is-flash": props.flash,
                "is-attention": e().connected && e().tone === "error",
                "is-connected": e().connected,
            }}
            data-connector={e().key}
            // The whole card is a target for a mouse: a connected one is its disclosure, any other does what its control
            // does. The keyboard and screen readers use the card's button, so there is no second tab stop.
            onClick={(ev) => {
                if ((ev.target as Element).closest("button")) return;
                if (e().connected) props.onToggle();
                else if (!selectedIn(ev.currentTarget)) press(props);
            }}
        >
            <span class="connector-card-icon" aria-hidden="true">
                <ProviderLogo provider={e().tile.id} size={20} />
            </span>
            <Show when={e().connected} fallback={<div class="connector-card-text">{text()}</div>}>
                <Button
                    variant="row"
                    class="connector-card-text connector-card-disclosure"
                    aria-expanded={props.open ? "true" : "false"}
                    aria-controls={props.detailId}
                    onClick={(ev) => {
                        ev.stopPropagation();
                        props.onToggle();
                    }}
                >
                    {text()}
                </Button>
            </Show>
            <span class="connector-card-control">
                <Control {...props} />
            </span>
            {/* Announced once, when the card connects; the visible flash is aria-hidden so it is not read twice. */}
            <Show when={props.flash}>
                <span class="connector-card-announce" role="status">
                    {t("connectors.flash.announce", { name: e().name })}
                </span>
            </Show>
        </div>
    );
}
