// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A `config` event carries the whole config: only the parts that differ may wake a reader. */

import { createEffect, createMemo, createRoot } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";
import { applyFullConfig, fullConfigAtom, keepUnchanged, setFullConfigAtom, settingsAtom, showSetting } from "./config-signals";

const config = (over: Record<string, unknown> = {}): FullConfigType =>
    ({
        settings: { "term:fontsize": 12, "widget:pinned": ["agent", "terminal"], "cmd:env": { A: "1" } },
        widgets: { "defwidget@agent": { label: "agent", blockdef: { meta: { view: "agent" } } } },
        connections: { db1: { "display:name": "staging" } },
        configerrors: [],
        ...over,
    }) as unknown as FullConfigType;

/** The same config as srv sends it again: equal in what it says, no object shared. */
const again = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T;

describe("keepUnchanged", () => {
    it("is the previous object when nothing differs", () => {
        const prev = config();
        expect(keepUnchanged(prev, again(prev))).toBe(prev);
    });

    it("gives a changed part a new object and keeps every other part", () => {
        const prev = config() as unknown as Record<string, Record<string, unknown>>;
        const next = again(prev);
        next.settings["term:fontsize"] = 14;
        const out = keepUnchanged(prev, next);
        expect(out).not.toBe(prev);
        expect(out).toEqual(next);
        expect(out.settings).not.toBe(prev.settings);
        expect(out.settings["widget:pinned"]).toBe(prev.settings["widget:pinned"]);
        expect(out.settings["cmd:env"]).toBe(prev.settings["cmd:env"]);
        expect(out.widgets).toBe(prev.widgets);
        expect(out.connections).toBe(prev.connections);
        expect(out.configerrors).toBe(prev.configerrors);
        // The previous config is what it was: its readers hold it.
        expect(prev.settings["term:fontsize"]).toBe(12);
    });

    it("sees a key added, a key removed and a key that became null", () => {
        const prev = { a: { x: 1 }, b: { y: 2 }, c: 3 } as Record<string, unknown>;
        const added = keepUnchanged(prev, { a: { x: 1 }, b: { y: 2 }, c: 3, d: 4 });
        expect(added).toEqual({ a: { x: 1 }, b: { y: 2 }, c: 3, d: 4 });
        expect(added.a).toBe(prev.a);
        const removed = keepUnchanged(prev, { a: { x: 1 }, c: 3 });
        expect(removed).toEqual({ a: { x: 1 }, c: 3 });
        expect(removed).not.toBe(prev);
        expect(keepUnchanged(prev, { a: null, b: { y: 2 }, c: 3 })).toEqual({ a: null, b: { y: 2 }, c: 3 });
        expect(keepUnchanged({ a: undefined } as Record<string, unknown>, { b: undefined })).not.toHaveProperty("a");
    });

    it("sees a list that grew, shrank or changed its order, and keeps the items that did not change", () => {
        const prev = [{ id: 1 }, { id: 2 }, { id: 3 }];
        expect(keepUnchanged(prev, again(prev))).toBe(prev);
        const grew = keepUnchanged(prev, [...again(prev), { id: 4 }]);
        expect(grew).toHaveLength(4);
        expect(grew[0]).toBe(prev[0]);
        expect(keepUnchanged(prev, again(prev).slice(0, 2))).toEqual([{ id: 1 }, { id: 2 }]);
        expect(keepUnchanged(prev, [{ id: 2 }, { id: 1 }, { id: 3 }])).toEqual([{ id: 2 }, { id: 1 }, { id: 3 }]);
    });

    it("takes the new order of an object's keys", () => {
        const prev = { a: 1, b: { x: 1 } };
        const out = keepUnchanged(prev, { b: { x: 1 }, a: 1 });
        expect(Object.keys(out)).toEqual(["b", "a"]);
        expect(out.b).toBe(prev.b);
    });

    it("keeps a key named __proto__ as a key of its own", () => {
        const prev = JSON.parse('{"a":{"x":1}}') as Record<string, unknown>;
        const out = keepUnchanged(prev, JSON.parse('{"a":{"x":1},"__proto__":{"label":"w"}}') as Record<string, unknown>);
        expect(Object.keys(out)).toEqual(["a", "__proto__"]);
        expect(Object.getPrototypeOf(out)).toBe(Object.prototype);
        expect(out.a).toBe(prev.a);
        const changed = keepUnchanged(out, JSON.parse('{"a":{"x":1},"__proto__":{"label":"v"}}') as Record<string, unknown>);
        expect(Object.entries(changed)).toEqual([["a", { x: 1 }], ["__proto__", { label: "v" }]]);
        expect(keepUnchanged(changed, JSON.parse('{"a":{"x":1},"__proto__":{"label":"v"}}') as Record<string, unknown>)).toBe(changed);
    });

    it("does not take a list for an object, or the other way round", () => {
        expect(keepUnchanged<unknown>({ 0: "a" }, ["a"])).toEqual(["a"]);
        expect(keepUnchanged<unknown>(["a"], { 0: "a" })).toEqual({ 0: "a" });
        expect(keepUnchanged<unknown>(null, { a: 1 })).toEqual({ a: 1 });
        expect(keepUnchanged<unknown>({ a: 1 }, null)).toBeNull();
        expect(keepUnchanged<unknown>(1, "1")).toBe("1");
    });
});

