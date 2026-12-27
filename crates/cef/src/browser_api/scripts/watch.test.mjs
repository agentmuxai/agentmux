// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// watch.js and watch_name.js, what watch.rs runs in the page: as the same text the host sends. jsdom has no layout, so the
// observers are played here; the real ones are tested against the real browser (scripts/browser-look).
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { JSDOM } from "jsdom";
import { beforeEach, describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const [src, nameSrc] = ["watch.js", "watch_name.js"].map((f) => readFileSync(join(here, f), "utf8"));
let window, document, play, frame;

beforeEach(() => {
    window = new JSDOM(
        `<html id=root><body><main id=main><div class="row big odd"><p>x</p></div><div id=list></div><div id=foot></div></main></body></html>`,
        { runScripts: "outside-only", pretendToBeVisual: false }
    ).window;
    document = window.document;
    Object.defineProperty(document, "scrollingElement", { value: document.documentElement });
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    play = {};
    window.ResizeObserver = class {
        constructor(cb) {
            play.resize = (...list) => cb(list.map(([id, h, w = 100]) => ({ target: at(id), borderBoxSize: [{ blockSize: h, inlineSize: w }] })));
        }
        observe(el) {
            (play.observed ??= []).push(el);
        }
        unobserve(el) {
            (play.dropped ??= []).push(el);
        }
        disconnect() {}
    };
    window.PerformanceObserver = class {
        constructor(cb) {
            play.shift = (id, by) => cb({ getEntries: () => [{ sources: [{ node: at(id), previousRect: { x: 0, y: 0, width: 9 }, currentRect: { x: 0, y: by, width: 9 } }] }] });
        }
        observe() {}
        disconnect() {}
    };
    const waiting = [];
    window.requestAnimationFrame = (f) => waiting.push(f);
    window.cancelAnimationFrame = () => {};
    frame = () => waiting.splice(0).forEach((f) => f());
});
const at = (id) => (id === "body" ? document.body : document.getElementById(id));
const start = (elements = 100, lines = 12) => window.eval(`(${src})(${nameSrc}, ${elements}, ${lines})`);
const stop = () => window.eval("agentmuxWatch.stop()");
const scrollTo = (id, top) => {
    at(id).scrollTop = top;
    at(id).dispatchEvent(new window.Event("scroll"));
};

describe("watch: what moved", () => {
    it("tells how often a list scrolled, between which values, and how often it turned back", () => {
        scrollTo("list", 1000);
        Object.defineProperty(at("list"), "scrollHeight", { value: 5000 });
        start();
        for (const top of [1012, 1000, 1012, 1012]) scrollTo("list", top);
        expect(stop().scrolls.list).toEqual([{ name: "#list", axis: "top", n: 3, min: 1000, max: 1012, turns: 2, same: 1 }]);
    });

    it("tells a box that changed size, and not the boxes around it that grew with it", () => {
        start();
        play.resize(["foot", 20], ["main", 500], ["body", 500]);
        for (const h of [44, 20, 44]) {
            frame();
            play.resize(["foot", h], ["main", 480 + h], ["body", 480 + h]);
        }
        expect(stop().sizes.list).toEqual([{ name: "#foot", axis: "height", n: 3, min: 20, max: 44, turns: 2, same: 1 }]);
    });

    it("tells the box that was squeezed when much in it changed with it", () => {
        const kids = ["a", "b", "c", "d"];
        at("list").innerHTML = kids.map((k) => `<p id=${k}></p>`).join("");
        start();
        play.resize(["list", 9, 300], ...kids.map((k) => [k, 9, 300]));
        frame();
        play.resize(["list", 9, 200], ...kids.map((k) => [k, 9, 200]));
        expect(stop().sizes.list.map((l) => l.name + " " + l.axis)).toEqual(["#list width"]);
    });

    it("tells what the layout moved and what took the focus", () => {
        at("foot").tabIndex = 0;
        start();
        play.shift("list", 24);
        play.shift("list", 6);
        at("foot").focus();
        const seen = stop();
        expect(seen.moves.list).toEqual([{ name: "#list", n: 2, by: 24, same: 1 }]);
        expect(seen.focus.list).toEqual([{ name: "#foot", n: 1, same: 1 }]);
    });

    it("answers names and numbers, and nothing the page says", () => {
        at("list").innerHTML = "<p>made-up text</p><input value=made-up-value>";
        start();
        scrollTo("list", 5);
        frame();
        expect(JSON.stringify(stop())).not.toMatch(/made-up/);
    });

    it("says that the pane was hidden, how many frames there were, and that elements were left out", () => {
        start(2);
        frame();
        frame();
        Object.defineProperty(document, "visibilityState", { value: "hidden" });
        document.dispatchEvent(new window.Event("visibilitychange"));
        expect(stop()).toMatchObject({ frames: 2, hidden: true, many: true });
        expect(play.observed).toHaveLength(2);
    });

    it("follows what is added later on a page that keeps making its list anew", async () => {
        const rows = (n) => at("list").replaceChildren(...Array.from({ length: n }, () => document.createElement("p")));
        rows(5);
        // Room for three more than there are.
        const all = document.querySelectorAll("*").length;
        start(all + 3);
        for (let i = 0; i < 20; i++) {
            rows(5);
            await null;
        }
        expect(play.dropped).toHaveLength(100);
        at("main").insertAdjacentHTML("beforeend", "<div id=late></div>");
        await null;
        play.resize(["late", 20]);
        frame();
        play.resize(["late", 44]);
        const seen = stop();
        expect([play.observed.at(-1).id, seen.many, seen.sizes.list.map((l) => l.name)]).toEqual(["late", false, ["#late"]]);
    });

    it("counts an element once that is put elsewhere, and follows it on", async () => {
        const all = document.querySelectorAll("*").length;
        start(all);
        for (let i = 0; i < 3; i++) {
            at("main").append(at("list"));
            await null;
        }
        expect([play.observed.length, play.dropped, stop().many]).toEqual([all, undefined, false]);
    });

    it("keeps what it saw of an element that is gone, and its place in the count", async () => {
        start(document.querySelectorAll("*").length);
        play.resize(["foot", 20]);
        frame();
        play.resize(["foot", 44]);
        const foot = at("foot");
        foot.remove();
        await null;
        // The browser tells an element that is gone as one of no size.
        expect(play.dropped).toEqual([foot]);
        at("list").innerHTML = "<p></p>";
        await null;
        at("main").append(foot);
        await null;
        expect(play.observed.at(-1)).toBe(foot);
        const seen = stop();
        expect([seen.sizes.list.map((l) => l.max), seen.many]).toEqual([[44], true]);
    });

    it("puts elements that share a name on one line, and counts the lines it left out", () => {
        document.body.innerHTML = "<div id=x><p></p><p></p></div><div id=y></div>";
        Object.defineProperty(document.querySelectorAll("p")[0], "scrollHeight", { value: 90 });
        Object.defineProperty(document.querySelectorAll("p")[1], "scrollHeight", { value: 90 });
        Object.defineProperty(at("y"), "scrollHeight", { value: 90 });
        start(100, 1);
        for (const el of document.querySelectorAll("p, #y")) {
            el.scrollTop = 7;
            el.dispatchEvent(new window.Event("scroll"));
        }
        const { list, more } = stop().scrolls;
        expect([list.map((l) => [l.name, l.same]), more]).toEqual([[["p in #x", 2]], 1]);
    });

    it("leaves nothing behind", () => {
        start();
        stop();
        expect(window.agentmuxWatch).toBeUndefined();
    });
});

describe("watch_name: what an element is called", () => {
    it("is its id, else its tag, two classes and the nearest id around it", () => {
        const name = window.eval(nameSrc);
        expect(name(at("list"))).toBe("#list");
        expect(name(document.querySelector(".row"))).toBe("div.row.big in #main");
        expect(name(document.querySelector("p"))).toBe("p in #main");
        expect([name(document), name(document.documentElement), name(window)]).toEqual(["the page", "the page", "the page"]);
    });
});
