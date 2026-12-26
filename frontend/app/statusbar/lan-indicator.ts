// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which LAN indicator to show next to the hostname in the status bar.
 *
 * Three states, not two. The indicator used to render only when peers were
 * found (`lanCount() > 0`), which was correct per
 * `docs/specs/hostname-popover.md` — but until #3025 every instance discovered
 * ITSELF as a phantom peer, so the count was never 0 while discovery was on.
 * The glyph therefore behaved like an "enabled" lamp, and that is how it was
 * learned. #3025 removed the phantom, and a lone instance with discovery
 * genuinely enabled started rendering exactly like one with it switched off.
 * See docs/retro/retro-lan-diamond-vanished-after-self-peer-fix-2026-09-06.md.
 *
 * "Off", "on but nobody out there", and "on but the daemon failed to start"
 * are different facts the user acts on differently, so each gets its own
 * state here.
 *
 * Pure so the state table can be tested without mounting the status bar.
 */
import { t } from "@/app/i18n/i18n";

export type LanIndicatorState =
    | "peers"
    | "idle"
    | "error"
    | "undiscoverable"
    | "blocked"
    | "needs-setup"
    | "public-network"
    | "managed"
    | "unknown"
    | "off";

interface LanIndicatorInput {
    /** The `network:lan_discovery` setting. */
    enabled: boolean;
    /** `lanDiscoverabilityAtom().state` — whether OTHER machines can find this
     *  one. `"undiscoverable"` means the mDNS service never announced on any
     *  IPv4 address, so peers cannot see us even though we may see them (Area54,
     *  2026-10-01). It outranks "peers": hearing peers says nothing about being
     *  heard, which is the whole failure. */
    discoverability?: "healthy" | "degraded" | "undiscoverable" | "off" | null;
    /** `lanFirewallAtom().status` — what the OS firewall would do to a peer
     *  trying to reach this machine (Windows only for now; `null` elsewhere).
     *  Every problem verdict OUTRANKS peers. A peer count proves only that this
     *  process received discovery traffic; it does not prove other machines can
     *  connect to its listeners, and "hear but not heard" is the failure this
     *  indicator exists to expose (Codex P1 on #4151). The label keeps both
     *  facts ("2 peers heard, but ...") and the glyph stays filled while peers
     *  exist.
     *  The inferred verdicts can be wrong for rules we cannot read, which is why
     *  their wording says what is missing rather than that LAN is broken.
     *  See SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.3. */
    firewall?: "ok" | "needs-setup" | "blocked" | "public-network" | "managed" | "unknown" | "off" | null;
    /** Number of DISCOVERED peers — excludes this instance, post-#3025. */
    peerCount: number;
    /** `lanDiscoveryErrorAtom` — set when the mDNS daemon could not be
     *  started (the Windows firewall "Block" path is the common one). The
     *  setting stays enabled in that case, so without this the failure would
     *  render as the muted, documented-as-healthy idle state [codex P2]. */
    error?: string | null;
}

/** The firewall verdicts that are problems: all but `ok`, `off` (LAN off, or no network to judge) and no verdict. */
type FirewallProblem = "blocked" | "needs-setup" | "public-network" | "managed" | "unknown";

/** Where a firewall sentence is read. The popover has the Set up button as a row
 *  of its own menu, so its words may say "Open this menu"; Settings > Paired
 *  devices puts the button beside the sentence and has no menu, so pointing at
 *  one there sends the person looking for something that is not on screen
 *  (Vmer's look check of #9240, task #49398). */
export type FirewallSurface = "menu" | "settings";

/** Each problem in the parts every surface needs, so no two copies can disagree.
 *  `fact` is worded to read both after `prefix` on its own and after "6 peers
 *  heard, but ": the status-bar tooltip carries the peer count and the verdict
 *  in one sentence, and "6 on LAN. Not on the LAN: ..." contradicted itself. */
const FIREWALL_TEXT: Record<FirewallProblem, { prefix: string; fact: string; action?: string }> = {
    // Two different causes reach this state: a Block rule that matches AgentMux, or
    // the profile's "Block all incoming connections" setting (no rule involved, so
    // "delete the rule" would be the wrong fix). The sentence names both.
    blocked: {
        get prefix() { return t("lanIndicator.prefix.lan"); },
        get fact() { return t("lanIndicator.blocked"); },
    },
    "needs-setup": {
        get prefix() { return t("lanIndicator.prefix.notOnLan"); },
        get fact() { return t("lanIndicator.needsSetup"); },
        get action() { return t("lanIndicator.needsSetupAction"); },
    },
    "public-network": {
        get prefix() { return t("lanIndicator.prefix.lan"); },
        get fact() { return t("lanIndicator.publicNetwork"); },
    },
    managed: {
        get prefix() { return t("lanIndicator.prefix.lan"); },
        get fact() { return t("lanIndicator.managed"); },
    },
    // The check could not prove that anything is let in (an unreadable rule, a rule that may block), so srv binds no
    // LAN listener: a real stop, not "still searching".
    unknown: {
        get prefix() { return t("lanIndicator.prefix.lan"); },
        get fact() { return t("lanIndicator.unknownRules"); },
    },
};

