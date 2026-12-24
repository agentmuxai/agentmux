// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { appLocale, bindAppLocaleSetting } from "@/app/i18n/i18n";
import {
    managePasswordsLabel,
    signinListLabel,
    strongPasswordLabel,
    readSavedSignins,
    readSigninOffer,
    readSigninPending,
    savedSigninLabel,
    signinOfferQuestion,
    signinPendingText,
    readSigninList,
    listRowLabel,
} from "./browser-signin-offer-model";

describe("another language", () => {
    it("has every one of these texts", async () => {
        const origin = "https://shop.example.com";
        const offers = [false, true].flatMap((update) =>
            [{}, { saved: true }, { unconfirmed: true }].flatMap((over) => ["", "al***"].map((user) => ({ id: "o", origin, user, update, saved: false, ...over })))
        );
        const saved = [{ entry: "e", origin, user: "al***", unconfirmed: true }, { entry: "f", origin: "https://b.example", user: "" }];
        const pending = ([["signin", ""], ["signin", "al***"], ["account", ""], ["change", "al***"]] as const).map(([kind, user]) => ({ id: "n", agent: "Agent1", origin, user, kind, deadlineMs: 10_000 }));
        const all = () => [
            ...offers.map(signinOfferQuestion),
            ...saved.flatMap((s) => [savedSigninLabel(s, [s]), savedSigninLabel(s, saved)]),
            ...pending.map((p) => signinPendingText(p, 0)),
            listRowLabel({ user: "" }),
            listRowLabel({ user: "al***", unconfirmed: true }),
            strongPasswordLabel(),
            signinListLabel(),
            managePasswordsLabel(),
        ];
        const english = all();
        bindAppLocaleSetting(() => "en-XA", () => true);
        try {
            await vi.waitFor(() => expect(appLocale()).toBe("en-XA"));
            await vi.waitFor(() => expect(all().filter((text, i) => text === english[i])).toEqual([]));
        } finally {
            bindAppLocaleSetting(() => undefined);
        }
        expect(new Set(english).size, "no two of them read the same").toBe(english.length);
    });
});

describe("the Save to Vault offer", () => {
    it("is read from browser:signin_offer, and nothing else is an offer", () => {
        const offer = { id: "o1", origin: "https://accounts.example.com", user: "al***", update: false, saved: false };
        expect(readSigninOffer({ "browser:signin_offer": offer })).toEqual(offer);
        expect(readSigninOffer({ "browser:signin_offer": null })).toBeUndefined();
        expect(readSigninOffer({ "browser:signin_offer": { origin: "https://x.example" } })).toBeUndefined();
        expect(readSigninOffer(undefined)).toBeUndefined();
    });

    it("says it kept the sign-in, with only the origin and the masked user name, when srv saved it as the strip showed", () => {
        const saved = { id: "o1", origin: "https://accounts.example.com", user: "al***", update: false, saved: true };
        expect(readSigninOffer({ "browser:signin_offer": saved })).toEqual(saved);
        expect(readSigninOffer({ "browser:signin_offer": { id: "o1", origin: "https://x.example" } })?.saved).toBe(false);
        expect(signinOfferQuestion(saved)).toBe("Saved the sign-in for https://accounts.example.com (al***) to the Vault.");
        expect(signinOfferQuestion({ ...saved, user: "", update: true })).toBe("Updated the saved password for https://accounts.example.com.");
    });

    it("asks with only the origin and the masked user name srv gave", () => {
        expect(signinOfferQuestion({ id: "o1", origin: "https://accounts.example.com", user: "al***", update: false, saved: false })).toBe(
            "Save the sign-in for https://accounts.example.com (al***) to the Vault?"
        );
        expect(signinOfferQuestion({ id: "o1", origin: "https://accounts.example.com", user: "", update: true, saved: false })).toBe(
            "Update the saved password for https://accounts.example.com?"
        );
    });
});

describe("a sign-up that could not be confirmed", () => {
    it("asks whether to save the sign-in", () => {
        const offer = readSigninOffer({ "browser:signin_offer": { id: "o3", origin: "https://shop.example.com", user: "al***", update: false, saved: false, unconfirmed: true } })!;
        expect(signinOfferQuestion(offer)).toBe("Couldn't tell whether https://shop.example.com created the account (al***). Save the sign-in to the Vault?");
    });
});

