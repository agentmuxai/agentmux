// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Swarm does not host pairing: computers are paired in the status bar's network panel. This is the one line that points there, shown only
// where the window can pair and another computer is on the network (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 8).

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { setPairKind } from "@/app/lan-pairing/pair-choice";
import { pairingAvailable } from "@/app/lan-pairing/lan-pairing-state";
import { requestHostPopover } from "@/app/statusbar/host-popover-request";
import { lanInstancesAtom } from "@/app/store/global";
import { Show, type JSX } from "solid-js";

export function SwarmPairingLink(): JSX.Element {
    return (
        <Show when={pairingAvailable() && lanInstancesAtom().length > 0}>
            <div class="swarm-pairing-link" data-testid="swarm-pairing-link">
                <Button
                    variant="link"
                    tone="accent"
                    onClick={() => {
                        // The link says "Pair a computer": the panel opens on that.
                        setPairKind("computer");
                        requestHostPopover();
                    }}
                >
                    {t("swarm.pairingLink")}
                </Button>
            </div>
        </Show>
    );
}
