// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// read_guard.js, what read_script.rs puts in a reading script's world: run as the same text the host sends. That the browser
// stops a script that would change something is tested against the real browser (scripts/browser-look).
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { JSDOM } from "jsdom";
import { beforeEach, describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "read_guard.js"), "utf8");
let window, fields;
const KEY = "mAde-Up_0nce-4f8Zq2Lr7Vx";

/** The page `html` with the guard in it, under the name `check`. */
function guard(html, before = () => {}) {
    window = new JSDOM(html, { url: "https://shop.example/", runScripts: "outside-only" }).window;
    window.opener = {};
    before(window.document);
    ({ fields } = window.eval(`(${src})("check")`));
}
/** The words of the page that could be a key, by the kind of place they are in. */
const told = () => {
    const { words, beside, held, named } = window.checklook.keys();
    return Object.fromEntries(Object.entries({ words, beside, held, named: named ?? [] }).filter(([, list]) => list.length).map(([kind, list]) => [kind, [...list]]));
};
/** All of them. */
const words = () => [...new Set(Object.values(told()).flat())];
/** What the host does when it says yes to the fields. */
const allow = () => window.eval(`(${src})("check", true)`);
const run = (script) => {
    if (!window.check) allow();
    return window.eval(`check();\n${script}`);
};

beforeEach(() => guard("<p id=a>text</p><iframe id=f></iframe><input name=q>"));

describe("read_guard: what a reading script can't get at", () => {
    it.each(["document.cookie", "localStorage.length", "sessionStorage", "opener"])("%s", (read) => {
        expect(() => run(read)).toThrow("a reading script can't use");
    });

    it("closes them in a frame of the page too, also by the frame's own getter", () => {
        for (const read of [
            "f.contentDocument.cookie",
            "window[0].localStorage",
            `Object.getOwnPropertyDescriptor(window[0].Document.prototype, "cookie").get.call(document)`,
        ]) {
            expect(() => run(read), read).toThrow("a reading script can't use");
        }
    });

    it("lets the text of the page be read", () => {
        expect(run(`document.querySelector("#a").textContent`)).toBe("text");
    });
});

describe("read_guard: the check in the same step as the script", () => {
    it("stops when a frame was added after the page was prepared", () => {
        window.document.body.append(window.document.createElement("iframe"));
        expect(() => run("1")).toThrow("the page changed");
    });

    it("stops when a field was filled after the page was prepared, and goes on for one that was looked at", () => {
        window.document.querySelector("input").value = "made-up";
        expect(() => run("1")).toThrow("the page changed");
        guard("<input name=q value=made-up>");
        allow();
        expect(run("1")).toBe(1);
    });

    describe("a field that was looked at and has become another kind of field", () => {
        const HTML = `<b id=by>City</b><label id=plain>City <input name=q value=made-up aria-labelledby=by></label><label id=other>Card number </label>
                      <iframe></iframe><div></div>`;
        const inner = (doc) => {
            doc.querySelector("iframe").contentDocument.body.innerHTML = "<input name=q value=made-up>";
            doc.querySelector("div").attachShadow({ mode: "open" }).innerHTML = "<input name=q value=made-up>";
        };
        const $ = (selector) => window.document.querySelector(selector);
        const TURNS = [
            ["its type", () => ($("input").type = "password")],
            ["its name", () => $("input").setAttribute("name", "api_key")],
            ["a new attribute", () => $("input").setAttribute("autocomplete", "one-time-code")],
            ["its label's text", () => ($("#plain").firstChild.data = "Card number")],
            ["the text it is named by", () => ($("#by").textContent = "Card number")],
            ["the label it is in", () => $("#other").append($("input"))],
            ["its type, in a frame", () => ($("iframe").contentDocument.querySelector("input").type = "password")],
            ["its type, in a shadow root", () => ($("div").shadowRoot.querySelector("input").type = "password")],
        ];

        it.each(TURNS)("stops the script: %s", (_, turn) => {
            guard(HTML, inner);
            allow();
            expect(run("1")).toBe(1);
            turn();
            expect(() => run("1")).toThrow("the page changed");
        });

        it.each(TURNS)("also when it did before the host had said yes: %s", (_, turn) => {
            guard(HTML, inner);
            turn();
            allow();
            expect(() => run("1")).toThrow("the page changed");
        });
    });

    it("goes on when a field only looks different or holds something else", () => {
        guard("<textarea name=note style='height: 20px'>made-up</textarea>");
        allow();
        const el = window.document.querySelector("textarea");
        el.style.height = "44px";
        el.className = "grown";
        el.setAttribute("data-rows", "3");
        el.value = "typed on";
        expect(run("1")).toBe(1);
    });

    it("goes on when a chosen dropdown gets more entries, and stops when it has become another one", () => {
        guard("<label id=l>Town <select name=town><option>A<option>B</select></label>", (doc) => (doc.querySelector("select").selectedIndex = 1));
        allow();
        const list = window.document.querySelector("select");
        list.append(new window.Option("Card number"));
        expect(run("1")).toBe(1);
        list.name = "cc-exp-month";
        expect(() => run("1")).toThrow("the page changed");
    });

    it("is of functions that never ran before: nothing of the page is looked at when the host says yes", () => {
        guard("<input name=q value=made-up>");
        const { querySelectorAll } = window.Document.prototype;
        window.Document.prototype.querySelectorAll = () => {
            throw new Error("looked");
        };
        allow();
        window.Document.prototype.querySelectorAll = querySelectorAll;
        expect(run("1")).toBe(1);
    });

    it("can't be taken away by a function the script declares", () => {
        window.document.body.append(window.document.createElement("iframe"));
        expect(() => run("function Set(){ return { has: () => true, add() {} } }\nfunction Error(){}\n1")).toThrow("the page changed");
        expect(() => run("function check(){}\n1")).toThrow();
    });
});

