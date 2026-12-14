// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Pair" in the status bar's network panel: the two kinds of pairing, side by side, so nobody takes one for the other.
 *
 * - **Pair a computer**: another computer running AgentMux. A six-digit code is checked on both, then each person says whose it is.
 * - **Pair a mobile device**: a phone or tablet with the AgentMux app. It scans a QR code and can watch this computer's agents, read-only.
 *
 * Each opens below with a line saying which kind it is and a link to the other. The pairing itself is unchanged: the computer flow is
 * lan-pairing (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 4), the mobile one is the viewer pairing (PairDevicePanel).
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createActor } from "@/app/lan-pairing/lan-pairing-actor";
import { AskRows, askableNow } from "@/app/lan-pairing/lan-pairing-ask";
import { pairKind, setPairKind, type PairKind } from "@/app/lan-pairing/pair-choice";
import type { Accessor, JSX } from "solid-js";
import { onCleanup, Show } from "solid-js";
import type { LanInstance } from "@/types/rpc/LanInstance";
import type { PairingState } from "@/app/lan-pairing/lan-pairing-state";
import { PairDevicePanel } from "./PairDevicePanel";

export type PairChooserProps = {
    /** The pairing state; absent where this window cannot pair computers (a browser tab that is not signed in). */
    pairing?: PairingState;
    lanInstances: Accessor<readonly LanInstance[]>;
    /** This computer's own facts are known, so a mobile device can pair with it. */
    canPairMobile: Accessor<boolean>;
    lanDiscoveryEnabled: Accessor<boolean>;
};

/** A link-style line that opens the other kind. The one that leads to pairing a computer is in the accent colour, like the entry itself. */
function OtherKind(props: { kind: PairKind; label: string }): JSX.Element {
    return (
        <Button variant="link" density="compact" tone={props.kind === "computer" ? "accent" : undefined} data-testid={`pair-other-${props.kind}`} onClick={() => setPairKind(props.kind)}>
            {props.label}
        </Button>
    );
}

function ComputerFlow(props: { pairing: PairingState; peers: Accessor<readonly LanInstance[]> }): JSX.Element {
    const actor = createActor(props.pairing);
    return (
        <div class="status-bar-pair-flow" data-testid="pair-flow-computer">
            <div class="status-bar-pair-note">{t("pairChoice.computerFirst")}</div>
            <AskRows state={props.pairing} actor={actor} peers={props.peers} onAsked={() => setPairKind(null)} />
            <Show when={actor.error()}>
                <div class="status-bar-pair-note status-bar-pair-note--warn" role="alert" data-testid="pair-flow-error">{actor.error()}</div>
            </Show>
            <Show when={props.pairing.loaded() && props.pairing.error()}>
                <div class="status-bar-pair-note status-bar-pair-note--warn" role="alert">{t("pairChoice.computerUnavailable")}</div>
            </Show>
        </div>
    );
}

export function PairChooser(props: PairChooserProps): JSX.Element {
    // A closed panel opens on the choice again, not on the kind the person last had open.
    onCleanup(() => setPairKind(null));
    const toggle = (kind: PairKind) => setPairKind(pairKind() === kind ? null : kind);
    // Pairing a computer is what the person came to do, and nothing else in the panel asks for it: its entry is always in the accent colour
    // (the operator's words: it was not clear at first; the colour gets the person's attention). The count says when one is waiting.
    const waiting = () => askableNow(props.pairing, props.lanInstances).length;
    return (
        <Show when={props.pairing || props.canPairMobile()}>
            <section class="status-bar-pair-choice" aria-label={t("pairChoice.aria")} data-testid="pair-choice">
                <div class="status-bar-pair-choice-heading">{t("pairChoice.heading")}</div>
                <Show when={props.pairing}>
                    {(pairing) => (
                        <div class="status-bar-pair-choice-option">
                            <div class="status-bar-pair-choice-head">
                                <Button
                                    icon="laptop"
                                    tone="accent"
                                    pressed={pairKind() === "computer"}
                                    data-testid="pair-choice-computer"
                                    data-waiting={waiting() > 0 ? "" : undefined}
                                    onClick={() => toggle("computer")}
                                >
                                    {t("pairChoice.computer")}
                                </Button>
                                {/* The count is its own text beside the button, so the button never outgrows the panel and the two wrap apart. */}
                                <Show when={waiting() > 0}>
                                    <span class="status-bar-pair-count" data-testid="pair-choice-count">{t("pairChoice.computerWaiting", { count: waiting() })}</span>
                                </Show>
                            </div>
                            <div class="status-bar-pair-note">{t("pairChoice.computerLine")}</div>
                            <Show when={pairKind() === "computer"}>
                                <ComputerFlow pairing={pairing()} peers={props.lanInstances} />
                                <Show when={props.canPairMobile()}>
                                    <OtherKind kind="mobile" label={t("pairChoice.toMobile")} />
                                </Show>
                            </Show>
                        </div>
                    )}
                </Show>
                <Show when={props.canPairMobile()}>
                    <div class="status-bar-pair-choice-option">
                        <Button icon="mobile-screen" pressed={pairKind() === "mobile"} data-testid="pair-choice-mobile" onClick={() => toggle("mobile")}>
                            {t("pairChoice.mobile")}
                        </Button>
                        <div class="status-bar-pair-note">{t("pairChoice.mobileLine")}</div>
                        <Show when={pairKind() === "mobile"}>
                            <div class="status-bar-pair-note">{t("pairChoice.mobileFirst")}</div>
                            <PairDevicePanel lanDiscoveryEnabled={props.lanDiscoveryEnabled} />
                            <Show when={props.pairing}>
                                <OtherKind kind="computer" label={t("pairChoice.toComputer")} />
                            </Show>
                        </Show>
                    </div>
                </Show>
            </section>
        </Show>
    );
}
