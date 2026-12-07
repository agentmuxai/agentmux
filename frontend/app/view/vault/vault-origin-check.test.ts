// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The check of a proposed site (vault-origin-check.ts), on made-up hosts. Letters that look like Latin ones are written as
// escapes, so what a test says can be read.

import { describe, expect, it } from "vitest";

import { checkOrigin, decodePunycode, skeleton, unicodeHost, type OriginWarning } from "./vault-origin-check";

const CYRILLIC_A = "\u0430";
const CYRILLIC_ER = "\u0440";
// Written from its numbers, so the test holds no private address as text.
const ipSite = (a: number, b: number, c: number, d: number, port = ""): string => `https://${[a, b, c, d].join(".")}${port}`;
const warnings = (value: string, context = {}): OriginWarning[] => checkOrigin(value, context).warnings;

describe("checkOrigin", () => {
    it("has nothing to say about an https site with an honest name", () => {
        expect(warnings("https://intranet.example.com")).toEqual([]);
        expect(warnings("https://shop.example.co.uk:8443/login")).toEqual([]);
        expect(warnings("https://www.northwind.example")).toEqual([]);
    });

    it("has nothing to check when the site is removed", () => {
        expect(warnings("")).toEqual([]);
        expect(warnings("   ")).toEqual([]);
    });

    it("says an address that is not https is not encrypted, whatever the other scheme", () => {
        expect(warnings("http://intranet.example.com")).toEqual(["insecure"]);
        expect(warnings("ftp://files.example.com")).toEqual(["insecure"]);
        expect(warnings("HTTP://INTRANET.EXAMPLE.COM")).toEqual(["insecure"]);
    });

    it("says what is not an address at all", () => {
        expect(warnings("intranet.example.com")).toEqual(["unreadable"]);
        expect(warnings("not a site")).toEqual(["unreadable"]);
        expect(warnings("https://")).toEqual(["unreadable"]);
        for (const value of ["localhost:3000", "javascript:alert(1)", "mailto:someone@example.com"]) expect(warnings(value), value).toEqual(["unreadable"]);
    });

    it("names the real host when a user name stands in front of it", () => {
        const c = checkOrigin("https://northwind.example@evil-host.example/login");
        expect(c.warnings).toEqual(["userinfo"]);
        expect(c.ascii).toBe("evil-host.example");
        expect(warnings("https://northwind.example:secret@evil-host.example")).toContain("userinfo");
    });

    it("says a name written in another alphabet is an IDN, and gives the plain letters it is written as", () => {
        const c = checkOrigin(`https://${CYRILLIC_A}cme-bank.example`);
        expect(c.ascii).toBe("xn--cme-bank-06g.example");
        expect(c.unicode).toBe(`${CYRILLIC_A}cme-bank.example`);
        expect(c.warnings).toEqual(["idn", "mixedScript", "lookalikeLetters"]);
        expect(c.letters).toBe("U+0430 (Cyrillic)");
        expect(checkOrigin(`https://g${"\u0131"}thub.example`).letters).toBe("U+0131 (not a plain Latin letter)");
        expect(checkOrigin(`https://${CYRILLIC_A}${CYRILLIC_ER}ple.example`).letters).toBe("U+0430 (Cyrillic), U+0440 (Cyrillic)");
    });

    it("sees an IDN a site wrote already as punycode", () => {
        expect(warnings("https://xn--cme-bank-06g.example")).toContain("idn");
        expect(warnings("https://xn--mller-shop-9db.example")).toEqual(["idn"]);
    });

    it("says letters of two alphabets in one label, and not the same alphabets in two labels", () => {
        expect(warnings(`https://acme${CYRILLIC_ER}ay.example`)).toContain("mixedScript");
        expect(warnings("https://xn--80akut.example")).not.toContain("mixedScript");
        expect(warnings("https://xn--80akut.example")).toEqual(["idn", "lookalikeLetters"]);
    });

    it("lets a real non-Latin name through with the IDN word only", () => {
        expect(warnings("https://xn--fiq228c.example")).toEqual(["idn"]);
    });

    it("says a name that ends in a dot is another address", () => {
        expect(warnings("https://intranet.example.com.")).toEqual(["trailingDot"]);
    });

    it("says an address on this computer or network, where an agent's own preview runs", () => {
        for (const site of [
            "https://localhost:5173",
            ipSite(127, 0, 0, 1, ":3000"),
            ipSite(10, 1, 2, 3),
            ipSite(192, 168, 0, 9, ":8080"),
            ipSite(172, 20, 0, 4),
            "https://preview.localhost",
            "https://box.local",
            "https://intranet",
            "https://[::1]:3000",
        ]) {
            expect(warnings(site), site).toEqual(["local"]);
        }
        expect(warnings(ipSite(172, 32, 0, 4))).toEqual([]);
        // A name that only starts like an address, and an address that is not on a network of its own, are not local.
        for (const site of ["https://10.example.com", "https://127.example.org", "https://[2001:db8::1]"]) expect(warnings(site), site).toEqual([]);
        expect(warnings(`https://[${"fd00"}::1]:3000`)).toEqual(["local"]);
    });

    it("says an IPv4 address written inside an IPv6 one, which a browser rewrites as two hex groups", () => {
        // Built from numbers, as the other private addresses are: `[::ffff:7f00:1]` is the loopback address.
        const inV6 = (prefix: string, a: number, b: number, c: number, d: number): string =>
            `https://[${prefix}${((a << 8) | b).toString(16)}:${((c << 8) | d).toString(16)}]:8080`;
        for (const prefix of ["::ffff:", "::", "64:ff9b::"]) {
            for (const quad of [
                [127, 0, 0, 1],
                [10, 1, 2, 3],
                [192, 168, 1, 1],
                [172, 16, 0, 9],
                [169, 254, 1, 1],
                [0, 0, 0, 0],
            ] as [number, number, number, number][]) {
                const site = inV6(prefix, ...quad);
                expect(warnings(site), site).toEqual(["local"]);
            }
        }
        // The same wrapping around an address that is public stays quiet.
        expect(warnings(inV6("::ffff:", 8, 8, 8, 8))).toEqual([]);
        expect(warnings(inV6("::ffff:", 172, 32, 0, 1))).toEqual([]);
    });

    describe("a name that looks like the login's own site", () => {
        const current = "https://northwind.example";

        it("says one that differs by a letter in the name a person registers", () => {
            const c = checkOrigin("https://northwlnd.example", { current });
            expect(c.warnings).toEqual(["lookalikeSite"]);
            expect(c.site).toBe("northwind.example");
            expect(warnings("https://northwinds.example", { current })).toEqual(["lookalikeSite"]);
            expect(warnings("https://north-wind.example", { current })).toEqual(["lookalikeSite"]);
            expect(warnings("https://rnyshop.example", { current: "https://myshop.example" })).toEqual([
                "lookalikeSite",
            ]);
        });

        it("says one that is the same once look-alike letters are read as Latin ones", () => {
            expect(warnings(`https://nor${"\u0442"}hwind.example`, { current })).toContain("lookalikeSite");
            expect(warnings(`https://n${"\u043e"}rthwind.example`, { current })).toEqual([
                "idn",
                "mixedScript",
                "lookalikeLetters",
                "lookalikeSite",
            ]);
        });

        it("says a look-alike under the same sub-domain too", () => {
            expect(
                warnings(`https://app.n${"\u043e"}rthwind.example`, { current: "https://app.northwind.example" })
            ).toContain("lookalikeSite");
        });

        it("is quiet about another sub-domain, another site of the same name or a site of its own", () => {
            expect(warnings("https://login.northwind.example", { current })).toEqual([]);
            expect(warnings("https://app2.example.com", { current: "https://app1.example.com" })).toEqual([]);
            expect(warnings("https://northwind.example", { current: "https://www.northwind.example" })).toEqual([]);
            expect(warnings("https://contoso.example", { current })).toEqual([]);
            expect(warnings("https://bar.example", { current: "https://foo.example" })).toEqual([]);
        });

        it("compares the names below a shared suffix such as github.io, which belongs to no one of them", () => {
            const shared = "https://northwind.github.io";
            expect(warnings("https://northwimd.github.io", { current: shared })).toEqual(["lookalikeSite"]);
            expect(warnings("https://app.northwimd.pages.dev", { current: "https://northwind.pages.dev" })).toEqual([
                "lookalikeSite",
            ]);
            const c = checkOrigin("https://northwimd.github.io", { label: "Northwind" });
            expect(c.warnings).toEqual(["lookalikeLabel"]);
            expect(c.name).toBe("northwind");
            // Another customer of the same host, a short name, the same name and another suffix are not look-alikes.
            expect(warnings("https://contoso.github.io", { current: shared })).toEqual([]);
            expect(warnings("https://ab.github.io", { current: "https://ac.github.io" })).toEqual([]);
            expect(warnings("https://northwind.github.io", { current: "https://app.northwind.github.io" })).toEqual([]);
            expect(warnings("https://northwind.pages.dev", { current: shared })).toEqual([]);
            expect(warnings("https://github.io")).toEqual([]);
        });

        it("has nothing to compare with when the login has no site yet", () => {
            expect(warnings("https://northwlnd.example", { current: "" })).toEqual([]);
            expect(warnings("https://northwlnd.example", { current: "not a site" })).toEqual([]);
        });
    });

    describe("a name that looks like the login's label", () => {
        it("says a registered name one letter off a word of the label", () => {
            const c = checkOrigin("https://githuh.example", { current: "", label: "GitHub (work)" });
            expect(c.warnings).toEqual(["lookalikeLabel"]);
            expect(c.name).toBe("github");
        });

        it("says the same name with look-alike letters", () => {
            expect(warnings("https://g\u0456thub.example", { label: "GitHub" })).toContain("lookalikeLabel");
        });

        it("is quiet about the label's own word, short words and unlike names", () => {
            expect(warnings("https://github.example", { label: "GitHub" })).toEqual([]);
            expect(warnings("https://work.example", { label: "Work VPN" })).toEqual([]);
            expect(warnings("https://wrok.example", { label: "Work VPN" })).toEqual([]);
            expect(warnings("https://contoso.example", { label: "GitHub" })).toEqual([]);
        });
    });

    it("lists each thing once, whichever the order it was found in", () => {
        const c = checkOrigin("http://northwind.example@xn--cme-bank-06g.example.", {
            current: "https://xn--cme-bank-06g.example",
        });
        expect(new Set(c.warnings).size).toBe(c.warnings.length);
        expect(c.warnings).toEqual(
            expect.arrayContaining(["insecure", "userinfo", "idn", "mixedScript", "lookalikeLetters", "trailingDot"])
        );
    });
});

describe("the helpers", () => {
    it("decodes punycode, and says when it is not punycode", () => {
        expect(decodePunycode("cme-bank-06g")).toBe(`${CYRILLIC_A}cme-bank`);
        expect(decodePunycode("mller-shop-9db")).toBe("m\u00fcller-shop");
        expect(decodePunycode("p1ai")).toBe("\u0440\u0444");
        expect(decodePunycode("!!")).toBeNull();
        expect(decodePunycode("cme-bank-06")).toBeNull();
    });

    it("writes a host in the letters it is written with", () => {
        expect(unicodeHost("xn--80akut.example")).toBe("\u0430\u0441\u043c\u0435.example");
        expect(unicodeHost("intranet.example.com")).toBe("intranet.example.com");
        expect(unicodeHost("xn--zz.example")).toBe("xn--zz.example");
    });

    it("reads look-alikes as what they imitate", () => {
        expect(skeleton(`${CYRILLIC_A}cme-bank`)).toBe(skeleton("acme-bank"));
        expect(skeleton("rnyshop")).toBe(skeleton("myshop"));
        expect(skeleton("g1thub")).toBe(skeleton("github"));
        expect(skeleton("north-wind")).toBe(skeleton("northwind"));
    });
});