describe("read_guard: the script's answer", () => {
    const answer = (script) => JSON.parse(run(`check.answer(${script})`));

    it("is text, whatever the script gave", () => {
        for (const [script, kind, text] of [
            ["() => 'a \"b\"'", "string", 'a "b"'],
            ["() => ({ a: [1, 'b', null], c: undefined })", "object", '{"a":[1,"b",null]}'],
            ["() => [1]", "array", "[1]"],
            ["() => null", "null", "null"],
            ["() => {}", "undefined", "undefined"],
            ["() => 0 / 0", "number", "NaN"],
            ["() => 10n", "bigint", "10"],
            ["() => Symbol('q')", "symbol", "Symbol(q)"],
            ["() => ({ toJSON: () => undefined })", "object", "object"],
        ]) {
            expect(answer(script), script).toEqual(["value", kind, text]);
        }
        expect(answer("() => 'x'.repeat(200000)")[2]).toHaveLength(80_000);
    });

    it("holds no half of a pair, from the page or by the cut", () => {
        expect(answer("() => 'a\\ud83d'")[2]).toBe("a\ufffd");
        const cut = answer("() => 'x' + '\\u{1f600}'.repeat(50000)")[2];
        expect([cut.length, cut.at(-1), cut.isWellFormed()]).toEqual([80_000, "\ufffd", true]);
        expect(answer("() => { throw '\\ude00' }")).toEqual(["threw", "", "\ufffd"]);
    });

    it("lets nothing out when the answer throws while its kind is told", () => {
        const proxy = "new Proxy({}, { getPrototypeOf() { throw 1 } })";
        expect(answer(`() => ${proxy}`)).toEqual(["stopped", "unsendable", ""]);
        expect(answer("() => { const { proxy, revoke } = Proxy.revocable([], {}); revoke(); return proxy }")).toEqual(["stopped", "unsendable", ""]);
    });

    it("runs what the answer does while it is made into text before it ends", () => {
        for (const script of [
            "() => Object.create(null, { a: { enumerable: true, get: () => { window.ran = 1; return 2 } } })",
            "() => ({ toJSON() { window.ran = 1 } })",
            "() => { throw Object.create(null, { message: { get: () => { window.ran = 1 } } }) }",
            "() => { throw { toString() { window.ran = 1; return 'x' } } }",
        ]) {
            // In one step: the text is there, and nothing of the script's is left that could still run.
            expect(run(`delete window.ran; const text = check.answer(${script}); [typeof text, window.ran]`), script).toEqual(["string", 1]);
        }
    });

    it("tells what the script threw, a promise, and what can't be sent", () => {
        expect(answer("() => null.x")[2]).toMatch(/^TypeError: /);
        expect(answer("() => { throw 'made-up' }")).toEqual(["threw", "", "made-up"]);
        expect(answer("() => { throw null }")).toEqual(["threw", "", "null"]);
        expect(answer("() => { throw { get message() { throw 1 } } }")).toEqual(["threw", "", "the script failed"]);
        expect(answer("() => Promise.resolve(1)")).toEqual(["stopped", "promise", ""]);
        expect(answer("() => { const a = {}; a.a = a; return a }")).toEqual(["stopped", "unsendable", ""]);
    });

    it("can't be made by functions the script declares", () => {
        expect(answer("() => { function String() { return {} } const JSON = 1; return 7 }")).toEqual(["value", "number", "7"]);
    });
});

