// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import type { PanePlan } from "./destination-meta";
import { focusClaimedAway, focusHeldPlace, readClaimStamps, releasePaneFocus } from "@/util/link-focus";
import { DEEPLINKS, deepLinkView } from "./registry";
import {
    AGENT_PANES_PER_TAB,
    Executor,
    PERSON_OPENS_PER_SECOND,
    replaceRule,
    TYPING_MAX_WAIT_MS,
    type ExecutorDeps,
    type PaneFacts,
} from "./open";
import type { OpenSource } from "./open-types";

const PERSON: OpenSource = { kind: "person", via: "click" };
const AGENT: OpenSource = { kind: "agent", agentId: "sorrel", pane: "conv", requestId: "r1" };

/** A window of panes held in memory: `panes` by block id, each with its view, meta and tab. */
function fakeWindow(start: Record<string, { view: string; tab?: string; facts?: Partial<PaneFacts> }> = {}) {
    let clock = 1_000_000;
    let next = 1;
    const panes = new Map<string, { view: string; meta: Record<string, unknown>; tab: string; facts: Partial<PaneFacts> }>();
    for (const [id, p] of Object.entries(start)) panes.set(id, { view: p.view, meta: { view: p.view }, tab: p.tab ?? "t1", facts: p.facts ?? {} });
    panes.set("conv", { view: "agent", meta: { view: "agent" }, tab: "t1", facts: {} });
    const make = (plan: PanePlan, tab = "t1") => {
        const id = `b${next++}`;
        panes.set(id, { view: plan.view, meta: { ...plan.meta }, tab, facts: {} });
        return id;
    };
    const calls = { person: 0, withoutFocus: 0, stack: 0, setMeta: [] as [string, Record<string, unknown>][], announced: [] as string[], located: [] as string[] };
    let input = { lastKeyAt: Number.NEGATIVE_INFINITY, recording: false, composing: false };
    const deps: ExecutorDeps = {
        now: () => clock,
        sleep: async (ms) => {
            clock += ms;
        },
        translate: (k) => ({ "deeplinks.views.settings": "Settings", "settings.sections.recording": "Recording" })[k] ?? k,
        async openForPerson(plan, how) {
            calls.person++;
            if (!how.newPane && !how.floating) {
                const found = how.originBlockId && panes.has(how.originBlockId) ? how.originBlockId : await deps.findPane(plan);
                if (found) {
                    await deps.setMeta(found, plan.focusMeta);
                    return found;
                }
            }
            return make(plan);
        },
        async findPane(plan, tabId = "t1") {
            for (const [id, p] of panes) if (p.view === plan.view && p.tab === tabId) return id;
            return null;
        },
        async setMeta(blockId, meta) {
            calls.setMeta.push([blockId, meta]);
            const p = panes.get(blockId);
            if (p) p.meta = { ...p.meta, ...meta };
        },
        async showWithoutFocus() {},
        async openWithoutFocus(plan, at) {
            calls.withoutFocus++;
            return make(plan, at.tabId ?? "t1");
        },
        async stackOnto(plan) {
            calls.stack++;
            return make(plan);
        },
        paneFacts(blockId) {
            const p = panes.get(blockId);
            return p ? { view: p.view, ...p.facts } : undefined;
        },
        tabOf: (blockId) => panes.get(blockId)?.tab,
        shownTab: () => "t1",
        tabExists: (tabId) => tabId === "t1" || tabId === "t2",
        settingExists: async (id) => id === "recording.engine",
        vaultEntryExists: async (id) => id === "e_ab12cd34",
        connectorExists: async (key) => key === "github",
        locate: (blockId) => calls.located.push(blockId),
        announce: (text) => calls.announced.push(text),
        personInput: () => input,
        openExternal: vi.fn(async () => {}),
        openBrowserPane: vi.fn(async () => "web1"),
    };
    return {
        deps,
        panes,
        calls,
        tick: (ms: number) => (clock += ms),
        setInput: (i: typeof input) => (input = i),
        now: () => clock,
    };
}