describe("applyFullConfig", () => {
    beforeEach(() => setFullConfigAtom(null));

    /** Counts how often each of four readers ran: the whole config, the settings, one setting that is a list, the widgets. */
    function readers() {
        const runs = { config: 0, settings: 0, pinned: 0, widgets: 0 };
        const dispose = createRoot((dispose) => {
            const pinned = createMemo(() => settingsAtom()?.["widget:pinned" as keyof SettingsType]);
            const widgets = createMemo(() => fullConfigAtom()?.widgets);
            createEffect(() => (fullConfigAtom(), runs.config++));
            createEffect(() => (settingsAtom(), runs.settings++));
            createEffect(() => (pinned(), runs.pinned++));
            createEffect(() => (widgets(), runs.widgets++));
            return dispose;
        });
        return { runs, dispose };
    }

    it("wakes no reader for an event that says what is known already", () => {
        applyFullConfig(config());
        const { runs, dispose } = readers();
        const first = fullConfigAtom();
        expect(runs).toEqual({ config: 1, settings: 1, pinned: 1, widgets: 1 });
        // srv sends it again when the file watcher sees the write srv made itself.
        applyFullConfig(again(config()));
        applyFullConfig(again(config()));
        expect(fullConfigAtom()).toBe(first);
        expect(runs).toEqual({ config: 1, settings: 1, pinned: 1, widgets: 1 });
        dispose();
    });

    it("wakes the readers of the setting that changed, not those of the rest", () => {
        applyFullConfig(config());
        const { runs, dispose } = readers();
        const next = again(config()) as unknown as { settings: Record<string, unknown> };
        next.settings["term:fontsize"] = 14;
        applyFullConfig(next as unknown as FullConfigType);
        expect(settingsAtom()["term:fontsize" as keyof SettingsType]).toBe(14);
        expect(runs).toEqual({ config: 2, settings: 2, pinned: 1, widgets: 1 });
        dispose();
    });

    it("wakes only the readers of the widgets when a widget changes", () => {
        applyFullConfig(config());
        const { runs, dispose } = readers();
        applyFullConfig(config({ widgets: { "defwidget@agent": { label: "Agent", blockdef: { meta: { view: "agent" } } } } }));
        expect(runs).toEqual({ config: 2, settings: 1, pinned: 1, widgets: 2 });
        dispose();
    });

    it("takes the first config and a config that went away", () => {
        const first = config();
        applyFullConfig(first);
        expect(fullConfigAtom()).toBe(first);
        applyFullConfig(null as unknown as FullConfigType);
        expect(fullConfigAtom()).toBeNull();
    });
});

describe("showSetting", () => {
    beforeEach(() => {
        setFullConfigAtom(null);
        applyFullConfig(config({ settings: { "pane:colors": { term: "green" } } }));
    });
    it("restores the latest server value when the newest optimistic save fails", () => {
        const undoFirst = showSetting("pane:colors", { term: "violet" });
        const undoSecond = showSetting("pane:colors", { term: "rose" });

        undoFirst();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "rose" });
        undoSecond();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "green" });
    });

    it("does not restore over a value that arrived from a late save", () => {
        const undo = showSetting("pane:colors", { term: "violet" });
        applyFullConfig(config({ settings: { "pane:colors": { term: "violet" } } }));
        undo();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "violet" });
    });

    it("restores a failed first save after the initial config load", () => {
        applyFullConfig(config({ settings: { "pane:colors": { term: "green" } } }));
        const undo = showSetting("pane:colors", { term: "violet" });
        undo();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "green" });
    });

    it("restores a failed save when boot only set the initial config atom", () => {
        applyFullConfig(null as unknown as FullConfigType);
        const initial = config({ settings: { "pane:colors": { term: "green" } } });
        setFullConfigAtom(initial);
        const undo = showSetting("pane:colors", { term: "violet" });
        undo();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "green" });
    });

    it("does not roll back a newer pick that repeats an older value", () => {
        const undoFirst = showSetting("pane:colors", { term: "violet" });
        showSetting("pane:colors", { term: "rose" });
        const undoThird = showSetting("pane:colors", { term: "violet" });
        undoFirst();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "violet" });
        undoThird();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "green" });
    });

    it("restores a setting removed by srv when its save fails", () => {
        applyFullConfig(config({ settings: { "pane:colors": { term: "green" } } }));
        const undo = showSetting("pane:colors", null);
        undo();
        expect(fullConfigAtom()?.settings["pane:colors"]).toEqual({ term: "green" });
    });
});
