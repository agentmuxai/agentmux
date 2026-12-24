// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A page may send its form from a button of its own, not a submit button: `signin_notice.js` takes a click on one for
// a send by its words, and by more words ("Change password", "Save changes") where a new password is typed.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { runPageScript, stopPageScripts } from "./run_page_script.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const NOTICE = readFileSync(join(here, "signin_notice.js"), "utf8");

beforeAll(() => {
    Element.prototype.getClientRects = function () {
        return [{}];
    };
});
afterEach(() => {
    stopPageScripts();
    document.body.innerHTML = "";
});

// The listener on a stand-in window, sent the person's click on `#go`; gives the forms it reported as sent.
function click(html) {
    document.body.innerHTML = html;
    const handlers = {};
    const reports = [];
    const extra = {
        addEventListener: (type, fn) => (handlers[type] ||= []).push(fn),
        agentmuxSignIn: (json) => reports.push(JSON.parse(json)),
    };
    const win = new Proxy(window, {
        get: (target, key) => (key in extra ? extra[key] : typeof target[key] === "function" ? target[key].bind(target) : target[key]),
        set: (target, key, value) => ((extra[key] = value), true),
    });
    runPageScript(NOTICE, win);
    const e = { isTrusted: true, target: document.getElementById("go"), preventDefault: () => {}, stopImmediatePropagation: () => {} };
    for (const fn of handlers.click || []) fn(e);
    return reports.filter((r) => ["change", "signup", "signin"].includes(r.kind)).map((r) => r.kind);
}

const change = (button, value = "a-new-password") => `<form>
    <input type=password autocomplete="current-password" value="the-old-one">
    <input type=password autocomplete="new-password" value="${value}">
    ${button}
</form>`;
const signup = (button) => `<form><input type=email value="pat@example.test"><input type=password autocomplete="new-password" value="a-new-password">${button}</form>`;

describe("a script's own button that sends a new password", () => {
    for (const button of [
        `<button id=go type=button>Change password</button>`,
        `<button id=go type=button>Update password</button>`,
        `<button id=go type=button>Save changes</button>`,
        `<div id=go role=button>Set password</div>`,
        `<input id=go type=button value="Reset password">`,
    ]) {
        it(`reports one password change for ${button}`, () => {
            expect(click(change(button))).toEqual(["change"]);
        });
    }

    it("reports a sign-up sent by a role=button or a Get started button", () => {
        expect(click(signup(`<div id=go role=button>Create account</div>`))).toEqual(["signup"]);
        expect(click(signup(`<button id=go type=button>Get started</button>`))).toEqual(["signup"]);
    });

    it("says nothing while no new password is typed, or for a button that sends nothing", () => {
        expect(click(change(`<button id=go type=button>Change password</button>`, ""))).toEqual([]);
        expect(click(change(`<button id=go type=button>Show password</button>`))).toEqual([]);
        expect(click(change(`<button id=go type=reset>Reset</button>`))).toEqual([]);
        expect(click(`<form><input type=password autocomplete="current-password" value="x"><button id=go type=button>Save</button></form>`)).toEqual([]);
    });
});