describe("openDestination: outcomes", () => {
    it("opens a new pane, then reuses it for the same destination and reveals again (R4)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const first = await ex.open("agentmux://settings/recording", { source: PERSON });
        expect(first.outcome).toBe("opened");
        expect(first.label).toBe("Settings › Recording");
        w.tick(1000);
        const again = await ex.open("agentmux://settings/recording", { source: PERSON });
        expect(again.outcome).toBe("reused");
        expect(again.blockId).toBe(first.blockId);
        expect(w.calls.setMeta.at(-1)).toEqual([first.blockId, { "settings:section": "recording" }]);
    });

    it("refuses a link the parser refuses, and a later build's view as not_yet", async () => {
        const ex = new Executor(fakeWindow().deps);
        expect((await ex.open("agentmux://nowhere", { source: PERSON })).reason?.code).toBe("invalid_link");
        expect((await ex.open("https://example.com", { source: PERSON })).reason?.code).toBe("invalid_link");
        expect((await ex.open("agentmux://statusbar/cpu", { source: PERSON })).reason?.code).toBe("not_yet");
        expect((await ex.open("agentmux://term/b1", { source: AGENT })).reason?.code).toBe("not_yet");
    });

    it("takes a request and a parsed link through the same reading as a string (one validation path)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const out = await ex.open({ view: "kanban", place: "task", values: { task: 12 } }, { source: PERSON });
        expect(out.outcome).toBe("opened");
        expect(w.panes.get(out.blockId!)?.meta["kanban:open"]).toBe("12");
        expect((await ex.open({ view: "kanban", place: "task", values: { task: -1 } }, { source: PERSON })).reason?.code).toBe("invalid_link");
        expect((await ex.open({ view: "settings", place: "nowhere" }, { source: PERSON })).reason?.code).toBe("invalid_link");
    });

    it("opens the requests the app's own openers make, and refuses a view's bare name as a link (R15)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        // openSettingsAt("kanban", "work") and the LAN peer row's Swarm button.
        const settings = await ex.open({ view: "settings", place: "section", values: { section: "kanban" }, params: { board: "work" } }, { source: PERSON });
        expect(settings.outcome).toBe("opened");
        expect(w.panes.get(settings.blockId!)?.meta["settings:section"]).toBe("kanban");
        w.tick(1000);
        expect((await ex.open({ view: "swarm" }, { source: PERSON })).outcome).toBe("opened");
        expect((await ex.open("swarm", { source: PERSON })).reason?.code).toBe("invalid_link");
    });

    it("opens the view with place missing when the place is gone (§8)", async () => {
        const ex = new Executor(fakeWindow().deps);
        const gone = await ex.open("agentmux://settings/recording#recording.gone", { source: PERSON });
        expect(gone.outcome).toBe("opened");
        expect(gone.place).toBe("missing");
        const there = await ex.open("agentmux://settings/recording#recording.engine", { source: PERSON });
        expect(there.place).toBeUndefined();
        expect((await ex.open("agentmux://vault/entry/e_ab12cd34", { source: PERSON })).place).toBeUndefined();
        expect((await ex.open("agentmux://vault/entry/e_ffff0000", { source: PERSON })).place).toBe("missing");
    });

    it("opens Connectors with place missing for a card no connector has (SPEC_DEEP_LINK_FOCUS step 6)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        expect((await ex.open("agentmux://connectors/accounts#github", { source: PERSON })).place).toBeUndefined();
        w.tick(1000);
        expect((await ex.open("agentmux://connectors/accounts#nowhere", { source: PERSON })).place).toBe("missing");
    });

    it("asks the place a person's click reveals to take focus, and never for an agent's open (G13)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const mine = await ex.open("agentmux://settings/recording#recording.engine", { source: PERSON });
        expect(w.panes.get(mine.blockId!)?.meta["deeplink:focus"]).toBe(true);
        // A Kanban task's drawer is a place too (SPEC_DEEP_LINK_FOCUS step 3); a board is not.
        const task = await ex.open("agentmux://kanban/task/3", { source: PERSON });
        expect(w.panes.get(task.blockId!)?.meta["deeplink:focus"]).toBe(true);
        expect(typeof w.panes.get(task.blockId!)?.meta["deeplink:claim"]).toBe("number");
        const plain = await ex.open("agentmux://vault/cards", { source: PERSON });
        expect(w.panes.get(plain.blockId!)?.meta["deeplink:focus"]).toBeUndefined();
        // An agent's open asks nothing, and clears an ask in a pane it reuses.
        const theirs = await ex.open("agentmux://vault/entry/e_ab12cd34", { source: AGENT });
        expect(w.panes.get(theirs.blockId!)?.meta["deeplink:focus"] ?? null).toBeNull();
    });

    it("claims the pane's default focus for a place inside it, a person's open and an agent's alike (SPEC_DEEP_LINK_FOCUS F1)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const row = await ex.open("agentmux://settings/recording#recording.engine", { source: PERSON });
        expect(focusHeldPlace(row.blockId!)).toBe(true);
        releasePaneFocus(row.blockId!);
        w.tick(1000);
        const entry = await ex.open("agentmux://vault/entry/e_ab12cd34", { source: AGENT });
        expect(focusHeldPlace(entry.blockId!)).toBe(true);
        releasePaneFocus(entry.blockId!);
        w.tick(1000);
        const section = await ex.open("agentmux://settings/sounds", { source: PERSON });
        expect(focusHeldPlace(section.blockId!)).toBe(false);
    });

    it("claims before the open can focus the pane: a new pane's meta carries the claim, a found pane is claimed first", async () => {
        const w = fakeWindow({ s1: { view: "settings" } });
        const open = w.deps.openForPerson;
        let claimedAtOpen: boolean | undefined;
        w.deps.openForPerson = async (plan, how) => {
            claimedAtOpen = focusHeldPlace("s1");
            return open(plan, how);
        };
        const ex = new Executor(w.deps);
        const found = await ex.open("agentmux://settings/recording#recording.engine", { source: PERSON });
        expect(found.blockId).toBe("s1");
        expect(claimedAtOpen).toBe(true);
        releasePaneFocus("s1");
        w.tick(1000);
        const fresh = await ex.open("agentmux://vault/entry/e_ab12cd34", { source: PERSON });
        // On the wall clock the claim ends by, not the executor's own (performance.now() in a window).
        const at = w.panes.get(fresh.blockId!)?.meta["deeplink:claim"] as number;
        expect(Math.abs(Date.now() - at)).toBeLessThan(1000);
        // Read by the claim as the window reads it: the new pane's filter waits for the place.
        readClaimStamps((id) => w.panes.get(id)?.meta["deeplink:claim"] as number | undefined);
        try {
            // A field of that pane (this file runs without a DOM).
            const filter = { closest: () => ({ dataset: { blockid: fresh.blockId } }) } as unknown as Element;
            expect(focusClaimedAway(filter)).toBe(true);
        } finally {
            readClaimStamps(() => undefined);
        }
        releasePaneFocus(fresh.blockId!);
        w.tick(1000);
        await ex.open("agentmux://settings/sounds", { source: PERSON });
        expect(w.calls.setMeta.at(-1)?.[1]["deeplink:claim"]).toBeUndefined();
    });
});