describe("read_guard: the fields it answers", () => {
    it("are those that hold something, with what tells their kind and never what they hold", () => {
        guard(`<label>Password <input type=password name=pw value=made-up-secret></label><input name=empty><input type=checkbox value=on>
               <textarea aria-label=Note>made-up-note</textarea><input type=hidden name=token value=made-up-token>`);
        expect(fields.map((f) => f.localName)).toEqual(["input", "textarea", "input"]);
        expect(fields[0]).toEqual({ localName: "input", attributes: ["type", "password", "name", "pw"], label: "Password" });
        expect(fields[1].label).toBe("Note");
        expect(JSON.stringify(fields)).not.toMatch(/made-up/);
    });

    it("are a dropdown when something in it was chosen, without the texts of its entries", () => {
        const month = (options) => `<label>Expiry <select name=cc-exp-month>${options}</select></label>`;
        const choose = (at) => (doc) => (doc.querySelector("select").selectedIndex = at);
        guard(month("<option>01<option>07"));
        expect(fields).toEqual([]);
        guard(month("<option disabled>Month<option>01"));
        expect(fields).toEqual([]);
        guard(month("<option value=''>Month<option>01"), choose(0));
        expect(fields).toEqual([]);
        for (const [options, before] of [["<option>01<option>07", choose(1)], ["<option selected>01<option>07"]]) {
            guard(month(options), before);
            expect(fields).toEqual([{ localName: "select", attributes: ["name", "cc-exp-month"], label: "Expiry", listed: false }]);
        }
    });

    it("are a radio button, a checkbox and a dropdown on which the page wrote six digits or more, chosen or not", () => {
        for (const html of [
            "<input type=radio name=n value=4111111111111111>",
            "<input type=checkbox name=n value='12-34-56' checked>",
            "<input type=radio name=n value=C01X00T47>",
        ]) {
            guard(html);
            expect(fields, html).toHaveLength(1);
        }
        for (const html of ["<input type=checkbox name=password checked>", "<input type=radio name=n value=12345 checked>", "<input type=range name=n max=999999 value=123456>", "<input type=submit name=n value=123456>", "<select name=n><option>12345<option>2027</select>"]) {
            guard(html);
            expect(fields, html).toEqual([]);
        }
        guard("<select name=n><option>none<option value=123456>one</select>");
        expect(fields).toEqual([{ localName: "select", attributes: ["name", "n"], label: "", listed: true }]);
        guard("<select name=n><option>none<option value=123456 selected>one</select>");
        expect(fields).toEqual([{ localName: "select", attributes: ["name", "n"], label: "", listed: false }]);
    });

    it("are found in a template", () => {
        guard("<template><input type=password name=pw value=made-up></template>");
        expect(fields.map((f) => f.localName)).toEqual(["input"]);
    });

    it("are found in a frame and in a shadow root", () => {
        guard("<iframe></iframe><div></div>", (doc) => {
            doc.querySelector("iframe").contentDocument.body.innerHTML = "<input name=in-frame value=x>";
            doc.querySelector("div").attachShadow({ mode: "open" }).innerHTML = "<input name=in-shadow value=x>";
        });
        expect(fields.map((f) => f.attributes[1]).sort()).toEqual(["in-frame", "in-shadow"]);
    });
});

