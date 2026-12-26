// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A user name step is a sign-in form too (Google, Microsoft and AWS ask for the user name on a page of its own, and
// the password on the next): `signin_notice.js` tells the host the page shows a form when it shows one marked user
// name or email field and no password field, so the pane offers the site's saved sign-ins there. A page with any other
// field, a field not marked as a user name, or a password field, is as before. The page keeps being watched, so the
// password step that replaces the user name step in the same document is reported too.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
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
    vi.useRealTimers();
});

// The listener on a stand-in window, and what it reports.
function install() {
    const reports = [];
    const extra = { agentmuxSignIn: (json) => reports.push(JSON.parse(json)) };
    const win = new Proxy(window, {
        get: (target, key) => (key in extra ? extra[key] : typeof target[key] === "function" ? target[key].bind(target) : target[key]),
        set: (target, key, value) => ((extra[key] = value), true),
    });
    runPageScript(NOTICE, win);
    return reports;
}

const forms = (reports) => reports.filter((r) => r.kind === "form");

describe("a user name step is a sign-in form", () => {
    it("is reported for one field marked as a user name", () => {
        document.body.innerHTML = `<form><input id=u type=text name=identifier autocomplete="username"></form>`;
        expect(forms(install())).toEqual([{ kind: "form" }]);
    });

    it("is reported for one email field", () => {
        document.body.innerHTML = `<form><input type=email name=loginfmt></form>`;
        expect(forms(install())).toHaveLength(1);
    });

    it("is not reported for a text field nothing says is a user name", () => {
        document.body.innerHTML = `<form><input type=text name=q placeholder="Search"></form>`;
        expect(forms(install())).toHaveLength(0);
    });

    it("is not reported when the page has another text field beside it", () => {
        document.body.innerHTML = `<form><input type=email name=email><input type=text name=coupon></form>`;
        expect(forms(install())).toHaveLength(0);
    });

    it("is not reported for a page with no field", () => {
        document.body.innerHTML = `<p>Welcome</p>`;
        expect(forms(install())).toHaveLength(0);
    });

    it("is not the form of a page that shows a password field: that is reported as before, once", () => {
        document.body.innerHTML = `<form><input type=email autocomplete="username"><input type=password autocomplete="current-password"></form>`;
        expect(forms(install())).toEqual([{ kind: "form" }]);
    });

    it("is not reported when a password field is shown for a new password", () => {
        document.body.innerHTML = `<form><input type=email autocomplete="username"><input type=password autocomplete="new-password"></form>`;
        expect(forms(install())).toHaveLength(0);
    });

    it("is reported once, and the password step that follows it in the same document is reported too", () => {
        vi.useFakeTimers();
        document.body.innerHTML = `<form id=f><input id=u type=email autocomplete="username"></form>`;
        const reports = install();
        expect(forms(reports)).toHaveLength(1);
        // The page swaps its user name field for a password field.
        document.getElementById("f").innerHTML = `<input id=p type=password autocomplete="current-password">`;
        return Promise.resolve().then(() => {
            vi.advanceTimersByTime(600);
            expect(forms(reports)).toHaveLength(2);
            // Nothing more is reported afterwards.
            document.getElementById("f").innerHTML += `<span>x</span>`;
            return Promise.resolve().then(() => {
                vi.advanceTimersByTime(600);
                expect(forms(reports)).toHaveLength(2);
            });
        });
    });
});