describe("agent opens", () => {
    it("clear a person's ask left in a pane they reuse, so the place an agent opens never takes focus (G13)", async () => {
        const w = fakeWindow({ s1: { view: "settings" } });
        const ex = new Executor(w.deps);
        await ex.open("agentmux://settings/recording#recording.engine", { source: PERSON });
        expect(w.panes.get("s1")?.meta["deeplink:focus"]).toBe(true);
        w.tick(1000);
        const theirs = await ex.open("agentmux://settings/recording#recording.engine", { source: AGENT });
        expect(theirs.blockId).toBe("s1");
        expect(w.panes.get("s1")?.meta["deeplink:focus"]).toBeNull();
    });

    it("open beside the conversation without focus, and are announced politely (G13)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const out = await ex.open("agentmux://settings/recording", { source: AGENT });
        expect(out.outcome).toBe("opened");
        expect(w.calls.person).toBe(0);
        expect(w.calls.withoutFocus).toBe(1);
        expect(w.calls.announced).toEqual(["Opened Settings › Recording beside this conversation"]);
        expect(w.calls.located).toEqual([out.blockId]);
    });

    it("are refused another window", async () => {
        const ex = new Executor(fakeWindow().deps);
        expect((await ex.open("agentmux://history", { source: AGENT, target: { kind: "window" } })).reason?.code).toBe("another_window");
    });

    it("need the named tab to exist", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        expect((await ex.open("agentmux://history", { source: AGENT, target: { kind: "tab", tabId: "gone" } })).reason?.code).toBe("not_open");
        const out = await ex.open("agentmux://history", { source: AGENT, target: { kind: "tab", tabId: "t2" } });
        expect(w.panes.get(out.blockId!)?.tab).toBe("t2");
    });

    it("stop at the caps of unused panes", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const views = ["memory", "atlas", "swarm", "drone", "toolchain", "tower", "help", "shortcuts", "sysinfo"];
        const outs = [];
        for (const v of views) outs.push(await ex.open(`agentmux://${v}`, { source: AGENT }));
        expect(outs.slice(0, AGENT_PANES_PER_TAB).every((o) => o.outcome === "opened")).toBe(true);
        expect(outs[AGENT_PANES_PER_TAB].reason?.code).toBe("too_many_panes");
        // One the person used no longer counts.
        w.panes.get(outs[0].blockId!)!.facts.usedByPerson = true;
        expect((await ex.open("agentmux://sysinfo", { source: AGENT })).outcome).toBe("opened");
    });

    it("wait while the person types, at most ten seconds", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        w.setInput({ lastKeyAt: w.now(), recording: false, composing: true });
        const start = w.now();
        const out = await ex.open("agentmux://history", { source: AGENT });
        expect(out.outcome).toBe("opened");
        expect(w.now() - start).toBeGreaterThanOrEqual(TYPING_MAX_WAIT_MS);
        expect(w.now() - start).toBeLessThan(TYPING_MAX_WAIT_MS + 1000);
    });

    it("reuse a named pane of the same view, and open beside one with work in it (R5)", async () => {
        const w = fakeWindow({ s1: { view: "settings" }, ed: { view: "editor", facts: { editorDirty: true } } });
        const ex = new Executor(w.deps);
        const reused = await ex.open("agentmux://settings/recording", { source: AGENT, target: { kind: "pane", blockId: "s1" } });
        expect(reused).toMatchObject({ outcome: "reused", blockId: "s1" });
        const beside = await ex.open("agentmux://history", { source: AGENT, target: { kind: "pane", blockId: "ed" } });
        expect(beside.outcome).toBe("opened");
        expect(beside.blockId).not.toBe("ed");
        expect(beside.reason?.code).toBe("would_replace");
        expect(w.panes.get("ed")?.view).toBe("editor");
    });
});

