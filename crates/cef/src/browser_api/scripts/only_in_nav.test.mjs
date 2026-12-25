// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// only_in_nav.js, what wait.rs asks a frame once a text was found in it: run as the same text the host sends.
// jsdom has no layout, so an element has a box unless it, or one around it, is `hidden`.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { JSDOM } from "jsdom";
import { describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "only_in_nav.js"), "utf8");
const { window } = new JSDOM("");
window.Element.prototype.getClientRects = function () {
    return this.closest("[hidden]") ? [] : [{}];
};
const onlyInNav = new Function("document", "getComputedStyle", `return (${src});`)(window.document, (e) => window.getComputedStyle(e));
const on = (html, text) => {
    window.document.body.innerHTML = html;
    return onlyInNav(text);
};
const SECRET = "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123";

describe("only_in_nav: is the text only in the page's menu or header?", () => {
    it("says so for a menu, a header and their roles", () => {
        for (const nav of ["<nav>Billing</nav>", "<header>Billing</header>", `<div role="navigation">Billing</div>`, `<div role="banner"><p>Billing</p></div>`]) {
            expect(on(`${nav}<main>Loading</main>`, "Billing"), nav).toBe(true);
        }
    });

    it("is not so once the content has it too, or alone", () => {
        expect(on("<nav>Billing</nav><main><h1>Billing</h1></main>", "Billing")).toBe(false);
        expect(on("<nav>Home</nav><main><h1>Billing</h1></main>", "Billing")).toBe(false);
    });

    it("takes a part's own header as content, and a menu anywhere as a menu", () => {
        expect(on("<nav>Home</nav><article><header>Billing</header></article>", "Billing")).toBe(false);
        expect(on("<main><nav>Billing</nav></main>", "Billing")).toBe(true);
    });

    it("doesn't count what nobody sees", () => {
        expect(on("<nav>Billing</nav><main hidden>Billing</main>", "Billing")).toBe(true);
        expect(on("<nav>Billing</nav><main style='visibility:hidden'>Billing</main>", "Billing")).toBe(true);
    });

    it("reads text as drawn: across elements, spaces and capitals", () => {
        expect(on("<nav>Your billing</nav><main><b>Your</b>\n  <i>billing</i></main>", "YOUR BILLING")).toBe(false);
        expect(on("<nav><b>Your</b>\n  <i>billing</i></nav><main>x</main>", "YOUR BILLING")).toBe(true);
    });

    it("answers the same whatever a place that may hold a secret holds", () => {
        const zones = [(s) => `<code>${s}</code>`, (s) => `<p data-agentmux-vault="v">${s}</p>`, (s) => `<div><span>${s}</span><button>Copy</button></div>`];
        for (const zone of zones) {
            const page = (s) => `<nav>Billing abcDEF</nav><main>${zone(s)}</main>`;
            expect(on(page(SECRET), "abcDEF")).toBe(true);
            expect(on(page("other"), "abcDEF")).toBe(true);
        }
        expect(on(`<nav><code>${SECRET}</code></nav>`, SECRET)).toBe(false);
    });
});
