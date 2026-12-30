// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How a notice's signature state is worded: the Needs-you card, a jekt's delivery tag and its meta row. A signature
 * that was genuine and failed only the age rules reads "signature expired (arrived late)" and is muted; an invalid
 * or missing signature still reads as an unproven sender, in the warning tone.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { JektMessageNode } from "../../../agent-model/types";
import { JektNeedsYouCard } from "./JektNeedsYouCard";
import { JektMeta, JektTags } from "./JektParts";
import { sigLabel, sigTone, trustLine, trustState } from "./jekt-trust-wording";

afterEach(() => cleanup());

function jekt(over: Partial<JektMessageNode> = {}): JektMessageNode {
    return {
        type: "jekt_message",
        id: "jm-1",
        from: "github-consumer",
        to: "manoz",
        message: "PR reviewed",
        raw: "[JEKT:...][/JEKT]",
        tier: "sensitive",
        deliveryTier: "wan",
        trust: "network-claimed",
        msgId: "inj-1",
        priority: "normal",
        direction: "incoming",
        timestamp: 1,
        escalate: "required",
        ...over,
    };
}

function card(over: Partial<JektMessageNode> = {}) {
    const { container } = render(() => (
        <JektNeedsYouCard jekt={jekt(over)} earlier={0} onShow={vi.fn()} onDismiss={vi.fn()} close={vi.fn()} />
    ));
    return container.querySelector(".jekt-needs-you-trust") as HTMLElement;
}

describe("the Needs-you card's collision line", () => {
    const line = (collision?: string) => {
        const { container } = render(() => (
            <JektNeedsYouCard jekt={jekt()} earlier={0} collision={collision} onShow={vi.fn()} onDismiss={vi.fn()} close={vi.fn()} />
        ));
        return container.querySelector(".jekt-needs-you-collision")?.textContent ?? null;
    };

    it("says nothing when no second message came under the id", () => {
        expect(line()).toBeNull();
    });

    it("says where the leader stood on the first of two messages under one id", () => {
        expect(line("dismissed")).toContain("Your leader dismissed the first one");
        cleanup();
        expect(line("confirmed")).toContain("The first one was already confirmed");
        cleanup();
        expect(line("waiting")).toContain("had not answered the first one");
        cleanup();
        expect(line("raised")).toContain("The first had already been passed to you");
        cleanup();
        expect(line("something-new")).toBe("Two different messages arrived under this message's id.");
    });
});

describe("the Needs-you card's line on failed checks", () => {
    const line = (failedChecks?: string[], over: Partial<JektMessageNode> = {}, collision?: string) => {
        const { container } = render(() => (
            <JektNeedsYouCard
                jekt={jekt(over)}
                earlier={0}
                collision={collision}
                failedChecks={failedChecks}
                onShow={vi.fn()}
                onDismiss={vi.fn()}
                close={vi.fn()}
            />
        ));
        const text = container.querySelector(".jekt-needs-you-failed")?.textContent ?? null;
        cleanup();
        return text;
    };

    it("says nothing when no check failed", () => {
        expect(line()).toBeNull();
    });

    it("names each check that failed", () => {
        expect(line(["host"])).toBe("A check of this message failed: this computer's own (host) signature.");
        expect(line(["review"], { sig: "invalid" })).toBe("A check of this message failed: the review signature.");
        expect(line(["channel"])).toBe("A check of this message failed: the signature of another AgentMux on this computer (channel).");
        expect(line(["lan", "wan"])).toBe("A check of this message failed: the LAN signature and the cloud relay (WAN) signature.");
        expect(line(["added-later"])).toBe("A check of this message failed: another signature.");
    });

    it("says so when AgentMux did not keep whether a check failed", () => {
        expect(line([])).toBe("AgentMux did not keep whether a check of this message failed.");
    });

    it("names a review signature that only arrived late once, in the trust line", () => {
        expect(line(["review"], { sig: "expired" })).toBeNull();
        expect(line(["review", "wan"], { sig: "expired" })).toBe("A check of this message failed: the cloud relay (WAN) signature.");
    });

    it("says that the checks are those of two messages when two came under the id", () => {
        const both = "A check of at least one of the two messages failed: the review signature.";
        expect(line(["review"], {}, "waiting")).toBe(both);
        expect(line(["review"], { sig: "expired" }, "waiting")).toBe(both);
    });
});

