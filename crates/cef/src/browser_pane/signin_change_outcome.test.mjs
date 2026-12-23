// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What `signin_notice.js` says came of a password change: whether the page's own form posted it, whether the change
// form went and stayed gone, and what a new document shows. srv confirms a changed password only on these.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const NOTICE = readFileSync(join(here, "signin_notice.js"), "utf8");

beforeAll(() => {
    Element.prototype.getClientRects = function () {
        return this.closest("[hidden]") ? [] : [{}];
    };
});
beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval", "Date"] }));
afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
});

// The listener on a stand-in window, sent the person's own events; gives everything it reported.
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
    new Function("window", NOTICE)(win);
    const fire = (type, init) => {
        const e = { isTrusted: true, defaultPrevented: false, preventDefault: () => {}, stopImmediatePropagation: () => {}, ...init };
        for (const fn of handlers[type] || []) fn(e);
        return e;
    };
    const kinds = () => reports.map((r) => r.kind).filter((k) => k !== "form" && k !== "landed");
    return { fire, reports, kinds, landed: () => reports.filter((r) => r.kind === "landed") };
}

const byId = (id) => document.getElementById(id);
const CHANGE = `<form id=f>
    <input id=old type=password autocomplete="current-password" value="the-old-one">
    <input id=new type=password autocomplete="new-password" value="a-new-password">
    <button id=go>Submit</button>
</form>`;

// The person sends the change form; `prevented` is a page that sends it by script instead of posting it.
function send(l, { prevented = false } = {}) {
    l.fire("pointerdown", { target: byId("go") });
    l.fire("click", { target: byId("go") });
    const submit = l.fire("submit", { target: byId("f") });
    submit.defaultPrevented = prevented;
    vi.advanceTimersByTime(1);
}

describe("how a password change was sent", () => {
    it("says so when the form posts itself", () => {
        document.body.innerHTML = CHANGE;
        const l = install();
        send(l);
        expect(l.kinds()).toEqual(["change", "changeposted"]);
    });

    it("does not say a form posted that the page sends by script", () => {
        document.body.innerHTML = CHANGE;
        const l = install();
        send(l, { prevented: true });
        expect(l.kinds()).toEqual(["change"]);
    });
});

describe("a change form that goes in the same document", () => {
    const sendThen = (change) => {
        document.body.innerHTML = CHANGE;
        const l = install();
        send(l, { prevented: true });
        change();
        return l;
    };

    it("is reported once it has stayed gone", () => {
        const l = sendThen(() => (document.body.innerHTML = "<p>Your password was changed.</p>"));
        vi.advanceTimersByTime(1000);
        expect(l.kinds()).toEqual(["change"]);
        vi.advanceTimersByTime(5000);
        expect(l.kinds()).toEqual(["change", "changeleft"]);
    });

    it("is not reported when the page draws the form again with an error", () => {
        const l = sendThen(() => (document.body.innerHTML = `<p role=alert>Refused.</p>${CHANGE}`));
        vi.advanceTimersByTime(20000);
        expect(l.kinds()).toEqual(["change"]);
    });

    it("is taken back when the form returns after it was reported gone, say a slow refusal behind a spinner", () => {
        const l = sendThen(() => byId("f").setAttribute("hidden", ""));
        vi.advanceTimersByTime(4000);
        byId("f").removeAttribute("hidden");
        byId("f").insertAdjacentHTML("beforebegin", "<p role=alert>Refused.</p>");
        vi.advanceTimersByTime(20000);
        expect(l.kinds()).toEqual(["change", "changeleft", "changeback"]);
    });

    it("is not taken back by a form drawn long after the watch ended", () => {
        const l = sendThen(() => (document.body.innerHTML = "<p>Your password was changed.</p>"));
        vi.advanceTimersByTime(70000);
        document.body.innerHTML = CHANGE;
        vi.advanceTimersByTime(5000);
        expect(l.kinds()).toEqual(["change", "changeleft"]);
    });

    it("is not reported when the page only hides it while it works", () => {
        const l = sendThen(() => byId("f").setAttribute("hidden", ""));
        vi.advanceTimersByTime(2000);
        byId("f").removeAttribute("hidden");
        vi.advanceTimersByTime(20000);
        expect(l.kinds()).toEqual(["change"]);
    });
});