function messageFor(problem: FirewallProblem, surface: FirewallSurface): string {
    const { prefix, fact, action } = FIREWALL_TEXT[problem];
    return surface === "menu" && action ? `${prefix} ${fact} ${action}` : `${prefix} ${fact}`;
}

/** The whole sentence per problem, as the popover's row and a lone status-bar
 *  indicator show it (where there is no peer count to lead with). */
export const FIREWALL_MESSAGES: Record<FirewallProblem, string> = {
    get blocked() { return messageFor("blocked", "menu"); },
    get "needs-setup"() { return messageFor("needs-setup", "menu"); },
    get "public-network"() { return messageFor("public-network", "menu"); },
    get managed() { return messageFor("managed", "menu"); },
    get unknown() { return messageFor("unknown", "menu"); },
};

/** The firewall verdicts that are problems, as a type the rest of this file can narrow to. */
function firewallProblemState(status: string | null | undefined): FirewallProblem | null {
    return status === "blocked" || status === "needs-setup" || status === "public-network" || status === "managed" || status === "unknown"
        ? status
        : null;
}

/** What to say about a firewall verdict. `surface` changes only the closing line:
 *  the popover says to use its menu, Settings says nothing about a menu. */
export function firewallMessage(status: string | null | undefined, surface: FirewallSurface = "menu"): string | null {
    const problem = firewallProblemState(status);
    return problem ? messageFor(problem, surface) : null;
}

export interface LanIndicator {
    state: LanIndicatorState;
    /** Filled only when real peers exist, so the peers/no-peers distinction
     *  survives without relying on color. */
    glyph: "◆" | "◇";
    /** Reused for both the tooltip and the accessible name. */
    label: string;
    /** On, with nothing wrong and no peer found yet: the status bar runs a highlight along the diamond. */
    searching: boolean;
}

export function resolveLanIndicator(input: LanIndicatorInput): LanIndicator {
    const described = describeLanIndicator(input);
    return { ...described, searching: described.state === "idle" };
}

function describeLanIndicator(input: LanIndicatorInput): Omit<LanIndicator, "searching"> {
    // Off wins outright: the user turned it off, so a stale error from a
    // previous attempt is not something to nag about.
    if (!input.enabled) {
        return { state: "off", glyph: "◇", label: t("lanIndicator.off") };
    }
    // Invisible to everyone else beats "peers": reaching a peer proves we can
    // HEAR, not that anyone can hear us, and one-way is the failure this exists
    // to show. The glyph stays hollow: nobody can see this machine.
    if (input.discoverability === "undiscoverable") {
        return {
            state: "undiscoverable",
            glyph: "◇",
            label: t("lanIndicator.undiscoverable"),
        };
    }
    // The firewall verdicts rank above peers. See `LanIndicatorInput.firewall`:
    // hearing peers does not show that anyone can reach us. `blocked` is a fact (an
    // enabled Block rule matches us and Windows enforces it over any Allow); the
    // others are inferred from a missing rule or a Public network. With peers
    // present the glyph stays filled and the label says both things.
    const firewallProblem = firewallProblemState(input.firewall);
    if (firewallProblem) {
        // A negative count is nonsense; treat it as none rather than as peers.
        const peers = input.peerCount > 0 ? input.peerCount : 0;
        // No peers: the verdict stands alone.
        if (peers === 0) {
            return { state: firewallProblem, glyph: "◇", label: FIREWALL_MESSAGES[firewallProblem] };
        }
        // Peers heard, yet Windows still will not let them in: both facts in one
        // sentence. It must not lead with "Not on the LAN:"/"LAN:" after a peer
        // count — that is the contradiction Vmer's look check found ("6 on LAN.
        // Not on the LAN: ..."), so the count leads and the verdict follows.
        const { fact, action } = FIREWALL_TEXT[firewallProblem];
        const heard = t("lanIndicator.peersHeard", { count: peers });
        return {
            state: firewallProblem,
            glyph: "◆",
            label: t("lanIndicator.heardBut", { heard, verdict: action ? `${fact} ${action}` : fact }),
        };
    }
    // Peers outrank an error, mirroring the popover, whose peers rows are NOT
    // gated on the error while its "no peers" row IS (`!lanDiscoveryError()`).
    // Reaching a peer is direct proof discovery works, which makes a lingering
    // error stale rather than current.
    //
    // Defensive `> 0`: a negative count is nonsense, but treating it as "peers
    // found" would be the worse failure — it would claim peers exist while
    // the popover lists none.
    if (input.peerCount > 0) {
        return { state: "peers", glyph: "◆", label: t("lanIndicator.onLan", { n: String(input.peerCount) }) };
    }
    // Enabled, nothing found, and the daemon reported a failure: the reason
    // there are no peers is that discovery never started. Must not render as
    // the healthy idle state [codex P2].
    if (input.error) {
        return { state: "error", glyph: "◇", label: t("lanIndicator.failed", { error: input.error }) };
    }
    return { state: "idle", glyph: "◇", label: t("lanIndicator.searching") };
}
