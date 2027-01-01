// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The two places that decide whether a password field is for a NEW password must agree (#47578, #6761):
// the page's listener (`signin_notice.js`, `newPasswordField`, which offers the person a strong password
// when they focus the field) and the probe an agent's `signup_probe` runs on the field it names
// (`browser_api/signup_probe.rs`, `probe_js`). Rust only checks that both hold the same two word lists;
// this runs both, as the text the host sends, on the same forms, and says where they part.
//
// `newPasswordField` is private to the listener's closure, so it is reached the way the page reaches it:
// the listener is installed on a stand-in window and sent a trusted `focusin` for the field; it answers
// with a `newpassword` report when it takes the field for a new one. The probe is cut out of its Rust
// source, with the shared `VISIBLE` and `SHOWN` snippets put in, and called on the field. jsdom has no
// layout, so a box is given to every element unless it carries `data-hidden`.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { runPageScript, stopPageScripts } from "./run_page_script.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const read = (path) => readFileSync(join(here, path), "utf8");

const NOTICE = read("signin_notice.js");

function snippet(file, name) {
    const found = read(file).match(new RegExp(`const ${name}: &str = r#"([\\s\\S]*?)"#;`));
    if (!found) throw new Error(`${name} is no longer a raw string constant in ${file}: update this test`);
    return found[1];
}

const CURRENT_OF = snippet("../browser_api/signup_fill.rs", "CURRENT_OF");

