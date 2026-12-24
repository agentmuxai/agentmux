// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A form the browser would not send is not reported as sent: `signin_notice.js` says nothing when the person clicks a
// submit button or presses Enter and a field fails the form's own checks, so no saved password is changed, confirmed
// or offered on a form that never left the page.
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

// The listener on a stand-in window, sent the person's own events; gives the forms it reported as sent.
function install() {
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
    const fire = (type, init) => {
        const e = { isTrusted: true, preventDefault: () => {}, stopImmediatePropagation: () => {}, ...init };
        for (const fn of handlers[type] || []) fn(e);
    };
    return { fire, sent: () => reports.filter((r) => ["change", "signup", "signin"].includes(r.kind)).map((r) => r.kind) };
}

const byId = (id) => document.getElementById(id);
const changeForm = (form = "", button = "") => `<form ${form}>
    <input id=old type=password autocomplete="current-password" required>
    <input id=new type=password autocomplete="new-password" value="a-new-password">
    <button id=go ${button}>Submit</button>
</form>`;

describe("a form the browser would refuse is not reported as sent", () => {
    it("reports a password change whose fields all pass", () => {
        document.body.innerHTML = changeForm();
        byId("old").value = "the old one";
        const l = install();
        l.fire("click", { target: byId("go") });
        expect(l.sent()).toEqual(["change"]);
    });

    it("says nothing on the submit button while a field fails", () => {
        document.body.innerHTML = changeForm();
        const l = install();
        l.fire("click", { target: byId("go") });
        expect(l.sent()).toEqual([]);
    });

    it("says nothing on Enter while a field fails", () => {
        document.body.innerHTML = changeForm();
        const l = install();
        l.fire("keydown", { key: "Enter", target: byId("new") });
        expect(l.sent()).toEqual([]);
    });

    it("reports once the failing field is filled in", () => {
        document.body.innerHTML = changeForm();
        const l = install();
        l.fire("click", { target: byId("go") });
        byId("old").value = "the old one";
        l.fire("click", { target: byId("go") });
        expect(l.sent()).toEqual(["change"]);
    });

    it("reports a form or a button that turns the browser's checks off", () => {
        for (const html of [changeForm("novalidate"), changeForm("", "formnovalidate")]) {
            document.body.innerHTML = html;
            const l = install();
            l.fire("click", { target: byId("go") });
            expect(l.sent()).toEqual(["change"]);
        }
    });

    it("reports a button the page's own script sends the form with, which the browser never checks", () => {
        document.body.innerHTML = changeForm("", "type=button");
        const l = install();
        l.fire("click", { target: byId("go") });
        expect(l.sent()).toEqual(["change"]);
    });

    it("holds for a sign-in form too", () => {
        document.body.innerHTML = `<form><input type=email autocomplete=username required><input type=password autocomplete=current-password value=x><button id=go>Sign in</button></form>`;
        const l = install();
        l.fire("click", { target: byId("go") });
        expect(l.sent()).toEqual([]);
    });
});
