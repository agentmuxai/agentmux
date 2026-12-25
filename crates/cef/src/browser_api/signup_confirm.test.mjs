// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The fields that take the same strong password as the one the person was offered (`signup_fill.rs`, `CONFIRM_FIELDS`): the
// confirm field of a sign-up, however the page names it, and never a current password or a PIN. The function is cut out of its
// Rust source with `__CURRENT_OF__`, `__SHOWN__` and `__INDEX__` put in, as the host sends it, and called on the offered field. jsdom has no
// layout, so a box is given to every element unless it carries `data-hidden`.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

const source = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "signup_fill.rs"), "utf8");

function constant(name, quote) {
    const found = source.match(new RegExp(`const ${name}: &str =\\s*${quote}([\\s\\S]*?)"#;`));
    if (!found) throw new Error(`${name} is no longer a raw string constant in signup_fill.rs: update this test`);
    return found[1];
}

const SHOWN = constant("SHOWN", 'r#"');
const CURRENT_OF = constant("CURRENT_OF", 'r#"');
const CONFIRM = constant("CONFIRM_FIELDS", 'r#"');
const fn = (index) => new Function(`return (${CONFIRM.replace("__CURRENT_OF__", CURRENT_OF).replace("__SHOWN__", SHOWN).replace("__INDEX__", String(index))});`)();

beforeAll(() => {
    Element.prototype.getClientRects = function () {
        return this.hasAttribute("data-hidden") ? [] : [{}];
    };
});
afterEach(() => {
    document.body.innerHTML = "";
});

/** The ids of every field that takes the same password as the field `id`, in the order the host fills them. */
function takes(id) {
    const offered = document.getElementById(id);
    const found = [];
    for (let i = 0; i < 10; i++) {
        const other = fn(i).call(offered);
        if (!other) break;
        found.push(other.id);
    }
    return found;
}

const page = (html) => {
    document.body.innerHTML = html;
};

describe("the fields that take the generated password with the first", () => {
    it("fills the confirm field of a sign-up marked new-password", () => {
        page(`<form><input id=u name=user><input id=a type=password autocomplete=new-password><input id=b type=password autocomplete=new-password></form>`);
        expect(takes("a")).toEqual(["b"]);
        expect(takes("b")).toEqual(["a"]);
    });

    it("fills the other of two plain password fields, whatever they are called", () => {
        page(`<form><input id=a type=password name=pw><input id=b type=password name=x9></form>`);
        expect(takes("a")).toEqual(["b"]);
    });

    it("fills a confirm field the page names, with no form around it", () => {
        page(`<div><input id=a type=password><input id=b type=password placeholder="Confirm password"></div>`);
        expect(takes("a")).toEqual(["b"]);
        page(`<div><label for=a>Password</label><input id=a type=password><label for=b>Repeat it</label><input id=b type=password></div>`);
        expect(takes("a")).toEqual(["b"]);
        for (const name of ["password2", "retype", "passwordAgain", "verify_password", "re-enter"]) {
            page(`<div><input id=a type=password><input id=b type=password name="${name}"><input id=c type=password name=other></div>`);
            expect(takes("a"), name).toEqual(["b"]);
        }
    });

    it("fills every field after the first in a form with more than two", () => {
        page(`<form><input id=a type=password><input id=b type=password><input id=c type=password></form>`);
        expect(takes("a")).toEqual(["b", "c"]);
    });

    it("never fills the current password of a change, whichever way the form marks the new ones", () => {
        page(`<form><input id=cur type=password autocomplete=current-password><input id=a type=password autocomplete=new-password><input id=b type=password autocomplete=new-password></form>`);
        expect(takes("a")).toEqual(["b"]);
        expect(takes("b")).toEqual(["a"]);
        page(`<form><input id=cur type=password autocomplete=current-password><input id=a type=password><input id=b type=password></form>`);
        expect(takes("a")).toEqual(["b"]);
    });

    it("leaves a password field before the first, with no mark, alone", () => {
        page(`<form><input id=old type=password><input id=a type=password autocomplete=new-password><input id=b type=password name=confirm></form>`);
        expect(takes("a")).toEqual(["b"]);
    });

    it("leaves a PIN or a code alone, as a password field or not", () => {
        page(`<form><input id=a type=password autocomplete=new-password><input id=b type=password name=confirm><input id=pin type=password name=pin></form>`);
        expect(takes("a")).toEqual(["b"]);
        page(`<form><input id=a type=password><input id=pin type=password name=pin></form>`);
        expect(takes("a")).toEqual([]);
        page(`<form><input id=a type=password><input id=code type=password autocomplete=one-time-code></form>`);
        expect(takes("a")).toEqual([]);
        page(`<form><input id=a type=password><input id=n type=password inputmode=numeric maxlength=4></form>`);
        expect(takes("a")).toEqual([]);
        page(`<form><input id=a type=password><input id=b type=text name=confirm><input id=c type=text name=pin></form>`);
        expect(takes("a")).toEqual([]);
        page(`<form><input id=a type=password><input id=b type=password aria-label="Security code"></form>`);
        expect(takes("a")).toEqual([]);
    });

    it("leaves a field the page does not render, and another form's fields, alone", () => {
        page(`<form><input id=a type=password><input id=b type=password data-hidden><input id=c type=password></form>`);
        expect(takes("a")).toEqual(["c"]);
        page(`<form><input id=a type=password autocomplete=new-password></form><form><input id=other type=password></form>`);
        expect(takes("a")).toEqual([]);
    });

    it("does not take an unrelated password field on a page with no form, such as a login's", () => {
        page(`<div><input id=login type=password autocomplete=current-password></div><div><input id=a type=password autocomplete=new-password></div>`);
        expect(takes("a")).toEqual([]);
        page(`<div><input id=other type=password></div><div><input id=a type=password autocomplete=new-password></div><div><input id=more type=password></div>`);
        expect(takes("a")).toEqual([]);
    });

    it("has nothing more to fill when it is the only password field", () => {
        page(`<form><input id=a type=password autocomplete=new-password></form>`);
        expect(takes("a")).toEqual([]);
    });
});