describe("a password change that could not be confirmed", () => {
    it("says so and asks which password works", () => {
        const offer = readSigninOffer({ "browser:signin_offer": { id: "o2", origin: "https://shop.example.com", user: "al***", update: true, saved: false, unconfirmed: true } })!;
        expect(offer.unconfirmed).toBe(true);
        expect(signinOfferQuestion(offer)).toBe(
            "Couldn't tell whether https://shop.example.com took the new password (al***). If it now asks for the new one, update the saved password."
        );
    });
});

describe("saved sign-ins for the key button", () => {
    it("reads only well-formed entries from the meta, never anything else", () => {
        const meta = {
            "browser:signins": [
                { entry: "e1", origin: "https://accounts.example.com", user: "al***", password: "x" },
                { entry: "e2", origin: "https://accounts.example.com" },
                { origin: "https://accounts.example.com", user: "sa***" },
                null,
            ],
        };
        expect(readSavedSignins(meta)).toEqual([
            { entry: "e1", origin: "https://accounts.example.com", user: "al***" },
            { entry: "e2", origin: "https://accounts.example.com", user: "" },
        ]);
        expect(readSavedSignins({ "browser:signins": "e1" })).toEqual([]);
        expect(readSavedSignins(undefined)).toEqual([]);
    });

    it("names the user, and the site only when the page has forms of two", () => {
        const a = { entry: "e1", origin: "https://accounts.example.com", user: "al***" };
        const b = { entry: "e2", origin: "https://login.example.net", user: "" };
        expect(savedSigninLabel(a, [a])).toBe("Sign in as al***");
        expect(savedSigninLabel(a, [a, b])).toBe("Sign in as al*** on https://accounts.example.com");
        expect(savedSigninLabel(b, [a, b])).toBe("Sign in (no user name) on https://login.example.net");
    });
});

describe("a sign-in that was sent on a sign-up and not confirmed", () => {
    const meta = { "browser:signins": [{ entry: "e1", origin: "https://accounts.example.com", user: "al***", unconfirmed: true }] };

    it("is marked in the key button's list", () => {
        const [s] = readSavedSignins(meta);
        expect(savedSigninLabel(s, [s])).toBe("Sign in as al*** (not confirmed)");
    });

    it("is marked in the field's list", () => {
        const list = readSigninList({
            "browser:signin-list": { origin: "https://accounts.example.com", role: "password", rows: [{ entry: "e1", user: "al***", unconfirmed: true }, { entry: "e2", user: "" }] },
        })!;
        expect(list.rows.map(listRowLabel)).toEqual(["al*** (not confirmed)", "No user name"]);
    });
});

describe("an agent's sign-in notice", () => {
    const meta = { "browser:signin_pending": { id: "n1", agent: "Agent1", origin: "https://accounts.example.com", user: "al***", deadline_ms: 10_000 } };

    it("is read only from its meta", () => {
        expect(readSigninPending(meta)).toEqual({ id: "n1", agent: "Agent1", origin: "https://accounts.example.com", user: "al***", kind: "signin", deadlineMs: 10_000 });
        expect(readSigninPending({ "browser:signin_pending": { id: "n1", agent: "Agent1" } })).toBeUndefined();
        expect(readSigninPending({ "browser:signin_pending": null })).toBeUndefined();
        expect(readSigninPending(undefined)).toBeUndefined();
    });

    it("names the agent, the site and the seconds left", () => {
        const p = readSigninPending(meta)!;
        expect(signinPendingText(p, 6_200)).toBe("Agent1 is signing in to https://accounts.example.com as al*** with your saved sign-in (4 s)");
        expect(signinPendingText(p, 12_000)).toContain("(0 s)");
    });
    it("says an agent is making an account, when it is", () => {
        const made = { "browser:signin_pending": { id: "n2", agent: "Agent1", origin: "https://shop.example.com", user: "", kind: "account", deadline_ms: 10_000 } };
        const p = readSigninPending(made)!;
        expect(p.kind).toBe("account");
        expect(signinPendingText(p, 6_200)).toBe("Agent1 is creating an account on https://shop.example.com: the password comes from your Vault (4 s)");
        expect(readSigninPending({ "browser:signin_pending": { ...made["browser:signin_pending"], kind: "other" } })!.kind).toBe("signin");
    });
    it("says an agent is changing a saved password, and that the old one is kept", () => {
        const made = { "browser:signin_pending": { id: "n3", agent: "Agent1", origin: "https://shop.example.com", user: "al***", kind: "change", deadline_ms: 10_000 } };
        const p = readSigninPending(made)!;
        expect(p.kind).toBe("change");
        expect(signinPendingText(p, 6_200)).toBe("Agent1 is changing your password on https://shop.example.com: the new one comes from your Vault and the old one is kept for 7 days (4 s)");
    });
});
