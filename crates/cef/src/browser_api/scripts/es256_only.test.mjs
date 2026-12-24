// @vitest-environment node
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// es256_only.js, what a passkey registration step puts on a page: run as the same text the host sends, on plain
// objects standing in for the page's windows.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "es256_only.js"), "utf8");
const keep = new Function(`return (${src}\n);`)();

// A window: its own CredentialsContainer, a `create` that records what reached the browser, and child frames.
function win(frames = []) {
    const made = [];
    class CredentialsContainer {
        create(options) {
            made.push({ options, self: this });
            return Promise.resolve("made");
        }
    }
    const w = { CredentialsContainer, DOMException, Promise, frames, made };
    w.credentials = new CredentialsContainer();
    w.real = CredentialsContainer.prototype.create;
    return w;
}

const ed25519 = { type: "public-key", alg: -8 };
const es256 = { type: "public-key", alg: -7 };
const rs256 = { type: "public-key", alg: -257 };
const asking = (...params) => ({ publicKey: { rp: { id: "example.test" }, pubKeyCredParams: params }, signal: "s" });
const asked = w => w.made.at(-1).options.publicKey.pubKeyCredParams;

describe("es256_only: a registration step makes no key the Vault can't keep", () => {
    it("asks only for ES256 when the site prefers another kind", async () => {
        const w = win();
        keep(true, w);
        const options = asking(ed25519, es256, rs256);
        await expect(w.credentials.create(options)).resolves.toBe("made");
        expect(asked(w)).toEqual([es256]);
        expect(w.made[0].options.publicKey.rp).toEqual({ id: "example.test" });
        expect(w.made[0].options.signal).toBe("s");
        expect(w.made[0].self).toBe(w.credentials);
        expect(options.publicKey.pubKeyCredParams).toHaveLength(3);
    });

    it("refuses before a key exists when the site takes no ES256", async () => {
        const w = win();
        keep(true, w);
        await expect(w.credentials.create(asking(ed25519, rs256))).rejects.toMatchObject({ name: "NotSupportedError" });
        expect(w.made).toHaveLength(0);
    });

    it("leaves alone what names no kinds, and what is not a passkey", async () => {
        const w = win();
        keep(true, w);
        const none = asking();
        const password = { password: { id: "a" } };
        await w.credentials.create(none);
        await w.credentials.create(password);
        await w.credentials.create();
        expect(w.made.map(m => m.options)).toEqual([none, password, undefined]);
    });

    it("gives the page its own create back when the step ends", async () => {
        const w = win();
        keep(true, w);
        keep(true, w);
        const held = w.credentials.create.bind(w.credentials);
        keep(false, w);
        expect(w.CredentialsContainer.prototype.create).toBe(w.real);
        await w.credentials.create(asking(ed25519));
        await held(asking(ed25519));
        expect(w.made.map(m => m.options.publicKey.pubKeyCredParams)).toEqual([[ed25519], [ed25519]]);
    });

    it("keeps a wrapper the page put on top, passing through once the step has ended", async () => {
        const w = win();
        keep(true, w);
        const ours = w.CredentialsContainer.prototype.create;
        const theirs = function (o) {
            return ours.call(this, o);
        };
        w.CredentialsContainer.prototype.create = theirs;
        keep(false, w);
        expect(w.CredentialsContainer.prototype.create).toBe(theirs);
        await w.credentials.create(asking(ed25519));
        expect(asked(w)).toEqual([ed25519]);
        keep(true, w);
        await w.credentials.create(asking(ed25519, es256));
        expect(asked(w)).toEqual([es256]);
    });

    it("reaches the frames of the same process and passes by one it may not look into", async () => {
        const inner = win();
        const child = win([inner]);
        const closed = {
            get CredentialsContainer() {
                throw new Error("SecurityError");
            },
        };
        const top = win([closed, child]);
        keep(true, top);
        for (const w of [top, child, inner]) {
            await w.credentials.create(asking(ed25519, es256));
            expect(asked(w)).toEqual([es256]);
        }
    });
});