describe("R5: never replaced", () => {
    const view = "help";
    it.each<[string, PaneFacts]>([
        ["an agent pane with a running agent", { view: "agent", agentRunning: true, openedBy: "sorrel" }],
        ["a terminal with a process", { view: "term", termProcess: true, openedBy: "sorrel" }],
        ["an editor with unsaved changes", { view: "editor", editorDirty: true, openedBy: "sorrel" }],
        ["a browser pane", { view: "browser", openedBy: "sorrel" }],
        ["a pane the person has used", { view: "atlas", usedByPerson: true, openedBy: "sorrel" }],
        ["a pane another agent opened", { view: "atlas", openedBy: "other" }],
        ["a pane the person opened", { view: "atlas" }],
    ])("%s", (_name, facts) => {
        expect(replaceRule(facts, view, AGENT)).toBe("never");
    });

    it("a pane of the same view is reused, and one the agent opened and nobody used may be replaced", () => {
        expect(replaceRule({ view }, view, AGENT)).toBe("reuse");
        expect(replaceRule({ view: "atlas", openedBy: "sorrel" }, view, AGENT)).toBe("replace");
        expect(replaceRule({ view: "atlas", openedBy: "sorrel" }, view, PERSON)).toBe("never");
    });
});

describe("person opens", () => {
    it("are at most five a second (G11)", async () => {
        const ex = new Executor(fakeWindow().deps);
        const views = ["memory", "atlas", "swarm", "drone", "toolchain", "tower"];
        const outs = [];
        for (const v of views) outs.push(await ex.open(`agentmux://${v}`, { source: PERSON }));
        expect(outs.slice(0, PERSON_OPENS_PER_SECOND).every((o) => o.outcome !== "refused")).toBe(true);
        expect(outs[PERSON_OPENS_PER_SECOND].reason?.code).toBe("rate_limited");
    });

    it("are one open per click: the same destination asked again while it runs is the same open (G10)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const [a, b] = await Promise.all([ex.open("agentmux://history", { source: PERSON }), ex.open("agentmux://history", { source: PERSON })]);
        expect(a).toBe(b);
        expect(w.calls.person).toBe(1);
    });

    it("never go through the agent path, and move nothing on their own (G13: focus is the window opener's)", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        await ex.open("agentmux://history", { source: PERSON });
        expect(w.calls.withoutFocus).toBe(0);
        expect(w.calls.announced).toEqual([]);
    });

    it("applies a cross-link to the pane it was clicked in when two Drone panes are open", async () => {
        const w = fakeWindow({ "drone-1": { view: "drone" }, "drone-2": { view: "drone" } });
        const ex = new Executor(w.deps);
        const out = await ex.open("agentmux://drone/job/j-9", { source: PERSON, target: { kind: "pane", blockId: "drone-2" } });
        expect(out).toMatchObject({ outcome: "reused", blockId: "drone-2" });
        expect(w.calls.setMeta).toContainEqual(["drone-2", expect.objectContaining({ "drone:section": "runs", "drone:job": "j-9" })]);
        expect(w.calls.setMeta.some(([id]) => id === "drone-1")).toBe(false);
        expect(w.panes.get("drone-1")?.meta["drone:job"]).toBeUndefined();
    });

    it("does not treat the same job clicked in two Drone panes as one in-flight open", async () => {
        const w = fakeWindow({ "drone-1": { view: "drone" }, "drone-2": { view: "drone" } });
        const ex = new Executor(w.deps);
        const [a, b] = await Promise.all([
            ex.open("agentmux://drone/job/j-9", { source: PERSON, target: { kind: "pane", blockId: "drone-1" } }),
            ex.open("agentmux://drone/job/j-9", { source: PERSON, target: { kind: "pane", blockId: "drone-2" } }),
        ]);
        expect([a.blockId, b.blockId]).toEqual(["drone-1", "drone-2"]);
        expect(a).not.toBe(b);
        expect(w.calls.person).toBe(2);
        expect(w.calls.setMeta).toContainEqual(["drone-1", expect.objectContaining({ "drone:job": "j-9" })]);
        expect(w.calls.setMeta).toContainEqual(["drone-2", expect.objectContaining({ "drone:job": "j-9" })]);
    });
});

