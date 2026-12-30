// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { drawnPanels, openListRefusal, PRIVATE_SELECTOR } from "./capture-mask";
import { EXIT_COPY_ATTR, keepOverlayAnchor, OVERLAY_SELECTOR, overlayAnchor, setOverlayAnchor } from "./overlay-anchors";

afterEach(() => (document.body.innerHTML = ""));

describe("a list of Vault entries drawn by the system", () => {
    it("refuses the capture while the select inside a private panel has focus", () => {
        document.body.innerHTML = `<div class="setting-vault-key"><select><option>a</option></select></div><select id="other"><option>b</option></select>`;
        const inPanel = document.querySelector(".setting-vault-key select") as HTMLSelectElement;
        inPanel.focus();
        expect(openListRefusal(document.activeElement)).toBe("a list in a private panel may be open");
        (document.getElementById("other") as HTMLSelectElement).focus();
        expect(openListRefusal(document.activeElement)).toBeUndefined();
        expect(openListRefusal(null)).toBeUndefined();
    });

    it("covers a waiting Vault request collapsed in an agent pane, and no other request", () => {
        document.body.innerHTML = `<button class="pane-request-more-item" data-request-source="vault-request">Stripe key</button><button class="pane-request-more-item" data-request-source="vault-use">AWS</button><button class="pane-request-more-item" data-request-source="pane-confirm">Close?</button>`;
        expect([...document.querySelectorAll(PRIVATE_SELECTOR)].map((e) => e.textContent)).toEqual(["Stripe key", "AWS"]);
    });

    it("covers the command palette, which lists Vault entry labels and the words typed to find them", () => {
        document.body.innerHTML = `<div class="command-palette-container">Example login</div>`;
        expect([...document.querySelectorAll(PRIVATE_SELECTOR)].map((e) => e.textContent)).toEqual(["Example login"]);
    });

    it("covers the entry picker and the Settings key field", () => {
        for (const cls of ["job-vault-entry", "setting-vault-key"]) {
            document.body.innerHTML = `<div class="${cls}"></div>`;
            expect(document.querySelectorAll(PRIVATE_SELECTOR)).toHaveLength(1);
        }
    });
});

describe("the command palette, kept in the page while it is closed", () => {
    // The palette as it is kept: `.modal-root[data-closed]` hides it (modal.scss), and its box keeps its size.
    const drawn = (root: string, inside = "") => {
        document.body.innerHTML = `<div class="modal-root" ${root}><div class="modal-panel"><div class="command-palette-container">Example login${inside}</div></div></div>`;
        return drawnPanels(document).length;
    };
    const CLOSED = 'data-closed="" style="visibility: hidden"';

    it("is left out of the mask while it draws nothing", () => {
        expect(drawn(CLOSED, "<ul><li>Example login</li></ul>")).toBe(0);
    });

    it("is masked open", () => {
        expect(drawn("")).toBe(1);
    });

    it("is masked while it is still on screen after being marked closed, as in a fade", () => {
        expect(drawn('data-closed="" style="opacity: 0.4"')).toBe(1);
    });

    it("is masked when hidden by something that does not mark it closed", () => {
        expect(drawn('style="visibility: hidden"')).toBe(1);
    });

    it("is masked when anything in it is made visible again", () => {
        expect(drawn(CLOSED, '<span style="visibility: visible">Example login</span>')).toBe(1);
    });

    it("leaves every other private panel masked, whatever holds it", () => {
        document.body.innerHTML = `<div class="modal-root" ${CLOSED}><div data-agent-hidden="contact-lobby"></div><div data-agent-hidden="ssh-approval"></div><div class="vault-form"></div></div>`;
        expect(drawnPanels(document)).toHaveLength(3);
    });
});

describe("what the other agent captures hide", () => {
    // The selector a pane picture and a recording black out, read from the host's page script.
    const script = readFileSync(resolve(__dirname, "../../../crates/cef/src/browser_api/scripts/query.js"), "utf8");
    const hidden = /__amq_hidden_boxes = [\s\S]*?querySelectorAll\('([^']+)'\)/.exec(script)?.[1];

    it("is hidden from a window picture too", () => {
        expect(hidden).toBe("[data-agent-hidden]");
        document.body.innerHTML = `<div data-agent-hidden="contact-lobby">a request</div><div data-agent-hidden="ssh-approval">a prompt</div><div data-agent-hidden="vault">a Vault</div><div data-agent-hidden="something-new">new</div>`;
        const marked = [...document.querySelectorAll(hidden!)];
        expect(marked).toHaveLength(4);
        expect(marked.filter((e) => !e.matches(PRIVATE_SELECTOR)).map((e) => e.getAttribute("data-agent-hidden"))).toEqual([]);
    });
});

describe("an overlay's anchor", () => {
    it("is the element it was opened for", () => {
        document.body.innerHTML = `<div data-blockid="v1"><button id="b">x</button></div><div id="tip" data-pane-overlay></div>`;
        const tip = document.getElementById("tip")!;
        setOverlayAnchor(tip, document.getElementById("b")!);
        expect(overlayAnchor(tip)?.closest("[data-blockid]")?.getAttribute("data-blockid")).toBe("v1");
    });

    it("stays with the copy left fading out when the overlay closes", () => {
        document.body.innerHTML = `<div data-blockid="v1"><button id="b">x</button></div><div id="menu" data-pane-overlay></div>`;
        const menu = document.getElementById("menu")!;
        setOverlayAnchor(menu, document.getElementById("b")!);
        const copy = menu.cloneNode(true) as HTMLElement;
        copy.removeAttribute("data-pane-overlay");
        keepOverlayAnchor(menu, copy);
        menu.remove();
        document.body.append(copy);
        expect(copy.hasAttribute(EXIT_COPY_ATTR)).toBe(true);
        expect([...document.querySelectorAll(OVERLAY_SELECTOR)]).toEqual([copy]);
        expect(overlayAnchor(copy)?.id).toBe("b");
    });
});
