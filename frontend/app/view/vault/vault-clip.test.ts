// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { hostShown, siteShown } from "./vault-clip";

describe("siteShown", () => {
    const longHost = `${"sign-in.".repeat(14)}accounts.evil.example`;

    it("never cuts the host, however long, so the domain at its end is whole", () => {
        expect(siteShown(`https://${longHost}`)).toBe(`https://${longHost}`);
        expect(siteShown(`https://${longHost}/${"a".repeat(200)}`).startsWith(`https://${longHost}/aaa`)).toBe(true);
    });

    it("cuts a long path at its end", () => {
        const shown = siteShown(`https://shop.example/account/${"very-long/".repeat(20)}?next=1`);
        expect(shown.startsWith("https://shop.example/account/very-long/")).toBe(true);
        expect(shown.endsWith("…")).toBe(true);
        expect(shown.length).toBeLessThanOrEqual("https://shop.example".length + 40);
    });

    it("shows the host the address really goes to: no user name in front of it, another alphabet as punycode", () => {
        expect(siteShown("https://paypal.example@evil.example/in")).toBe("https://evil.example/in");
        expect(siteShown("https://аpple.example")).toBe("https://xn--pple-43d.example");
    });

    it("leaves a short address as it was meant, with its scheme, port and no added slash", () => {
        expect(siteShown("https://shop.example")).toBe("https://shop.example");
        expect(siteShown("http://127.0.0.1:8791/login")).toBe("http://127.0.0.1:8791/login");
        expect(siteShown("shop.example/login")).toBe("shop.example/login");
    });

    it("shows text that is no address as it is, keeping its end, without hidden direction marks", () => {
        expect(siteShown("my bank")).toBe("my bank");
        expect(siteShown("my \u202ebank")).toBe("my bank");
        expect(siteShown(`not an address ${"x".repeat(400)} evil.example`).endsWith("evil.example")).toBe(true);
    });
});

describe("hostShown", () => {
    it("cuts a long host at its left by whole labels, keeping the domain", () => {
        const host = `paypal.example.${"very-long-subdomain.".repeat(6)}evil.co.uk`;
        const shown = hostShown(host);
        expect(shown.startsWith("…very-long-subdomain.")).toBe(true);
        expect(shown.endsWith(".evil.co.uk")).toBe(true);
        expect(shown.length).toBeLessThanOrEqual(81);
    });

    it("keeps the last four labels however long they are, and leaves a short host alone", () => {
        const label = "a".repeat(63);
        expect(hostShown(`x.y.${label}.${label}.co.uk`)).toBe(`…${label}.${label}.co.uk`);
        expect(hostShown("shop.example.com")).toBe("shop.example.com");
    });
});
