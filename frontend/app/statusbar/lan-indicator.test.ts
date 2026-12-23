// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { FIREWALL_MESSAGES, firewallMessage, resolveLanIndicator } from "./lan-indicator";

describe("a LAN diamond that is searching", () => {
    it("runs the highlight only while on, with nothing wrong and no peer yet, and says so", () => {
        const searching = resolveLanIndicator({ enabled: true, peerCount: 0 });
        expect(searching.searching).toBe(true);
        expect(searching.label).toBe("LAN discovery on — searching for other computers");
    });

    it("does not run it when LAN is off, a peer is found, or something is wrong", () => {
        expect(resolveLanIndicator({ enabled: false, peerCount: 0 }).searching).toBe(false);
        expect(resolveLanIndicator({ enabled: true, peerCount: 2 }).searching).toBe(false);
        expect(resolveLanIndicator({ enabled: true, peerCount: 0, error: "no socket" }).searching).toBe(false);
        expect(resolveLanIndicator({ enabled: true, peerCount: 0, discoverability: "undiscoverable" }).searching).toBe(false);
        expect(resolveLanIndicator({ enabled: true, peerCount: 0, firewall: "blocked" }).searching).toBe(false);
    });
});

describe("resolveLanIndicator", () => {
    it("shows the accent-filled diamond when real peers exist", () => {
        const r = resolveLanIndicator({ enabled: true, peerCount: 2 });
        expect(r.state).toBe("peers");
        expect(r.glyph).toBe("◆");
        expect(r.label).toBe("2 on LAN");
    });

    // The state that had NO representation at all before this change: #3025
    // stopped the phantom self-peer, so an enabled-but-alone instance fell to
    // peerCount 0 and rendered nothing — identical to discovery being off.
    it("distinguishes enabled-but-no-peers from off", () => {
        const idle = resolveLanIndicator({ enabled: true, peerCount: 0 });
        const off = resolveLanIndicator({ enabled: false, peerCount: 0 });

        expect(idle.state).toBe("idle");
        expect(off.state).toBe("off");
        expect(idle.state).not.toBe(off.state);
        expect(idle.label).not.toBe(off.label);
    });

    it("reports off regardless of a stale peer count", () => {
        // Peers linger in the atom for a tick after the setting is toggled
        // off; the setting is authoritative, not the leftover list.
        const r = resolveLanIndicator({ enabled: false, peerCount: 3 });
        expect(r.state).toBe("off");
        expect(r.glyph).toBe("◇");
    });

    it("fills the glyph only when peers exist, so state is not color-only", () => {
        expect(resolveLanIndicator({ enabled: true, peerCount: 1 }).glyph).toBe("◆");
        expect(resolveLanIndicator({ enabled: true, peerCount: 0 }).glyph).toBe("◇");
        expect(resolveLanIndicator({ enabled: false, peerCount: 0 }).glyph).toBe("◇");
    });

    it("treats a negative count as no peers rather than as peers", () => {
        const r = resolveLanIndicator({ enabled: true, peerCount: -1 });
        expect(r.state).toBe("idle");
    });

    // codex P2: the daemon failing to start leaves the SETTING enabled and
    // populates the error atom. Reporting that as the muted "idle" state hid a
    // real failure behind a tooltip documented as healthy.
    it("surfaces a start-up failure instead of the healthy idle state", () => {
        const r = resolveLanIndicator({
            enabled: true,
            peerCount: 0,
            error: "mDNS daemon failed to bind",
        });
        expect(r.state).toBe("error");
        expect(r.state).not.toBe("idle");
        expect(r.label).toContain("mDNS daemon failed to bind");
    });

    it("still reports off when disabled, even with a stale error", () => {
        const r = resolveLanIndicator({ enabled: false, peerCount: 0, error: "boom" });
        expect(r.state).toBe("off");
    });

    // Mirrors the popover, whose peer rows are not gated on the error while
    // its "no peers" row is: an actual peer proves discovery works.
    it("prefers peers over a lingering error", () => {
        const r = resolveLanIndicator({ enabled: true, peerCount: 2, error: "stale" });
        expect(r.state).toBe("peers");
        expect(r.label).toBe("2 on LAN");
    });

    it("treats null/undefined error as no error", () => {
        expect(resolveLanIndicator({ enabled: true, peerCount: 0, error: null }).state).toBe("idle");
        expect(resolveLanIndicator({ enabled: true, peerCount: 0 }).state).toBe("idle");
    });

    // Area54, 2026-10-01: it listed three peers while none of them listed it,
    // because its mDNS service never announced on an IPv4 interface. Reaching a
    // peer proves we can HEAR; it says nothing about being heard.
    describe("undiscoverable", () => {
        it("outranks peers: seeing others does not mean they see us", () => {
            const r = resolveLanIndicator({ enabled: true, peerCount: 3, discoverability: "undiscoverable" });
            expect(r.state).toBe("undiscoverable");
            expect(r.glyph).toBe("◇");
            expect(r.label).toContain("can't see this one");
            expect(r.label).toContain("5353");
        });

        it("is not confused with idle or error when nothing else is wrong", () => {
            const r = resolveLanIndicator({ enabled: true, peerCount: 0, discoverability: "undiscoverable" });
            expect(r.state).toBe("undiscoverable");
            expect(r.state).not.toBe("idle");
            expect(r.state).not.toBe("error");
        });

        it("still reports off when LAN is switched off, even with a stale verdict", () => {
            const r = resolveLanIndicator({ enabled: false, peerCount: 0, discoverability: "undiscoverable" });
            expect(r.state).toBe("off");
        });

        it("ignores healthy, degraded, off and null verdicts", () => {
            for (const d of ["healthy", "degraded", "off", null, undefined] as const) {
                expect(resolveLanIndicator({ enabled: true, peerCount: 2, discoverability: d }).state).toBe("peers");
                expect(resolveLanIndicator({ enabled: true, peerCount: 0, discoverability: d }).state).toBe("idle");
            }
        });
    });

    // SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.3. On 2026-09-30 narko had LAN on,
    // listeners up, mDNS registered and nothing logged, because Windows had no
    // inbound rule for it: it saw no peer and said nothing.
    describe("firewall", () => {
        it("says needs-setup when no peers can be found and no rule lets them in", () => {
            const r = resolveLanIndicator({ enabled: true, peerCount: 0, firewall: "needs-setup" });
            expect(r.state).toBe("needs-setup");
            expect(r.glyph).toBe("◇");
            expect(r.label).toBe(FIREWALL_MESSAGES["needs-setup"]);
            expect(r.label, "it says the machine is not on the LAN, not just that setup is available").toMatch(/^Not on the LAN:/);
        });

        // Codex P1 on #4151: a peer count proves only that we RECEIVED discovery
        // traffic. It does not prove other machines can connect to our listeners,
        // which is the one-way failure this indicator exists to expose. So every
        // firewall problem outranks peers; the label keeps both facts and the glyph
        // stays filled because peers do exist.
        it("ranks every firewall problem above peers, keeping both facts", () => {
            for (const f of ["blocked", "needs-setup", "public-network", "managed"] as const) {
                const withPeers = resolveLanIndicator({ enabled: true, peerCount: 3, firewall: f });
                expect(withPeers.state).toBe(f);
                expect(withPeers.glyph).toBe("◆");
                expect(withPeers.label.startsWith("3 peers heard, but ")).toBe(true);

                const alone = resolveLanIndicator({ enabled: true, peerCount: 0, firewall: f });
                expect(alone.state).toBe(f);
                expect(alone.glyph).toBe("◇");
                expect(alone.label).toBe(FIREWALL_MESSAGES[f]);
            }
        });

        // Vmer's look check of #9240 (task #49398): the tooltip read "6 on LAN.
        // Not on the LAN: Windows Firewall setup is needed ...", which contradicts
        // itself in one sentence. The count leads and the verdict follows.
        it("never says a peer count and 'not on the LAN' in the same sentence", () => {
            for (const f of ["blocked", "needs-setup", "public-network", "managed"] as const) {
                const label = resolveLanIndicator({ enabled: true, peerCount: 6, firewall: f }).label;
                expect(label).not.toContain("on LAN.");
                expect(label).not.toMatch(/heard, but (Not on the LAN|LAN):/);
                expect(label.startsWith("6 peers heard, but ")).toBe(true);
            }
        });

        it("counts one peer as one peer", () => {
            const label = resolveLanIndicator({ enabled: true, peerCount: 1, firewall: "needs-setup" }).label;
            expect(label.startsWith("1 peer heard, but ")).toBe(true);
            expect(label).not.toContain("1 peers");
        });

        it("ranks undiscoverable above a firewall block, and off above everything", () => {
            expect(
                resolveLanIndicator({ enabled: true, peerCount: 0, discoverability: "undiscoverable", firewall: "blocked" })
                    .state,
            ).toBe("undiscoverable");
            for (const f of ["blocked", "needs-setup", "public-network", "managed"] as const) {
                expect(resolveLanIndicator({ enabled: false, peerCount: 0, firewall: f }).state).toBe("off");
            }
        });

        it("outranks a start-up error and the idle state", () => {
            const r = resolveLanIndicator({ enabled: true, peerCount: 0, error: "bind failed", firewall: "needs-setup" });
            expect(r.state).toBe("needs-setup");
            expect(resolveLanIndicator({ enabled: true, peerCount: 0, firewall: "ok" }).state).toBe("idle");
        });

        it("shows unknown as a problem: no listener is bound behind it, so it is not searching", () => {
            const alone = resolveLanIndicator({ enabled: true, peerCount: 0, firewall: "unknown" });
            expect(alone.state).toBe("unknown");
            expect(alone.searching).toBe(false);
            expect(alone.label).toContain("not accepting LAN connections");
            expect(resolveLanIndicator({ enabled: true, peerCount: 2, firewall: "unknown" }).label).toContain("2 peers heard, but");
            expect(firewallMessage("unknown", "settings")).toContain("not accepting LAN connections");
        });

        it("ignores ok, off and no verdict", () => {
            for (const f of ["ok", "off", null, undefined] as const) {
                expect(resolveLanIndicator({ enabled: true, peerCount: 2, firewall: f }).state).toBe("peers");
                expect(resolveLanIndicator({ enabled: true, peerCount: 0, firewall: f }).state).toBe("idle");
            }
        });

        // ReAgent on #4151: `blocked` also covers "Block all incoming connections",
        // where no rule exists, so the wording must not tell the user to find a rule.
        it("words a block so it fits both a Block rule and the block-all setting", () => {
            const m = FIREWALL_MESSAGES.blocked;
            expect(m).toContain("Block rule");
            expect(m).toContain("Block all incoming connections");
        });

        it("has one wording shared by the tooltip and the popover", () => {
            // A distinctive phrase of each verdict's fact, which both surfaces keep.
            const fact = {
                blocked: "Block rule",
                "needs-setup": "Windows Firewall setup is needed",
                "public-network": "treats this network as Public",
                managed: "your administrator manages",
            } as const;
            for (const f of ["blocked", "needs-setup", "public-network", "managed"] as const) {
                expect(firewallMessage(f)).toBe(FIREWALL_MESSAGES[f]);
                // Alone, the tooltip gives the same sentence as the popover.
                expect(resolveLanIndicator({ enabled: true, peerCount: 0, firewall: f }).label).toBe(firewallMessage(f));
                // With peers it leads with the count, so it keeps the verdict's fact
                // (and what to do), not the "Not on the LAN:"/"LAN:" lead.
                const withPeers = resolveLanIndicator({ enabled: true, peerCount: 2, firewall: f }).label;
                expect(withPeers).toContain(fact[f]);
                expect(withPeers).not.toMatch(/heard, but (Not on the LAN|LAN):/);
            }
            for (const f of ["ok", "off", null, undefined, "nonsense"]) {
                expect(firewallMessage(f)).toBeNull();
            }
        });

        // Task #49398: Settings > Paired devices shows the same box but has no
        // menu to open, so the popover's "Open this menu and choose Set up" sent
        // the person looking for one. The popover keeps that line.
        it("points at the menu only where there is one", () => {
            const menu = firewallMessage("needs-setup") as string;
            expect(menu).toContain("Open this menu and choose Set up");
            const settings = firewallMessage("needs-setup", "settings") as string;
            expect(settings).not.toContain("menu");
            expect(settings).not.toContain("Set up");
            expect(settings).toMatch(/^Not on the LAN: Windows Firewall setup is needed/);
            // The rest of the sentence is untouched: one wording, one tail.
            expect(settings).toBe(menu.replace(" Open this menu and choose Set up", ""));
        });

        it("gives the same sentence on both surfaces for the problems with no action", () => {
            for (const f of ["blocked", "public-network", "managed"] as const) {
                expect(firewallMessage(f, "settings")).toBe(firewallMessage(f));
            }
            expect(firewallMessage(null, "settings")).toBeNull();
        });
    });
});