describe("read_guard: the words it answers that could be a key", () => {
    it("are those in code, in a read-only field and beside a Copy button, drawn or not", () => {
        for (const html of [`<code>${KEY}</code>`, `<pre hidden>id ${KEY}</pre>`, `<input readonly value=${KEY} hidden>`, `<div><i>${KEY}</i><p><button title=Copy></button></p></div>`, `<template><samp>${KEY}</samp></template>`]) {
            guard(html);
            expect(words(), html).toEqual([KEY]);
        }
    });

    it("are told by where they are, as only the host knows what is drawn", () => {
        const places = [
            ["words", `<code>${KEY}</code>`],
            ["words", `<pre hidden>${KEY}</pre>`],
            ["words", `<div><i>${KEY}</i> <button>Copy</button></div>`],
            ["beside", `<div><i>${KEY}</i> <button>Reveal</button></div>`],
            ["beside", `<div><i hidden>${KEY}</i> <button aria-label="Show key"></button></div>`],
            ["held", `<input readonly value=${KEY}>`],
            ["held", `<template><code>${KEY}</code></template>`],
            ["held", `<div><i data-k=${KEY}></i><button>Copy</button></div>`],
            ["held", `<div><i data-k=${KEY}></i><button>Reveal</button></div>`],
            ["held", `<div><i></i><made-copy-button text=${KEY}></made-copy-button></div>`],
            ["held", `<div><i></i><template>${KEY}</template><button>Copy</button></div>`],
            ["named", `<div><i data-testid=${KEY}></i><button>Copy</button></div>`],
            ["named", `<div><i data-cy=${KEY}></i><button>Reveal</button></div>`],
            ["named", `<template><div><i data-qa=${KEY}></i><button>Copy</button></div></template>`],
            ["named", `<div><i></i><made-copy-button data-test=${KEY}></made-copy-button></div>`],
        ];
        for (const [kind, html] of places) {
            guard(html);
            expect(told(), html).toEqual({ [kind]: [KEY] });
        }
        guard(`<code>${KEY}</code><template><code>${KEY}</code></template>`);
        expect(told()).toEqual({ words: [KEY], held: [KEY] });
    });

    it("are no style text, no dropdown's entries and nothing beside a Showcase link, for a Reveal or Show button", () => {
        for (const html of [`<div><style>${KEY}</style><button>Show</button></div>`, `<div><select hidden><option>${KEY}</select><button>Show</button></div>`, `<div><i hidden>${KEY}</i><a>Showcase</a></div>`]) {
            guard(html);
            expect(told(), html).toEqual({});
        }
    });

    it("are those a button holds for itself, or an element beside it, in data attributes and values", () => {
        for (const html of [`<div><i></i><button data-clipboard-text=${KEY}>Copy</button></div>`, `<div><i></i><clipboard-copy value=${KEY} aria-label=Copy></clipboard-copy></div>`, `<div><b data-k=${KEY}></b><button>Reveal</button></div>`, `<div><input type=hidden value=${KEY}><button>Show</button></div>`, `<div><b data-k='{"id":7,"text":"${KEY}"}'></b><button>Copy</button></div>`]) {
            guard(html);
            expect(words(), html).toEqual([KEY]);
        }
        for (const html of [`<p data-k=${KEY}>text</p>`, `<div><b class=${KEY} id=${KEY}></b><button>Copy</button></div>`, `<div><a data-k=/made-up/Some/pages/22980/card>a</a><style data-k=${KEY}></style><button>Copy</button></div>`]) {
            guard(html);
            expect(words(), html).toEqual([]);
        }
    });

    it("are those in every data attribute, and the names that tests know an element by apart from them", () => {
        for (const name of ["data-testid", "data-test-id", "data-test", "data-test-selector", "data-cy", "data-qa"]) {
            guard(`<div><i ${name}=made-up-name-of-a-button></i><button>Copy</button></div>`);
            expect(told(), name).toEqual({ named: ["made-up-name-of-a-button"] });
        }
        for (const name of ["data-test-made-up", "data-testing", "data-cymade-up", "data-qa-made-up", "data-made-up-test"]) {
            guard(`<div><i ${name}=${KEY}></i><button>Copy</button></div>`);
            expect(told(), name).toEqual({ held: [KEY] });
        }
    });

    it("are those of a button alone in a shadow root or a template, and of what is beside it there", () => {
        for (const inside of [`<button data-k=${KEY}>Copy</button>`, `<p><button data-k=${KEY}>Show</button></p>`, `<i>${KEY}</i> <button>Copy</button>`]) {
            guard(`<template>${inside}</template>`);
            expect(words(), inside).toEqual([KEY]);
            guard("<div></div>", (doc) => (doc.querySelector("div").attachShadow({ mode: "open" }).innerHTML = inside));
            expect(words(), inside).toEqual([KEY]);
        }
    });

    it("are those that an element named for copying holds, and one whose shadow root a Copy, Reveal or Show button is in", () => {
        const holding = (tag, value, mode, inside) => {
            guard(`<div><i></i><${tag} value=${value}></${tag}></div>`, (doc) => (doc.querySelector(tag).attachShadow({ mode }).innerHTML = inside));
            return words();
        };
        const button = (name) => `<style>b{}</style><p><b></b><button aria-label="${name}"></button></p>`;
        for (const [tag, mode, name] of [["made-copy-button", "open", ""], ["made-copy-button", "closed", ""], ["made-secret", "open", "Copy"], ["made-secret", "open", "Reveal"], ["made-secret", "open", "Show"]]) {
            expect(holding(tag, KEY, mode, button(name)), `${tag}, ${mode}, ${name}`).toEqual([KEY]);
        }
        expect(holding("made-copy-button", "https://made-up.example/Some/Long-Path_1", "open", button("Copy"))).toEqual([]);
        expect(holding("made-secret", KEY, "open", button("More"))).toEqual([]);
    });

    it("are those in any attribute of an element named for copying, and of no other element beside a button", () => {
        guard(`<div><i></i><made-copy-button text=${KEY}></made-copy-button></div>`);
        expect(words()).toEqual([KEY]);
        guard(`<div><i title=${KEY}></i><button>Copy</button></div>`);
        expect(words()).toEqual([]);
    });

    it("are those in the open shadow root of an element beside a button, or in a template there", () => {
        const beside = (inside, name, tag = "made-secret") => {
            guard(`<div><${tag}></${tag}><button>${name}</button></div>`, (doc) => {
                const el = doc.querySelector(tag);
                (el.content ? el : el.attachShadow({ mode: "open" })).innerHTML = inside;
            });
            return words();
        };
        for (const [inside, name] of [[KEY, "Copy"], [`<p>${KEY}</p>`, "Copy"], [`<i data-k=${KEY}></i>`, "Reveal"], [`<i hidden>${KEY}</i>`, "Reveal"], [`<p><i style="opacity:0">${KEY}</i></p>`, "Show"]]) {
            expect(beside(inside, name), `${inside}, ${name}`).toEqual([KEY]);
        }
        expect(beside(`<p>${KEY}</p>`, "Copy", "template")).toEqual([KEY]);
        for (const [inside, name] of [[`<style>${KEY}</style>`, "Copy"], [`<i>${KEY}</i>`, "More"]]) expect(beside(inside, name), `${inside}, ${name}`).toEqual([]);
    });

    it("are told as held where a page doesn't only name an element for its own tests by them", () => {
        guard("<div><i data-testid=made-up-plain-pass-phrase data-made-up=made-up-plain-pass-phrase></i><button>Copy</button></div>");
        expect(told()).toEqual({ held: ["made-up-plain-pass-phrase"], named: ["made-up-plain-pass-phrase"] });
        guard("<div><i data-clipboard-text=made-up-plain-pass-phrase></i><button>Copy</button></div>");
        expect(words()).toEqual(["made-up-plain-pass-phrase"]);
    });

    it("are those between the tags of an element whose shadow root a Copy, Reveal or Show button is in", () => {
        const between = (light, name) => {
            guard(`<made-secret>${light}</made-secret>`, (doc) => (doc.querySelector("made-secret").attachShadow({ mode: "open" }).innerHTML = `<style>b{}</style><p><slot></slot><button>${name}</button></p>`));
            return words();
        };
        for (const name of ["Copy", "Reveal", "Show"]) expect(between(`<i hidden>${KEY}</i>`, name), name).toEqual([KEY]);
        expect(between(`<i hidden>${KEY}</i>`, "More")).toEqual([]);
    });

    it("are found in an element with a shadow root, also when its own button comes after the one in the root", () => {
        guard(`<made-secret><i data-k=${KEY}></i><b></b><button>Copy</button></made-secret>`, (doc) => (doc.querySelector("made-secret").attachShadow({ mode: "open" }).innerHTML = "<b></b><button>Copy</button>"));
        expect(words()).toEqual([KEY]);
    });

    it("are those in a slot beside a Show button at the top of a shadow root", () => {
        guard("<div></div>", (doc) => (doc.querySelector("div").attachShadow({ mode: "open" }).innerHTML = `<slot style="display:contents">${KEY}</slot><button>Show</button>`));
        expect(told()).toEqual({ beside: [KEY] });
    });

    it("are as the page puts them together, also over links, apart from the Copy, Show or Reveal button itself", () => {
        guard("<div><a>made-up</a><a>plain-word</a><a>Of1</a> <button>Copy</button></div>");
        expect(told()).toEqual({ words: ["made-upplain-wordOf1"] });
        guard(`<div><i>${KEY}</i><a>Show it</a></div>`);
        expect(told()).toEqual({ beside: [KEY] });
    });

    it("are none in a long list of tags, one of which is named copy", () => {
        const tags = (from) => Array.from({ length: 20 }, (_, i) => `<li><button>a-made-up-plain-tag-${"abcdefghijklmnopqrst"[i]}${from}</button></li>`).join("");
        guard(`<ul>${tags("x")}${tags("y")}<li><button>copy</button></li>${tags("z")}</ul>`);
        expect(told()).toEqual({});
    });

    it("are told whole with any sign in them", () => {
        for (const name of ["Copy", "Show"]) {
            const signed = KEY.replace("-", "\u0001");
            guard(`<div><i hidden></i> <button>${name}</button></div>`, (doc) => (doc.querySelector("i").textContent = signed));
            expect(Object.values(told()).flat().map((w) => w.length), name).toEqual([KEY.length]);
        }
    });

    it("are not put together from blocks, for a Show button", () => {
        guard("<div><div hidden><p>made-up.one</p><p>made-up.two</p></div><template><p>made-up.one</p><p>made-up.two</p></template><button>Show</button></div>");
        expect(told()).toEqual({});
        guard("<div><div hidden><i>made-up.one</i><i>made-up.two</i></div><button>Show</button></div>");
        expect(told()).toEqual({ beside: ["made-up.onemade-up.two"] });
    });

    it("are those in a template anywhere in the component that a Show button is in", () => {
        guard("<made-secret></made-secret>", (doc) => (doc.querySelector("made-secret").attachShadow({ mode: "open" }).innerHTML = `<p><template><b>${KEY}</b></template></p><div><b></b><button>Show</button></div>`));
        expect(told()).toEqual({ held: [KEY] });
    });

    it("don't have the text of a button beside them at their end", () => {
        guard(`<div><i>${KEY}</i><button>Copy</button><b>0f4c2a1e-9b7d-4e3a-8c6f-1a2b3c4d5e6f</b><button>Copy</button></div>`);
        expect(told()).toEqual({ words: [KEY] });
    });

    it("are looked for once in a box, however many buttons are in it", () => {
        guard(`<div id=box>${`<i data-k=${KEY}></i> <button>Copy</button> <button>Show</button> `.repeat(50)}</div>`);
        const { querySelectorAll } = window.Element.prototype;
        let looks = 0;
        window.Element.prototype.querySelectorAll = function (what) {
            looks += 1;
            return querySelectorAll.call(this, what);
        };
        expect(words()).toEqual([KEY]);
        // One for its elements and one for the templates in it.
        expect(looks).toBe(2);
    });

    it("are no paths, unless a part of one looks random", () => {
        const held = (path) => {
            guard(`<div><i></i><button data-k=${path}>Copy</button></div>`);
            return words();
        };
        for (const path of ["/made-up/Some/pages/22980/card", "/wiki/Some_Long-Title_2026/History", "/made/up1234567890abc/Card"]) expect(held(path), path).toEqual([]);
        for (const path of ["/mAdeUp0nce4f/8Zq2Lr7VxmAdeUp4", "/a/b+mAdeUp0nce4f8Zq2=="]) expect(held(path), path).toEqual([path]);
    });

    it("are no ids, hashes, addresses or short and plain words", () => {
        const plain = ["0f4c2a1e-9b7d-4e3a-8c6f-1a2b3c4d5e6f", "c58ebaa8e2f1b0d9c7a6e5f4d3c2b1a098765432", "https://made-up.example/a/very/long/path", "internationalization", "short-Secret-1"];
        guard(`<code>${plain.join(" ")}</code>`);
        expect(words()).toEqual([]);
    });

    it("are looked for in a frame and in a shadow root, and anew each time", () => {
        guard("<iframe></iframe><div></div>");
        expect(words()).toEqual([]);
        const doc = window.document;
        doc.querySelector("iframe").contentDocument.body.innerHTML = `<code>${KEY}1</code>`;
        doc.querySelector("div").attachShadow({ mode: "open" }).innerHTML = `<code>${KEY}2</code>`;
        expect(words().sort()).toEqual([`${KEY}1`, `${KEY}2`]);
    });

    it("come with whether anything else holds a Vault value", () => {
        guard("<b data-agentmux-vault=1></b><input data-agentmux-vault=1 value=made-up>");
        expect(window.checklook.keys().vault).toBe(false);
        guard("<b data-agentmux-vault=1 hidden>made-up</b>");
        expect(window.checklook.keys().vault).toBe(true);
    });
});