describe("opens from another program (G4e)", () => {
    const OS: OpenSource = { kind: "os" };

    it("bring the view's pane forward in this window, or make one, and say where it went", async () => {
        const w = fakeWindow({ s1: { view: "settings" } });
        const ex = new Executor(w.deps);
        const out = await ex.open("agentmux://settings/recording", { source: OS });
        expect(out).toMatchObject({ outcome: "reused", blockId: "s1" });
        expect(w.panes.get("s1")!.meta["settings:section"]).toBe("recording");
        const made = await ex.open("agentmux://help", { source: OS });
        expect(made.outcome).toBe("opened");
        expect(w.calls.announced).toEqual(["Opened Settings › Recording from a link in another program", expect.stringContaining("from a link in another program")]);
    });

    it("take no focus, the pane's default field included: never the person's opener, which focuses the pane", async () => {
        const w = fakeWindow({ k1: { view: "kanban" } });
        w.panes.get("k1")!.meta["deeplink:focus"] = true;
        const ex = new Executor(w.deps);
        await ex.open("agentmux://kanban/task/12", { source: OS });
        const meta = w.panes.get("k1")!.meta;
        expect(meta["kanban:open"]).toBe("12");
        expect(meta["deeplink:focus"]).toBeNull();
        const made = await ex.open("agentmux://help", { source: OS });
        expect(w.panes.get(made.blockId!)?.tab).toBe("t1");
        expect(w.calls.person).toBe(0);
        expect(w.calls.withoutFocus).toBe(1);
        expect(w.calls.located).toEqual(["k1", made.blockId]);
    });

    it("never make a new or floating pane, whatever the options say, and never go through the agent path", async () => {
        const w = fakeWindow({ s1: { view: "settings" } });
        const ex = new Executor(w.deps);
        const out = await ex.open("agentmux://settings", { source: OS, newPane: true, floating: true, target: { kind: "new" } });
        expect(out).toMatchObject({ outcome: "reused", blockId: "s1" });
        expect(w.calls.withoutFocus + w.calls.stack + w.calls.person).toBe(0);
    });

    it("show a pane of a view that is not public with nothing selected in it", async () => {
        const w = fakeWindow({ m1: { view: "memory" }, a1: { view: "audit" }, v1: { view: "vault" } });
        Object.assign(w.panes.get("m1")!.meta, { "memory:agent": "sorrel" });
        Object.assign(w.panes.get("a1")!.meta, { "audit:agent": "sorrel", "audit:sound": "b|e|1|2" });
        Object.assign(w.panes.get("v1")!.meta, { "vault:entry-link": "e_ab12cd34", "vault:request": "r1" });
        const ex = new Executor(w.deps);
        for (const link of ["agentmux://memory", "agentmux://audit", "agentmux://vault"]) {
            expect((await ex.open(link, { source: OS })).outcome).toBe("reused");
            w.tick(1000);
        }
        expect(w.panes.get("m1")!.meta).toMatchObject({ "memory:agent": null, "deeplink:reset": expect.any(Number) });
        expect(w.panes.get("a1")!.meta).toMatchObject({ "audit:agent": "", "audit:sound": null, "audit:message": null });
        expect(w.panes.get("v1")!.meta).toMatchObject({ "vault:entry-link": null, "vault:request": null, "vault:focus": null, "deeplink:reset": expect.any(Number) });
    });

    it("leave a public view's pane as it is beyond the link's own place", async () => {
        const w = fakeWindow({ k1: { view: "kanban" } });
        await new Executor(w.deps).open("agentmux://kanban", { source: OS });
        expect(Object.keys(w.panes.get("k1")!.meta).sort()).toEqual(["deeplink:focus", "view"]);
    });

    it("refuse a destination shown by path, which srv's guard refuses first", async () => {
        const w = fakeWindow();
        const out = await new Executor(w.deps).open("agentmux://files/%2Fhome%2Fme", { source: OS });
        expect(out.reason?.code).toBe("not_allowed");
        expect(w.calls.person).toBe(0);
    });
});