// The test a field passes to take a saved password by its ref, as the host sends it.
function namedSource() {
    const found = read("../browser_api/signin_named.rs").match(/r#"(function \(\) \{\{[\s\S]*?\}\})"#/);
    if (!found) throw new Error("current_password_js is no longer one raw string in signin_named.rs: update this test");
    return found[1]
        .replaceAll("{{", "{")
        .replaceAll("}}", "}")
        .replace("{VISIBLE}", snippet("../browser_api/signin_fill.rs", "VISIBLE"))
        .replace("{SHOWN}", snippet("../browser_api/signup_fill.rs", "SHOWN"))
        .replace("{CURRENT_OF}", CURRENT_OF);
}

// The probe's `format!` raw string, as the JavaScript the host sends.
function probeSource() {
    const found = read("../browser_api/signup_probe.rs").match(/r#"(function \(\) \{\{[\s\S]*?\}\})"#/);
    if (!found) throw new Error("probe_js is no longer one raw string in signup_probe.rs: update this test");
    return found[1]
        .replaceAll("{{", "{")
        .replaceAll("}}", "}")
        .replace("{VISIBLE}", snippet("../browser_api/signin_fill.rs", "VISIBLE"))
        .replace("{SHOWN}", snippet("../browser_api/signup_fill.rs", "SHOWN"))
        .replace("{CURRENT_OF}", CURRENT_OF);
}
const probeFn = new Function(`return (${probeSource()});`)();

// The filler's scripts for the fields that take the same password as the one offered.
const CONFIRM = snippet("../browser_api/signup_fill.rs", "CONFIRM_FIELDS").replace("__CURRENT_OF__", CURRENT_OF).replace("__SHOWN__", snippet("../browser_api/signup_fill.rs", "SHOWN"));
const alsoFilled = (el) => {
    const found = [];
    for (let index = 0; index < 3; index++) {
        const next = new Function(`return (${CONFIRM.replace("__INDEX__", String(index))});`)().call(el);
        if (!next) break;
        found.push(next.id);
    }
    return found;
};

beforeAll(() => {
    const hidden = (el) => el.hasAttribute("data-hidden");
    Element.prototype.getClientRects = function () {
        return hidden(this) ? [] : [{}];
    };
    Element.prototype.getBoundingClientRect = function () {
        return hidden(this) ? { width: 0, height: 0 } : { width: 200, height: 24 };
    };
});
afterEach(() => {
    stopPageScripts();
    document.body.innerHTML = "";
});

// The listener, installed on a stand-in window that keeps what it listens for and what it reports.
function listener() {
    const handlers = new Map();
    const reports = [];
    const extra = {
        addEventListener: (type, fn) => handlers.set(type, fn),
        agentmuxSignIn: (json) => reports.push(JSON.parse(json)),
    };
    const win = new Proxy(window, {
        get: (target, key) => (key in extra ? extra[key] : typeof target[key] === "function" ? target[key].bind(target) : target[key]),
        set: (target, key, value) => ((extra[key] = value), true),
    });
    runPageScript(NOTICE, win);
    return (el) => {
        reports.length = 0;
        handlers.get("focusin")({ isTrusted: true, target: el });
        return reports.some((r) => r.kind === "newpassword");
    };
}

const field = (id) => document.getElementById(id);
const probe = (id) => probeFn.call(field(id));

// Each case: the page, and per field: is it for a new password, and does the probe call the form a change.
const CASES = [
    {
        name: "a field marked new-password",
        html: `<form><input id=u type=text name=user><input id=pw type=password autocomplete="new-password"></form>`,
        fields: { pw: { fresh: true }, u: { fresh: false } },
    },
    {
        name: "the mark is read in any case",
        html: `<form><input id=pw type=password autocomplete="NEW-PASSWORD"></form>`,
        fields: { pw: { fresh: true } },
    },
    {
        name: "two passwords, the second says confirm: the first is the new one",
        html: `<form><input id=pw type=password name=password><input id=pw2 type=password name=password_confirm></form>`,
        fields: { pw: { fresh: true }, pw2: { fresh: false } },
    },
    {
        name: "two passwords, the second says nothing of confirming",
        html: `<form><input id=pw type=password name=password><input id=pw2 type=password name=second></form>`,
        fields: { pw: { fresh: false }, pw2: { fresh: false } },
    },
    {
        name: "one password and a Create account button in its form",
        html: `<form><input id=pw type=password><button>Create account</button></form>`,
        fields: { pw: { fresh: true } },
    },
    {
        name: "one password and a Sign up submit input in its form",
        html: `<form><input id=pw type=password><input type=submit value="Sign up"></form>`,
        fields: { pw: { fresh: true } },
    },
    {
        name: "one password and a Sign in button: a sign-in",
        html: `<form><input id=pw type=password><button>Sign in</button></form>`,
        fields: { pw: { fresh: false } },
    },
    {
        name: "a form with a current-password field is a change, whatever else it holds",
        html: `<form><input id=cur type=password autocomplete="current-password"><input id=pw type=password autocomplete="new-password"><input id=pw2 type=password autocomplete="new-password"></form>`,
        // The probe refuses the current-password field itself; asked about either new one it says it is a change.
        fields: { cur: { fresh: false, change: false }, pw: { fresh: false, change: true }, pw2: { fresh: false, change: true } },
    },
    {
        name: "no form: the page's one password and a Create account button",
        html: `<input id=pw type=password><button>Create account</button>`,
        fields: { pw: { fresh: false } },
    },
    {
        name: "a hidden confirmation field is not counted",
        html: `<form><input id=pw type=password><input id=pw2 type=password name=confirm data-hidden><button>Join</button></form>`,
        fields: { pw: { fresh: true } },
    },
    {
        name: "a hidden current-password field does not make a change",
        html: `<form><input id=cur type=password autocomplete="current-password" data-hidden><input id=pw type=password autocomplete="new-password"></form>`,
        fields: { pw: { fresh: true } },
    },
    // A change form that marks nothing: told by its shape and by what its fields are called.
    {
        name: "three unmarked passwords, the third not a second confirmation of the first: a change",
        html: `<form><input id=cur type=password name=a><input id=pw type=password name=b><input id=pw2 type=password name=c_confirm></form>`,
        fields: { cur: { fresh: false }, pw: { fresh: false, change: true }, pw2: { fresh: false, change: true } },
    },
    {
        name: "Old password and New password labels: a change",
        html: `<form><label for=cur>Old password</label><input id=cur type=password><label for=pw>New password</label><input id=pw type=password></form>`,
        fields: { cur: { fresh: false }, pw: { fresh: false, change: true } },
    },
    {
        name: "a field named for the current password: a change",
        html: `<form><input id=cur type=password name=currentPassword><input id=pw type=password name=password><input id=pw2 type=password name=confirmation></form>`,
        fields: { cur: { fresh: false }, pw: { fresh: false, change: true } },
    },
    {
        name: "a second field called new, not a confirmation: a change",
        html: `<form><input id=cur type=password name=password><input id=pw type=password placeholder="New password"></form>`,
        fields: { cur: { fresh: false }, pw: { fresh: false, change: true } },
    },
    // Sign-ups that must stay sign-ups.
    {
        name: "New password and Confirm new password: not a change",
        html: `<form><label for=pw>New password</label><input id=pw type=password><label for=pw2>Confirm new password</label><input id=pw2 type=password></form>`,
        fields: { pw: { fresh: true }, pw2: { fresh: false } },
    },
    {
        name: "a password, its confirmation and a PIN: not a change",
        html: `<form><input id=pw type=password autocomplete="new-password"><input id=pw2 type=password name=confirm><input id=pin type=password name=pin></form>`,
        fields: { pw: { fresh: true } },
    },
    {
        name: "a password, its confirmation and another password: not a change",
        html: `<form><input id=pw type=password autocomplete="new-password"><input id=pw2 type=password name=confirm><input id=other type=password name=trading></form>`,
        fields: { pw: { fresh: true } },
    },
];

describe("a field for a new password: the page's listener and the agent's probe agree", () => {
    for (const { name, html, fields } of CASES) {
        it(name, () => {
            document.body.innerHTML = html;
            const listens = listener();
            for (const [id, want] of Object.entries(fields)) {
                const isPassword = field(id).type === "password";
                const heard = listens(field(id));
                const answer = isPassword ? probe(id) : { error: "not a password field" };
                // A change form is not a sign-up: the listener offers nothing on focus there, and the probe answers
                // `change: true` with the field for the new password rather than taking the named field for a new one.
                const probed = answer.change !== true && typeof answer.field === "string" && answer.field.length > 0;
                expect(probed, `${id}: the probe and the listener must agree`).toBe(heard);
                expect({ id, fresh: heard }).toEqual({ id, fresh: want.fresh });
                expect({ id, change: answer.change === true }).toEqual({ id, change: want.change === true });
            }
        });
    }

    it("a saved password goes by ref into the current field only", () => {
        const takes = (id) => new Function(`return (${namedSource()});`)().call(field(id));
        const forms = [
            `<form><input id=cur type=password autocomplete="current-password"><input id=pw type=password autocomplete="new-password"><input id=pw2 type=password></form>`,
            `<form><input id=cur type=password><input id=pw type=password><input id=pw2 type=password></form>`,
        ];
        for (const html of forms) {
            document.body.innerHTML = html;
            expect([takes("cur"), takes("pw"), takes("pw2")]).toEqual([true, false, false]);
        }
        document.body.innerHTML = `<form><input id=pw type=password></form>`;
        expect(takes("pw")).toBe(true);
        document.body.innerHTML = `<form><input id=pw type=password autocomplete="new-password"></form>`;
        expect(takes("pw")).toBe(false);
    });

    it("the listener holds the filler's rule for the current field, word for word", () => {
        const flat = (text) => text.replace(/\s+/g, " ");
        expect(flat(NOTICE)).toContain(flat(CURRENT_OF));
    });

    it("the probe marks the field it takes for new, and only that one", () => {
        document.body.innerHTML = `<form><input id=pw type=password autocomplete="new-password"></form><form><input id=pw2 type=password autocomplete="new-password"></form>`;
        const first = probe("pw");
        const second = probe("pw2");
        expect(first.field).toBeTruthy();
        expect(second.field).toBeTruthy();
        expect(field("pw").hasAttribute("data-agentmux-signup")).toBe(false);
        expect(field("pw2").getAttribute("data-agentmux-signup")).toBe(second.field);
    });

    it("in a password change the probe marks the form's field for the new password, never the current one", () => {
        document.body.innerHTML = `<form><input id=cur type=password autocomplete="current-password"><input id=pw type=password><input id=pw2 type=password></form>`;
        expect(probe("cur").error).toMatch(/current/);
        const answer = probe("pw2");
        expect(answer.change).toBe(true);
        expect(answer.field).toBeTruthy();
        expect(field("pw").getAttribute("data-agentmux-signup")).toBe(answer.field);
        expect(field("cur").hasAttribute("data-agentmux-signup")).toBe(false);
        expect(field("pw2").hasAttribute("data-agentmux-signup")).toBe(false);
    });

    it("in an unmarked change form neither the probe nor the filler puts the new password in the current field", () => {
        document.body.innerHTML = `<form><input id=cur type=password name=oldPassword><input id=pw type=password name=password></form>`;
        expect(probe("cur").error).toMatch(/current/);
        expect(probe("pw").change).toBe(true);
        expect(alsoFilled(field("pw"))).toEqual([]);
        document.body.innerHTML = `<form><input id=cur type=password><input id=pw type=password><input id=pw2 type=password></form>`;
        expect(alsoFilled(field("pw"))).toEqual(["pw2"]);
    });

    it("the probe refuses a field the person cannot see, as the listener never offers one", () => {
        document.body.innerHTML = `<form><input id=pw type=password autocomplete="new-password" data-hidden></form>`;
        expect(probe("pw").error).toMatch(/isn't visible/);
    });
});
