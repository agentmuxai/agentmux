// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Settings pane's Supervisor section: the master switch first with its explanation in both states, then every
 * limit and notice the Swarm's panel used to hold, with the same keys, defaults, bounds and descriptions.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ setConfig: vi.fn(), settings: { current: (() => ({})) as () => Record<string, unknown> } }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SetConfigCommand: h.setConfig } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => h.settings.current() }));

import { SETTINGS_INDEX, searchSettings } from "../settings-index";
import { SUPERVISOR_LIMITS, SUPERVISOR_NOTICES, SUPERVISOR_SETTINGS, SupervisorSection } from "./supervisor-section";

afterEach(() => {
    cleanup();
    h.setConfig.mockClear();
});

function withSettings(initial: Record<string, unknown>) {
    const [settings, setSettings] = createSignal(initial);
    h.settings.current = settings;
    return setSettings;
}

const rowIds = (c: HTMLElement) => [...c.querySelectorAll<HTMLElement>(".setting-row")].map((r) => r.id);

describe("the Supervisor section", () => {
    it("has the master switch first, then the workers' default, the judge, every limit, the stuck watch and the notices", () => {
        withSettings({});
        const { container } = render(() => <SupervisorSection />);
        expect(rowIds(container)).toEqual([
            "setting-supervisor.enabled",
            "setting-supervisor.autoworkers",
            "setting-supervisor.judge",
            "setting-supervisor.judge_othervendors",
            "setting-supervisor.judge_route",
            "setting-supervisor.judge_model",
            "setting-supervisor.judge_local",
            "setting-supervisor.steady_continuations",
            "setting-supervisor.steady_minutes",
            "setting-supervisor.drive_continuations",
            "setting-supervisor.drive_minutes",
            "setting-supervisor.noprogress",
            "setting-supervisor.quiet",
            "setting-supervisor.cooldown",
            "setting-supervisor.hourly",
            "setting-supervisor.daily",
            "setting-supervisor.daily_agent",
            "setting-supervisor.stuck_minutes",
            "setting-supervisor.stuck_toolminutes",
            "setting-supervisor.stuck_overlong",
            "setting-supervisor.initiatives_quiet",
            "setting-supervisor.initiatives_busy",
            "setting-supervisor.notify_needsyou",
            "setting-supervisor.notify_limit",
            "setting-supervisor.notify_failed",
            "setting-supervisor.notify_done",
        ]);
        expect(container.textContent).toContain("It judges an agent that has stayed quiet after a turn, with a small model (the judge above).");
    });

    it("explains the switch in both states: what it allows, and where an agent's mode is set", () => {
        for (const initial of [{}, { "supervisor:enabled": true }]) {
            withSettings(initial);
            const { container, unmount } = render(() => <SupervisorSection />);
            const text = container.querySelector("#setting-supervisor\\.enabled")!.textContent!;
            expect(text).toContain("keep agents going when a turn ends");
            expect(text).toContain("Set an agent's mode, Steady or Drive, from its row in Fleet");
            unmount();
        }
    });

    it("turning the switch on or off writes the master switch", () => {
        withSettings({});
        const off = render(() => <SupervisorSection />);
        fireEvent.click(off.container.querySelector("#setting-supervisor\\.enabled [role=switch]")!);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:enabled": true });
        off.unmount();
        withSettings({ "supervisor:enabled": true });
        const on = render(() => <SupervisorSection />);
        const sw = on.container.querySelector("#setting-supervisor\\.enabled [role=switch]")!;
        expect(sw.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(sw);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:enabled": false });
    });

    it("shows each limit at its default with its description, and a changed one writes its key", () => {
        withSettings({ "supervisor:drive:minutes": 45 });
        const { container } = render(() => <SupervisorSection />);
        const inputs = [...container.querySelectorAll<HTMLInputElement>(".setting-row input.setting-number:not(.setting-number--wide)")];
        expect(inputs.map((i) => Number(i.value))).toEqual([5, 0, 15, 45, 2, 10, 30, 60, 2000, 200, 20, 60, 45, 60, 180]);
        expect(container.textContent).toContain("Stop a Drive run after this long. 0 means no cap. 0 to 1440. Default 120.");
        fireEvent.input(inputs[2], { target: { value: "8" } });
        fireEvent.blur(inputs[2]);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:drive:continuations": 8 });
    });

    it("the limits match srv's keys, defaults and bounds", () => {
        expect(SUPERVISOR_LIMITS.map((l) => [l.key, l.fallback, l.min, l.max])).toEqual([
            ["supervisor:steady:continuations", 5, 1, 100],
            ["supervisor:steady:minutes", 0, 0, 1440],
            ["supervisor:drive:continuations", 15, 1, 100],
            ["supervisor:drive:minutes", 120, 0, 1440],
            ["supervisor:noprogress", 2, 1, 10],
            ["supervisor:quiet", 10, 0, 1440],
            ["supervisor:cooldown", 30, 0, 600],
            ["supervisor:hourly", 60, 0, 1000],
            ["supervisor:daily", 2000, 0, 100000],
            ["supervisor:daily:agent", 200, 0, 100000],
            ["supervisor:stuck:minutes", 20, 0, 1440],
            ["supervisor:stuck:toolminutes", 60, 1, 1440],
            ["supervisor:stuck:overlong", 45, 1, 1440],
            ["supervisor:initiatives:quiet", 60, 0, 1440],
            ["supervisor:initiatives:busy", 180, 0, 1440],
        ]);
        expect(SUPERVISOR_NOTICES.map((n) => n.key)).toEqual([
            "supervisor:notify:needsyou",
            "supervisor:notify:limit",
            "supervisor:notify:failed",
            "supervisor:notify:done",
        ]);
    });

    it("Claude judges agents on other providers only once that is switched on", () => {
        withSettings({});
        const { container } = render(() => <SupervisorSection />);
        const toggle = container.querySelector<HTMLElement>("#setting-supervisor\\.judge_othervendors [role=switch]")!;
        expect(toggle.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(toggle);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:judge:othervendors": true });
    });

    it("the judge's text fields are the usual wide text field, and the address of a model server a wider one", () => {
        const { container } = render(() => <SupervisorSection />);
        const field = (id: string) => container.querySelector<HTMLInputElement>(`#setting-supervisor\\.${id} input`)!;
        for (const id of ["judge_route", "judge_model"]) {
            expect(field(id).classList.contains("setting-text")).toBe(true);
            expect(field(id).classList.contains("setting-text--address")).toBe(false);
            expect(field(id).classList.contains("setting-number")).toBe(false);
        }
        expect(field("judge_local").classList.contains("setting-text")).toBe(true);
        expect(field("judge_local").classList.contains("setting-text--address")).toBe(true);
        expect(field("judge_local").placeholder).toBe("http://127.0.0.1:11434");
    });

    it("the judge's choice and text write their keys, an empty text clears it, and the workers' default is on until turned off", () => {
        withSettings({ "supervisor:judge": "route", "supervisor:judge:route": "openrouter", "supervisor:autoworkers": false });
        const { container } = render(() => <SupervisorSection />);
        const route = container.querySelector<HTMLInputElement>("#setting-supervisor\\.judge_route input")!;
        expect(route.value).toBe("openrouter");
        fireEvent.input(route, { target: { value: "  " } });
        fireEvent.blur(route);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:judge:route": null });
        const model = container.querySelector<HTMLInputElement>("#setting-supervisor\\.judge_model input")!;
        fireEvent.input(model, { target: { value: " some/model " } });
        fireEvent.blur(model);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:judge:model": "some/model" });
        const workers = container.querySelector("#setting-supervisor\\.autoworkers [role=switch]")!;
        expect(workers.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(workers);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:autoworkers": true });
    });

    it("each notice is on until turned off, and a toggle writes its key", () => {
        withSettings({ "supervisor:notify:limit": false });
        const { container } = render(() => <SupervisorSection />);
        const toggles = [...container.querySelectorAll<HTMLElement>("[id^='setting-supervisor.notify_'] [role=switch]")];
        expect(toggles.map((t) => t.getAttribute("aria-checked"))).toEqual(["true", "false", "true", "true"]);
        fireEvent.click(toggles[1]);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:notify:limit": true });
        fireEvent.click(toggles[3]);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "supervisor:notify:done": false });
    });
});

describe("the Supervisor settings in the search", () => {
    it("has one entry per row, all in the Supervisor section, and finds them by their words", () => {
        const entries = Object.values(SUPERVISOR_SETTINGS);
        expect(entries).toHaveLength(26);
        expect(entries.every((e) => e.section === "supervisor" && !e.opens)).toBe(true);
        for (const e of entries) expect(SETTINGS_INDEX).toContain(e);
        for (const [q, id] of [
            ["supervisor", "supervisor.enabled"],
            ["fleet budget", "supervisor.hourly"],
            ["quiet before judging", "supervisor.quiet"],
            ["least wait after a continuation", "supervisor.cooldown"],
            ["who runs the judge", "supervisor.judge"],
            ["stuck", "supervisor.stuck_minutes"],
            ["idle before a look", "supervisor.initiatives_quiet"],
            ["supervisor:notify:done", "supervisor.notify_done"],
        ] as const) {
            expect(searchSettings(SETTINGS_INDEX, q).map((e) => e.id), q).toContain(id);
        }
    });
});
