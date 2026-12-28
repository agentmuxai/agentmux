// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Prepares a script world of the page for one reading script (read_script.rs). The world is new and used once, and the page's own
// scripts can't see it. `name` is a word made up for this one read. The host runs this twice in it.
//
// In every document the reading script can reach from here, cookies and stored values are closed and what leads to another
// window's document is taken away. It answers the fields that hold something, for the host to say which of them are password, code or
// card fields. `window[name + "look"].keys()` answers the words that could be a key the page shows once, drawn or not, and `tree()`
// there all the text a script can reach, as a tree, for the host to judge like a snapshot's: the host asks for both before the script
// and after it, not in its step, where each touch of an element takes far longer.
//
// When nothing of that stands against it, the host runs it again with `step`. Then `window[name]` is the check that runs in the same
// step as the script, right before it: it throws when a document is there that was not prepared, or when a field holds something and
// isn't one the host was told of, as it was then. The page can't do anything between that check and the end of the script. What runs
// in the step has to be functions that never ran before: for each one that ran often, the browser searches all of the page's memory
// when it starts its read-only mode, which takes a third of a second for 200 MB.
//
// `window[name].answer` runs the script, in the same step, and makes its answer into text there: the browser stops what would
// change something only until the step ends, so nothing of the script's own may leave it. Not a value, and not what it throws.
(function (name, step = false) {
    const CLOSED = "AgentMux: a reading script can't use ";
    const RETRY = "AgentMux: the page changed";
    // Kept here, as the reading script could declare functions with these names.
    const { Object, Error, Set, WeakMap, String, Promise } = window;
    const { defineProperty } = Object;
    const { isArray } = window.Array;
    const { stringify } = window.JSON;
    // Kinds of input whose value says nothing a page doesn't show: the text on a button, a chosen file's name, a position, a colour.
    const SAY_NOTHING = new Set(["button", "submit", "reset", "image", "file", "range", "color"]);
    // On these the page wrote the value, chosen or not. Six digits or more are a number that can be a card's, an account's or an
    // ID's; words, a yes or no, last fours and years are not.
    const WRITTEN = new Set(["checkbox", "radio"]);
    const numbered = (text) => text.replace(/\D/g, "").length >= 6;
    // On the window of each prepared document, so that a frame's next document doesn't have it.
    const PREPARED = name + "p";
    const LOOK = name + "look";
    const found = [];
    // What the host was told of each field, as text.
    const told = step ? window[LOOK].told : new WeakMap();

    const close = (on, key, why) => {
        if (!(key in on)) return;
        const get = () => {
            throw new Error(CLOSED + why);
        };
        defineProperty(on, key, { get, set: undefined, configurable: false });
    };

    // What a dropdown holds: an entry the page marked, or one that was chosen. An untouched list with none marked shows its first
    // entry that can be chosen, so a person who picks just that one can't be told from it: such a choice is not covered.
    const chosen = (el) => {
        const entries = [...el.options];
        const untouched = !el.multiple && !entries.some((o) => o.defaultSelected) && el.selectedIndex === entries.findIndex((o) => !o.disabled);
        return !untouched && entries.some((o) => o.selected && o.value !== "");
    };
    // And what it lists, chosen or not: a list of saved cards.
    const lists = (el) => [...el.options].some((o) => numbered(o.value) || numbered(o.text));

    // Whether a field holds something. A field is an input, a text area, a dropdown or an editable box: text anywhere else on a page
    // is the page's text, which a script may read.
    const holds = (el) => {
        const tag = el.localName;
        if (tag === "input") {
            if (WRITTEN.has(el.type)) return numbered(el.value);
            return !SAY_NOTHING.has(el.type) && (el.value !== "" || (el.getAttribute("value") ?? "") !== "");
        }
        if (tag === "select") return chosen(el) || lists(el);
        if (tag === "textarea") return el.value !== "" || el.defaultValue !== "";
        return el.isContentEditable && !el.parentElement?.isContentEditable && el.textContent !== "";
    };

    // `seen` for every element of `root`, also those in open shadow roots and templates, with the root it is in and whether that is in
    // a template. No generator: the browser stops one as a change.
    const eachElement = (root, seen, inTemplate = false) => {
        for (const el of root.querySelectorAll("*")) {
            seen(el, root, inTemplate);
            if (el.shadowRoot) eachElement(el.shadowRoot, seen, inTemplate);
        }
        // What a template holds is no part of the page yet, and a script can read it.
        for (const { content } of root.querySelectorAll("template")) if (content) eachElement(content, seen, true);
    };
    const isFrame = (el) => ["iframe", "frame", "object"].includes(el.localName);
    const isField = (el) => ["input", "textarea", "select"].includes(el.localName) || el.isContentEditable;

    // All the host judges a field by, with its label (`why_no_script` in read_script.rs; a test there compares the two): whoever
    // adds something to that judgement adds it here. Only this is told and compared, so a box that sets its own height is read.
    const JUDGED = new Set(["type", "name", "id", "autocomplete", "aria-label", "placeholder", "data-agentmux-vault"]);
    // `root` is the document or shadow root the field is in: the browser stops getRootNode in the script's step, and getElementById.
    const label = (el, root) => {
        // Without what a dropdown lists, when the label is around it: its entries don't say what it is for, and they can still load.
        const text = (n) => (n === el ? " " : n.nodeType === 3 ? n.data : [...n.childNodes].map(text).join(""));
        const textOf = (n) => (el.localName === "select" ? text(n) : n.textContent);
        const byId = (id) => root.querySelector(`[id="${id.replace(/["\\]/g, "\\$&")}"]`);
        const byIds = (el.getAttribute("aria-labelledby") ?? "").split(/\s+/).map((id) => {
            const by = id && byId(id);
            return by ? textOf(by) : "";
        });
        return [...(el.labels ?? [])].map(textOf).concat(byIds, el.getAttribute("aria-label") ?? "").join(" ").replace(/\s+/g, " ").trim();
    };
    // A field as the host is told of it, and as it is compared with that in the script's step. Never what it holds.
    const described = (el, root) => {
        const attributes = [...el.attributes].filter((a) => JUDGED.has(a.name.toLowerCase())).flatMap((a) => [a.name, a.value]);
        // `listed` is for the host, which lets a list of expiry dates pass in which nothing was chosen.
        return { localName: el.localName, attributes, label: label(el, root), listed: el.localName === "select" ? !chosen(el) : undefined };
    };

    // What is in `el`: in its open shadow root, in itself when it is a template, and between its tags.
    const within = (el) => [...(el.shadowRoot?.childNodes ?? []), ...(el.localName === "template" ? (el.content?.childNodes ?? []) : []), ...el.childNodes];
    const NOT_TEXT = new Set(["script", "style", "noscript", "option"]);
    // What the Copy, Show or Reveal button says is no part of the word before it: `EDGE` stands around it until `apart`. No text of
    // the page has that sign: another one takes its place.
    const EDGE = "\u0001";
    const wordsOf = (n) => n.data.replaceAll(EDGE, "\u0002");
    const isButton = (n, says) => ["button", "a"].includes(n.localName) && /^\s*(copy|copied|show|reveal|hide)\b/i.test(says);
    // Only a word that could be a key together with the button comes apart: a long list with a button named so in it is one word.
    const apart = (text) => text.replace(/\S+/g, (w) => {
        const whole = w.replaceAll(EDGE, "");
        return w !== whole && couldBeKey(whole) && [...whole].length <= 512 ? w.replaceAll(EDGE, " ") : whole;
    });
    // The elements of a box and all its text, also of those in open shadow roots in it; apart from that, the text of templates in it.
    // `boxes`: each box once.
    const lookedAt = (box, boxes) => {
        if (boxes.has(box)) return boxes.get(box);
        const elements = [];
        const roots = [];
        const templates = [];
        const seen = (el, root, inTemplate) => {
            elements.push(el);
            if (el.shadowRoot) (inTemplate ? templates : roots).push(el.shadowRoot);
            if (el.localName === "template" && el.content) templates.push(el.content);
        };
        seen(box, null, false);
        eachElement(box, seen);
        if (box.shadowRoot) eachElement(box.shadowRoot, seen);
        const text = (n, skip = NOT_TEXT) => {
            if (n.nodeType === 3) return wordsOf(n);
            if (n.nodeType === 8) return "";
            if (skip.has(n.localName)) return " ";
            const inside = [...n.childNodes].map((c) => text(c, skip)).join("");
            return isButton(n, inside) ? EDGE + inside + EDGE : inside;
        };
        const all = (list) => apart(list.map((n) => text(n)).join(" "));
        const look = { elements, whole: `${apart(text(box, new Set()))} ${all(roots)}`, text: all([box, ...roots]), inTemplates: templates, templates: all(templates) };
        boxes.set(box, look);
        return look;
    };
    // The text of `el` with a space where a block starts and ends, so a list of short words isn't one long one. `done`: each element once.
    const spaced = (el, done) => {
        if (NOT_TEXT.has(el.localName) || done.has(el)) return " ";
        done.add(el);
        const text = [...(el.shadowRoot?.childNodes ?? []), ...el.childNodes].map((n) => (n.nodeType === 3 ? wordsOf(n) : n.nodeType === 1 ? spaced(n, done) : "")).join("");
        const inline = el.nodeType === 1 && window.getComputedStyle(el).display.startsWith("inline");
        if (!inline) return ` ${text} `;
        return isButton(el, text) ? EDGE + text + EDGE : text;
    };
    // The same of a box beside a Reveal or Show button, and apart from it that of the templates in it. Asking for styles is slow: not
    // for a box in which no word is long enough.
    const spacedIn = (box, done) => {
        const { text, templates, inTemplates } = lookedAt(box, done.boxes);
        if (!/\S{20}/.test(`${text} ${templates}`)) return { beside: "", held: "" };
        return { beside: apart(spaced(box, done.spaced)), held: apart(inTemplates.map((root) => spaced(root, done.spaced)).join(" ")) };
    };
    // An element that is named for copying.
    const copies = (el) => el.localName.includes("-") && el.localName.includes("copy");
    // The words that the elements of a box hold for a script to copy or show, in their data attributes and values, and in any attribute
    // of an element named for copying. JSON is taken apart at its quotes. An element that never shows anything has none for a button,
    // and a path is no key, unless a part of it looks random: a key can have a / in it. `named`: the names that a page's own tests know
    // an element by. `host`, when it is new, is the element whose shadow root the button is in: it is often the one that is given the
    // key. `done`: each box once, however many buttons are in it.
    const FOR_TESTS = /^data-(test|cy|qa)(-?(id|selector))?$/;
    const NEVER_SHOWN = new Set(["style", "link", "script", "meta"]);
    const random = (part) => /^[A-Za-z0-9+=]{12,}$/.test(part) && [/[a-z]/, /[A-Z]/, /[0-9]/].every((kind) => kind.test(part));
    const isPath = (w) => /^\/[^/]+\//.test(w) && !w.split("/").some(random);
    const heldIn = (box, host, done) => {
        const elements = done.held.has(box) ? [] : [...lookedAt(box, done.boxes).elements];
        done.held.add(box);
        if (host) elements.push(host);
        const attributes = elements
            .filter((el) => !NEVER_SHOWN.has(el.localName))
            .flatMap((el) => [...(el.attributes ?? [])])
            .filter((a) => a.name === "value" || a.name.startsWith("data-") || copies(a.ownerElement));
        const wordsIn = (list) => list.flatMap((a) => a.value.split(/[\s"]+/)).filter((w) => !isPath(w)).join(" ");
        return { held: wordsIn(attributes.filter((a) => !FOR_TESTS.test(a.name))), named: wordsIn(attributes.filter((a) => FOR_TESTS.test(a.name))) };
    };
    // What `el` is in: at the top of a shadow root or a template, that itself, which is no element.
    const above = (el) => el.parentElement ?? (el.parentNode?.nodeType === 11 ? el.parentNode : null);
    // The text a page shows a key in, as page_state.rs looks for one that is drawn, by what the host judges it as (`Keys` in
    // read_script.rs; it alone knows what is drawn):
    // - `words`: code, and what is in a box with a Copy button.
    // - `beside`: what is in a box with a Reveal or Show button. Where it is drawn it is just text.
    // - `held`: what is never drawn as text: a read-only field, a template, and what the button or an element beside it holds.
    // - `named`: a name for the page's own tests there.
    // An element that is named for copying is a Copy button, whatever it says: its own button can be in a closed shadow root.
    const keyText = (el, root, done) => {
        const tag = el.localName;
        if (["code", "pre", "kbd", "samp"].includes(tag)) return { words: el.textContent };
        if (tag === "input" || tag === "textarea") return { held: el.readOnly ? el.value : "" };
        if (!copies(el) && !["button", "a"].includes(tag) && el.getAttribute("role") !== "button") return {};
        const name = `${el.textContent} ${el.getAttribute("aria-label") ?? ""} ${el.getAttribute("title") ?? ""}`.toLowerCase();
        const copy = copies(el) || name.includes("copy");
        if (!copy && !/\b(reveal|show)\b/.test(name)) return {};
        // The whole of a small shadow root or template, when the button is alone in it.
        let beside = above(el) ?? el;
        for (let i = 0; beside.children.length <= 1 && i < 4 && above(beside); i++) beside = above(beside);
        // The element whose shadow root the button is in can hold the key as well, in an attribute or between its tags. A document has
        // none, nor has a template.
        const host = root.nodeType === 11 && !done.hosts.has(root.host) ? root.host : null;
        done.hosts.add(host);
        const told = { ...heldIn(beside, host, done), beside: "" };
        const add = ({ beside, held }) => {
            told.beside += ` ${beside}`;
            told.held += ` ${held}`;
        };
        if (host) add(spacedIn(host, done));
        const once = copy ? done.copied : done.shown;
        if (once.has(beside)) return told;
        once.add(beside);
        if (!copy) add(spacedIn(beside, done));
        else {
            const { whole, templates } = lookedAt(beside, done.boxes);
            told.words = whole;
            told.held += ` ${templates}`;
        }
        return told;
    };
    // Every word that `may_be_shown_once` can take for a key, and few others: the host has the last word.
    const couldBeKey = (w) =>
        w.length >= 20 && w.length <= 1024 && !/^[0-9a-f]+$/i.test(w) && !/^\{?[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\}?$/i.test(w) && !w.includes("://") &&
        [/[a-z]/, /[A-Z]/, /[0-9]/, /[^A-Za-z0-9]/].filter((kind) => kind.test(w)).length >= 2;
    const keys = () => {
        const found = { words: new Set(), beside: new Set(), held: new Set(), named: new Set() };
        const seen = new Set();
        const done = { boxes: new Map(), held: new Set(), hosts: new Set(), copied: new Set(), shown: new Set(), spaced: new Set() };
        let vault = false;
        const visit = (win) => {
            if (!win || seen.has(win)) return;
            seen.add(win);
            let doc = null;
            try {
                doc = win.document;
            } catch {
                // Another site's: the script can't read it either.
            }
            if (doc) {
                eachElement(doc, (el, root, inTemplate) => {
                    if (isFrame(el)) visit(el.contentWindow);
                    // A field that the Vault marked is judged as a field.
                    if (el.hasAttribute("data-agentmux-vault") && !isField(el) && el.textContent !== "") vault = true;
                    for (const [kind, text] of Object.entries(keyText(el, root, done))) {
                        for (const w of text.split(/\s+/)) if (couldBeKey(w)) found[inTemplate && kind !== "named" ? "held" : kind].add(w);
                    }
                });
            }
            for (let i = 0; i < win.length; i++) visit(win[i]);
        };
        visit(window);
        return { words: [...found.words], beside: [...found.beside], held: [...found.held], named: [...found.named], vault };
    };

    // All text a script can reach, in the elements it is in: `parents` (by place, -1 for none), `roles` and `names`. Text is a role of
    // its own, and pieces next to each other are one. `many`: too much to judge.
    const MOST_NODES = 200_000;
    const MOST_TEXT = 8_000_000;
    const ROLES = { html: "document", body: "document", main: "main", nav: "navigation" };
    const SAYS_ITS_NAME = ["aria-label", "title", "alt", "placeholder"];
    // Fields are judged as fields, and a page's scripts and styles are no text of it.
    const NO_WORDS = new Set(["script", "style", "noscript", "textarea", "select"]);
    const tree = () => {
        const [parents, roles, names] = [[], [], []];
        let length = 0;
        const add = (parent, role, said) => {
            length += said.length;
            roles.push(role);
            names.push(said);
            return parents.push(parent) - 1;
        };
        // With what is in a frame's element itself, which is there to be shown when the frame can't be.
        const reached = (el) => (isFrame(el) ? [el.contentDocument?.documentElement, ...el.childNodes] : within(el));
        const left = [[document.documentElement, -1]];
        while (left.length > 0) {
            if (parents.length > MOST_NODES || length > MOST_TEXT) return { many: true };
            const [el, parent] = left.pop();
            if (!el || NO_WORDS.has(el.localName)) continue;
            const said = SAYS_ITS_NAME.map((a) => el.getAttribute(a) ?? "").join(" ").trim();
            const at = add(parent, el.getAttribute("role") ?? ROLES[el.localName] ?? "generic", said);
            let text = "";
            const flush = () => {
                if (text.trim() !== "") add(at, "StaticText", text);
                text = "";
            };
            for (const n of reached(el)) {
                if (n?.nodeType === 3) text += n.data;
                else if (n?.nodeType === 1) {
                    flush();
                    left.push([n, at]);
                }
            }
            flush();
        }
        return { many: false, parents, roles, names };
    };

    const prepare = (win) => {
        for (const key of ["localStorage", "sessionStorage", "indexedDB", "caches", "cookieStore", "sharedStorage"]) {
            close(win, key, "stored values");
        }
        close(win.Document.prototype, "cookie", "cookies");
        for (const key of ["opener", "documentPictureInPicture"]) close(win, key, "another window");
        defineProperty(win, PREPARED, { value: true });
    };

    // Prepares `win` and every window that can be reached from it, those of another site too: a frame of this site can be in one.
    let unknown = false;
    const seen = new Set();
    const prepareAll = (win) => {
        if (!win || seen.has(win)) return;
        seen.add(win);
        let doc = null;
        try {
            doc = win.document;
        } catch {
            // Another site's: the script can't read it either.
        }
        const inside = new Set();
        if (doc) {
            prepare(win);
            eachElement(doc, (el, root) => {
                if (isFrame(el)) inside.add(el.contentWindow);
                if (isField(el) && holds(el)) found.push([el, root]);
            });
        }
        for (let i = 0; i < win.length; i++) {
            // A window no frame element leads to (an embedded file): the check below couldn't follow it.
            if (doc && !inside.has(win[i])) unknown = true;
            inside.add(win[i]);
        }
        for (const w of inside) prepareAll(w);
    };
    if (!step) {
        prepareAll(window);
        const MAX = 500;
        const fields = found.slice(0, MAX).map(([el, root]) => {
            const field = described(el, root);
            told.set(el, stringify(field));
            return field;
        });
        defineProperty(window, LOOK, { value: { told, keys, tree }, writable: false, configurable: false, enumerable: false });
        return { many: found.length > MAX, unknown, fields };
    }

    // Runs where whatever could change something is stopped, and a touch of another site's window counts as that. Such a frame
    // has no `contentDocument`, and the script is stopped at its window as well.
    const check = () => {
        const visit = (win) => {
            if (win[PREPARED] !== true) throw new Error(RETRY);
            const inside = new Set();
            const docs = [];
            eachElement(win.document, (el, root) => {
                if (isFrame(el)) {
                    inside.add(el.contentWindow);
                    if (el.contentDocument) docs.push(el.contentDocument);
                }
                if (isField(el) && holds(el) && told.get(el) !== stringify(described(el, root))) throw new Error(RETRY);
            });
            for (let i = 0; i < win.length; i++) if (!inside.has(win[i])) throw new Error(RETRY);
            for (const doc of docs) visit(doc.defaultView);
        };
        visit(window);
    };
    // More than the host gives an agent.
    const LONGEST = 80_000;
    // Half of a pair (from the page, or by the cut) is no text for the host.
    const say = (how, what, text) => stringify([how, what, text.slice(0, LONGEST).toWellFormed()]);
    // An error's own way to its text counts as a change for the browser, so its parts are read.
    const said = (e) => {
        try {
            return typeof e === "object" && e !== null && "message" in e ? `${e.name}: ${e.message}` : String(e);
        } catch {
            return "the script failed";
        }
    };
    check.answer = (run) => {
        let value;
        try {
            value = run();
        } catch (e) {
            return say("threw", "", said(e));
        }
        try {
            if (value instanceof Promise) return say("stopped", "promise", "");
            const kind = value === null ? "null" : isArray(value) ? "array" : typeof value;
            return say("value", kind, kind === "object" || kind === "array" ? (stringify(value) ?? kind) : String(value));
        } catch {
            return say("stopped", "unsendable", "");
        }
    };
    defineProperty(window, name, { value: check, writable: false, configurable: false, enumerable: false });
    return true;
})
