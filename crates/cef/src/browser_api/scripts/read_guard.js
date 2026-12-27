// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Prepares a script world of the page for one reading script (read_script.rs). The world is new and used once, and the page's own
// scripts can't see it. `name` is a word made up for this one read.
//
// In every document the reading script can reach from here, cookies and stored values are closed and what leads to another
// window's document is taken away. Then `window[name]` is the check that runs in the same step as the script, right before it:
// it throws when a document is there that was not prepared, or when a field holds something and isn't one the host was told of, as
// it was then. The page can't do anything between that check and the end of the script.
//
// `window[name].answer` runs the script, in the same step, and makes its answer into text there: the browser stops what would
// change something only until the step ends, so nothing of the script's own may leave it. Not a value, and not what it throws.
//
// Answers the fields that hold something, for the host to say which of them are password, code or card fields. The host then
// calls `window[name].allow()` when none is.
(function (name) {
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
    const found = [];
    // What the host was told of each field, as text, and whether it said yes to all of it.
    const told = new WeakMap();
    let allowed = false;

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

    // `seen` for every element of `root`, also those in open shadow roots, with the root it is in. No generator: the browser stops
    // one as a change.
    const eachElement = (root, seen) => {
        for (const el of root.querySelectorAll("*")) {
            seen(el, root);
            if (el.shadowRoot) eachElement(el.shadowRoot, seen);
        }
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
        const words = (n) => (el.localName === "select" ? text(n) : n.textContent);
        const byId = (id) => root.querySelector(`[id="${id.replace(/["\\]/g, "\\$&")}"]`);
        const byIds = (el.getAttribute("aria-labelledby") ?? "").split(/\s+/).map((id) => {
            const by = id && byId(id);
            return by ? words(by) : "";
        });
        return [...(el.labels ?? [])].map(words).concat(byIds, el.getAttribute("aria-label") ?? "").join(" ").replace(/\s+/g, " ").trim();
    };
    // A field as the host is told of it, and as it is compared with that in the script's step. Never what it holds.
    const described = (el, root) => {
        const attributes = [...el.attributes].filter((a) => JUDGED.has(a.name.toLowerCase())).flatMap((a) => [a.name, a.value]);
        // `listed` is for the host, which lets a list of expiry dates pass in which nothing was chosen.
        return { localName: el.localName, attributes, label: label(el, root), listed: el.localName === "select" ? !chosen(el) : undefined };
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
    prepareAll(window);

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
                if (isField(el) && holds(el) && !(allowed && told.get(el) === stringify(described(el, root)))) throw new Error(RETRY);
            });
            for (let i = 0; i < win.length; i++) if (!inside.has(win[i])) throw new Error(RETRY);
            for (const doc of docs) visit(doc.defaultView);
        };
        visit(window);
    };
    check.allow = () => {
        allowed = true;
        return true;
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

    const MAX = 500;
    const fields = found.slice(0, MAX).map(([el, root]) => {
        const field = described(el, root);
        told.set(el, stringify(field));
        return field;
    });
    return { many: found.length > MAX, unknown, fields };
})