describe("what a new document shows", () => {
    const shows = (html) => {
        document.body.innerHTML = html;
        const l = install();
        vi.advanceTimersByTime(5000);
        return l.landed();
    };

    it("says the change form is back, wherever the site put it", () => {
        expect(shows(`<p role=alert>Refused.</p>${CHANGE}`)).toEqual([{ kind: "landed", form: true, signup: true, ok: true }]);
        expect(shows(`<form><input type=password autocomplete="new-password"></form>`)).toEqual([{ kind: "landed", form: true, signup: true, ok: true }]);
    });

    it("says there is no change form on a success page or a sign-in page", () => {
        expect(shows("<p>Your password was changed.</p>")).toEqual([{ kind: "landed", form: false, signup: false, ok: true }]);
        expect(shows(`<form><input name=user><input type=password autocomplete="current-password"></form>`)).toEqual([
            { kind: "landed", form: false, signup: false, ok: true },
        ]);
    });

    it("is not said by the document the change was sent from, even one still loading then", () => {
        document.body.innerHTML = CHANGE;
        const l = install();
        send(l, { prevented: true });
        vi.advanceTimersByTime(5000);
        expect(l.landed()).toEqual([]);
    });

    it("says the site answered with an error", () => {
        const entries = vi.spyOn(performance, "getEntriesByType").mockReturnValue([{ responseStatus: 500 }]);
        expect(shows("<p>Server error</p>")).toEqual([{ kind: "landed", form: false, signup: false, ok: false }]);
        entries.mockRestore();
    });
});

// A sign-up form with no `autocomplete`: known by its two password fields, the second saying confirm.
const SIGNUP = `<form id=f>
    <input id=email type=email value="alex@example.com">
    <input type=password value="a-made-password">
    <input type=password name="confirm_password" value="a-made-password">
    <button id=go>Create account</button>
</form>`;

describe("a sign-up form that was sent", () => {
    const sendThen = (change, how = { prevented: true }) => {
        document.body.innerHTML = SIGNUP;
        const l = install();
        send(l, how);
        change();
        return l;
    };

    it("says so when the form posts itself", () => {
        const l = sendThen(() => {}, { prevented: false });
        expect(l.kinds()).toEqual(["signup", "changeposted"]);
    });

    it("is not reported gone when the page only hides it for a moment", () => {
        const l = sendThen(() => byId("f").setAttribute("hidden", ""));
        vi.advanceTimersByTime(2000);
        byId("f").removeAttribute("hidden");
        vi.advanceTimersByTime(20000);
        expect(l.kinds()).not.toContain("changeleft");
    });

    it("is reported gone once it has stayed gone, and back if the page draws it again", () => {
        const l = sendThen(() => (document.body.innerHTML = "<p>One moment.</p>"));
        vi.advanceTimersByTime(4000);
        expect(l.kinds()).toContain("changeleft");
        document.body.innerHTML = `<p role=alert>That name is taken.</p>${SIGNUP}`;
        vi.advanceTimersByTime(5000);
        expect(l.kinds()).toContain("changeback");
    });

    it("is what a new document is asked about when it is drawn again there", () => {
        document.body.innerHTML = `<p role=alert>That name is taken.</p>${SIGNUP}`;
        const l = install();
        vi.advanceTimersByTime(5000);
        expect(l.landed()).toEqual([{ kind: "landed", form: false, signup: true, ok: true }]);
    });
});

// A change form often asks for no user name: it is still a change, and the account it names is none.
describe("a change form with no user-name field", () => {
    const unmarked = `<form id=f>
    <input id=old type=password value="the-old-one">
    <input id=new type=password value="a-new-password">
    <input id=again type=password value="a-new-password">
    <button id=go>Submit</button>
</form>`;

    it.each([
        ["marks its fields", CHANGE],
        ["marks nothing", unmarked],
    ])("is reported as a change that names no account when it %s", (_how, html) => {
        document.body.innerHTML = html;
        const l = install();
        send(l);
        expect(l.reports.filter((r) => r.kind === "change")).toMatchObject([{ username: "", password: "a-new-password" }]);
    });
});
