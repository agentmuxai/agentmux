// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { lanDiscoverabilityAtom, lanFirewallAtom } from "@/store/global";
import { resolveLanIndicator, type LanIndicator } from "./lan-indicator";

/**
 * The LAN diamond's state from the live atoms. Glyph + label + state come from one place (`lan-indicator.ts`), so the
 * tooltip a user reads can never disagree with the glyph they see. Reactive: call it inside a tracking scope.
 */
export function currentLanIndicator(enabled: boolean, peerCount: number, error: string | null): LanIndicator {
    return resolveLanIndicator({
        enabled,
        peerCount,
        error,
        discoverability: lanDiscoverabilityAtom()?.state,
        firewall: lanFirewallAtom()?.status,
    });
}