describe("the Needs-you card's trust line", () => {
    it("says a late but genuine signature expired and arrived late, muted", () => {
        const line = card({ sig: "expired" });
        expect(line.textContent).toBe("Signature expired (arrived late), trust: network-claimed");
        expect(line.getAttribute("data-trust")).toBe("expired");
    });

    it("keeps saying the sender is not proven for an invalid signature", () => {
        const line = card({ sig: "invalid" });
        expect(line.textContent).toBe("Sender not proven (network-claimed)");
        expect(line.getAttribute("data-trust")).toBe("unproven");
    });

    it("keeps saying the sender is not proven for a notice with no signature", () => {
        const line = card({});
        expect(line.textContent).toBe("Sender not proven (network-claimed)");
        expect(line.getAttribute("data-trust")).toBe("unproven");
    });

    it("keeps saying the sender is proven for a verified one", () => {
        const line = card({ trust: "wan-verified", sig: "verified" });
        expect(line.textContent).toBe("Sender proven (wan-verified)");
        expect(line.getAttribute("data-trust")).toBe("proven");
    });
});

describe("the wording of each signature state", () => {
    it("is one function for the card, the tags and the origin row", () => {
        expect(trustState("network-claimed", "expired")).toBe("expired");
        expect(trustState("network-claimed", "invalid")).toBe("unproven");
        expect(trustState("network-claimed", undefined)).toBe("unproven");
        expect(trustState("lan-verified", undefined)).toBe("proven");
        expect(trustLine("lan-verified", "verified")).toBe("Sender proven (lan-verified)");
        expect([sigLabel("verified"), sigLabel("expired"), sigLabel("invalid")]).toEqual([
            "signed",
            "signature expired (arrived late)",
            "signature invalid",
        ]);
        expect([sigTone("verified"), sigTone("expired"), sigTone("invalid")]).toEqual(["neutral", "neutral", "warn"]);
    });
});

describe("a jekt's delivery tag and meta row", () => {
    it("mutes the delivery tag for an expired signature", () => {
        const { container } = render(() => <JektTags node={jekt({ sig: "expired" })} />);
        const delivery = [...container.querySelectorAll(".ui-tag")].at(-1) as HTMLElement;
        expect(delivery.classList.contains("ui-tag--warn")).toBe(false);
    });

    it("keeps the warning tone on the delivery tag when no signature proved the sender", () => {
        for (const sig of [undefined, "invalid"] as const) {
            const { container } = render(() => <JektTags node={jekt({ sig })} />);
            const delivery = [...container.querySelectorAll(".ui-tag")].at(-1) as HTMLElement;
            expect(delivery.classList.contains("ui-tag--warn")).toBe(true);
            cleanup();
        }
    });

    it("adds a signature line to the meta row for an expired one only", () => {
        const expired = render(() => <JektMeta node={jekt({ sig: "expired" })} />);
        expect(expired.container.textContent).toContain("Signature: signature expired (arrived late)");
        cleanup();
        for (const sig of [undefined, "invalid", "verified"] as const) {
            const other = render(() => <JektMeta node={jekt({ sig })} />);
            expect(other.container.textContent).not.toContain("Signature:");
            cleanup();
        }
    });
});

describe("the Needs-you card's class", () => {
    it("is a Confirm card: a sensitive jekt that waits for the person", () => {
        const { container } = render(() => (
            <JektNeedsYouCard jekt={jekt()} earlier={0} onShow={vi.fn()} onDismiss={vi.fn()} close={vi.fn()} />
        ));
        const section = container.querySelector(".jekt-needs-you-card") as HTMLElement;
        expect(section.getAttribute("data-prompt-class")).toBe("confirm");
        expect(section.querySelector(".prompt-frame__label")?.textContent).toBe("Confirm");
    });
});