describe("G1: opening a first-build destination changes nothing and runs nothing", () => {
    // Every first-build view at its plain form: the open writes pane meta, and nothing else the window does is called.
    const links = DEEPLINKS.views.filter((v) => v.build <= DEEPLINKS.build && !v.requiresPlace).map((v) => `agentmux://${v.id}`);
    it.each(links)("%s", async (link) => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const out = await ex.open(link, { source: AGENT });
        expect(out.outcome).not.toBe("refused");
        expect(deepLinkView(link.slice("agentmux://".length))?.effect).toBe("none");
        expect(w.deps.openExternal).not.toHaveBeenCalled();
        expect(w.deps.openBrowserPane).not.toHaveBeenCalled();
        // The only writes are to the opened pane's own meta.
        for (const [blockId] of w.calls.setMeta) expect(blockId).toBe(out.blockId);
    });
});

describe("wrappers", () => {
    it("openTask and openFile are one openDestination each", async () => {
        const w = fakeWindow();
        const ex = new Executor(w.deps);
        const ws = ex.wrappers();
        const task = await ws.openTask({ number: 12, board: "work" }, { source: PERSON });
        expect(w.panes.get(task.blockId!)?.meta["kanban:open"]).toBe("work#12");
        w.tick(1000);
        const file = await ws.openFile({ path: "C:/work/a.ts", line: 3 }, { source: PERSON });
        expect(w.panes.get(file.blockId!)?.meta).toMatchObject({ view: "editor", file: "C:/work/a.ts", "editor:line": 3 });
    });

    it("openUrl: the person's browser, or a browser pane when floating", async () => {
        const w = fakeWindow();
        const ws = new Executor(w.deps).wrappers();
        expect((await ws.openUrl("https://example.com", { source: PERSON })).outcome).toBe("opened");
        expect(w.deps.openExternal).toHaveBeenCalledWith("https://example.com");
        expect((await ws.openUrl("https://example.com", { source: PERSON, floating: true })).blockId).toBe("web1");
        expect((await ws.openUrl("file:///etc/passwd", { source: PERSON })).reason?.code).toBe("invalid_link");
    });

    it("openAgent and openTab are build 2", async () => {
        const ws = new Executor(fakeWindow().deps).wrappers();
        expect((await ws.openAgent({ id: "a", drawnByApp: true }, { source: PERSON })).reason?.code).toBe("not_yet");
        expect((await ws.openTab({ tabId: "t1" }, { source: PERSON })).reason?.code).toBe("not_yet");
    });

    it("canOpen answers without opening anything", () => {
        const w = fakeWindow();
        const ws = new Executor(w.deps).wrappers();
        expect(ws.canOpen("agentmux://settings/recording", PERSON)).toEqual({ ok: true, label: "Settings › Recording" });
        expect(ws.canOpen("agentmux://statusbar/cpu", PERSON)).toMatchObject({ ok: false, code: "not_yet" });
        expect(w.calls.person + w.calls.withoutFocus).toBe(0);
    });
});