describe("read_guard: the text it answers as a tree", () => {
    /** Each text with the names and roles above it, the nearest first. */
    const texts = () => {
        const { many, parents, roles, names } = window.checklook.tree();
        expect(many).toBe(false);
        const above = (i) => (parents[i] < 0 ? [] : [names[parents[i]] || roles[parents[i]], ...above(parents[i])]);
        return names.map((n, i) => [n, ...above(i)]).filter((_, i) => roles[i] === "StaticText");
    };

    it("has what a script can reach: hidden text, open shadow roots, templates and frames", () => {
        guard("<p hidden>undrawn</p><div id=s>left out</div><template><b>in a template</b></template><iframe></iframe>", (doc) => {
            doc.querySelector("#s").attachShadow({ mode: "open" }).innerHTML = "<b>in shadow</b>";
            doc.querySelector("iframe").contentDocument.body.innerHTML = "in a frame";
        });
        expect(texts().map((t) => t[0]).sort()).toEqual(["in a frame", "in a template", "in shadow", "left out", "undrawn"]);
    });

    it("has what a frame element or an object holds itself as well", () => {
        guard("<object><b>instead</b></object><iframe>no frames here</iframe>", (doc) => (doc.querySelector("iframe").contentDocument.body.innerHTML = "in a frame"));
        expect(texts().map((t) => t[0]).sort()).toEqual(["in a frame", "instead", "no frames here"]);
    });

    it("says what each text is in, and takes pieces next to each other as one", () => {
        guard("<nav aria-label='Your keys'><b>on</b></nav>", (doc) => {
            doc.querySelector("b").append("e", doc.createComment(""), " word");
        });
        expect(texts()).toEqual([["one word", "generic", "Your keys", "document", "document"]]);
        const { roles } = window.checklook.tree();
        expect(roles).toContain("navigation");
    });

    it("has no scripts, no styles and nothing of a field", () => {
        guard("<script>a</script><style>b</style><textarea>c</textarea><select><option>d</select><input value=e>");
        expect(texts()).toEqual([]);
    });
});