describe("a link to a place on another computer (host, build 4d)", () => {
    const peers = (now: number) => [
        { hostname: "Laptop", channel: "stable", seenAtMs: now - 5_000 },
        { hostname: "buildbox", channel: "stable", seenAtMs: now - 10 * 60_000 },
    ];
    function onNetwork() {
        const w = fakeWindow();
        const ex = new Executor({ ...w.deps, peers: () => peers(w.now()), thisComputer: () => "Studio" });
        return { w, ex };
    }

    it("opens nothing on a peer that is on the network, and says where it is with the link to open there", async () => {
        const { w, ex } = onNetwork();
        for (const source of [PERSON, AGENT, { kind: "os" } as OpenSource]) {
            const out = await ex.open("agentmux://kanban/task/12?host=laptop", { source });
            expect(out.outcome).toBe("refused");
            expect(out.reason).toEqual({ code: "on_another_computer", text: "That place is on laptop. AgentMux opens a place only on the computer it is on." });
            expect(out.remedy?.link).toBe("agentmux://kanban/task/12");
        }
        expect(w.panes.size).toBe(1);
        expect(w.calls.setMeta).toEqual([]);
    });

    it("says when the peer is offline, or when no computer of that name is on the network", async () => {
        const { ex } = onNetwork();
        expect((await ex.open("agentmux://help?host=buildbox", { source: PERSON })).reason?.text).toBe(
            "That place is on buildbox, which hasn't been seen on your network for 10 minutes."
        );
        expect((await ex.open("agentmux://help?host=attic", { source: PERSON })).reason?.text).toBe(
            "That place is on attic, and no computer of that name is on your network."
        );
        expect((await ex.open("agentmux://help?host=laptop%2Fdev", { source: PERSON })).reason?.text).toContain("no computer of that name");
        expect(ex.canOpen("agentmux://help?host=laptop", PERSON)).toMatchObject({ ok: false, code: "on_another_computer" });
    });

    it("opens a link that names this computer here; one with a channel names another AgentMux on it", async () => {
        const { ex } = onNetwork();
        expect((await ex.open("agentmux://help?host=studio", { source: PERSON })).outcome).toBe("opened");
        expect((await ex.open("agentmux://settings?host=studio%2Fstable", { source: PERSON })).reason?.code).toBe("on_another_computer");
    });
});

describe("a view this surface lacks (R18)", () => {
    it("opens a view the surface has, and refuses one it lacks with what would work, opening nothing", async () => {
        const w = fakeWindow();
        const web = new Executor({ ...w.deps, surface: () => "web" });
        expect((await web.open("agentmux://settings/recording", { source: PERSON })).outcome).toBe("opened");
        const mobile = new Executor({ ...w.deps, surface: () => "mobile" });
        const out = await mobile.open("agentmux://kanban/task/12", { source: PERSON });
        expect(out.outcome).toBe("refused");
        expect(out.reason?.code).toBe("not_on_this_surface");
        expect(out.remedy?.text).toBe("Open it in AgentMux on your computer.");
        expect(mobile.canOpen("agentmux://help", PERSON)).toMatchObject({ ok: false, code: "not_on_this_surface" });
        expect(w.panes.size).toBe(2);
    });

    it("on the desktop, every view of this build opens (no surface given is the desktop)", async () => {
        const ex = new Executor(fakeWindow().deps);
        expect((await ex.open("agentmux://help", { source: PERSON })).outcome).toBe("opened");
    });
});
