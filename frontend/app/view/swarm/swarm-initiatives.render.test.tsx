// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's initiatives in its Fleet card, and what its Supervisor chip says of them.
 * docs/specs/SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24.md I5.
 */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SupervisorInitiative } from "@/types/rpc/SupervisorInitiative";

const rpc = vi.hoisted(() => ({ list: vi.fn(), save: vi.fn() }));
vi.mock("@/app/store/rpc-api", async (original) => {
    const real = await original<typeof import("@/app/store/rpc-api")>();
    return { ...real, RpcApi: { ...real.RpcApi, SupervisorInitiativesCommand: rpc.list, SupervisorSaveInitiativeCommand: rpc.save } };
});
const menu = vi.hoisted(() => ({ show: vi.fn() }));
vi.mock("@/app/element/ui/open-menu-at", async (original) => ({ ...(await original<typeof import("@/app/element/ui/open-menu-at")>()), openMenuAt: menu.show }));
vi.mock("@/app/store/global", async (original) => ({
    ...(await original<typeof import("@/app/store/global")>()),
    settingsAtom: () => ({ "supervisor:enabled": true }),
}));

import { initiativeSetBy, initiativeStanding, InitiativesPanel, looksPausedLine } from "./swarm-initiatives";
import { SupervisorChip, SupervisorWords } from "./swarm-supervisor";

const initiative = (over: Partial<SupervisorInitiative> = {}): SupervisorInitiative => ({
    id: "i1",
    name: "Nightly build green",
    aim: "The nightly build stays green.",
    signs: "",
    until_ms: 0,
    state: "active",
    set_by: "lead",
    set_by_name: "builder",
    set_at_ms: Date.UTC(2026, 11, 22, 12),
    finding_why: "",
    finding_at_ms: 0,
    reminded_at_ms: 0,
    reminders_paused: false,
    ...over,
});

const listed = (...initiatives: SupervisorInitiative[]) => ({ initiatives, paused: "" });

const panel = () => render(() => <InitiativesPanel blockId="pane-1" meta={{}} onClose={vi.fn()} />);

const button = (container: HTMLElement, words: string) =>
    [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === words)!;

beforeEach(() => {
    rpc.list.mockResolvedValue(listed(initiative()));
    rpc.save.mockResolvedValue(listed());
});

afterEach(() => {
    cleanup();
    rpc.list.mockReset();
    rpc.save.mockReset();
    menu.show.mockClear();
});

describe("what a row says", () => {
    it("names who set it, never the person for an agent", () => {
        expect(initiativeSetBy(initiative())).toContain("set by its lead builder");
        expect(initiativeSetBy(initiative({ set_by: "self" }))).toContain("set by the agent");
        expect(initiativeSetBy(initiative({ set_by: "person", set_by_name: "" }))).toContain("set by you");
    });

    it("says where it stands", () => {
        expect(initiativeStanding(initiative())).toBe("not looked at yet");
        expect(initiativeStanding(initiative({ state: "paused", finding: "slipped" }))).toBe("paused");
        expect(initiativeStanding(initiative({ reminders_paused: true }))).toContain("reminders stopped");
        expect(initiativeStanding(initiative({ finding: "on_course", finding_at_ms: 1 }))).toContain("on course");
        expect(initiativeStanding(initiative({ finding: "slipped", finding_at_ms: 1 }))).toContain("slipped");
        expect(initiativeStanding(initiative({ finding: "slipped", finding_at_ms: 1, reminded_at_ms: 1 }))).toContain("reminded");
    });
});

describe("InitiativesPanel", () => {
    it("lists the agent's initiatives and pauses one", async () => {
        const { container } = panel();
        await waitFor(() => expect(container.textContent).toContain("Nightly build green"));
        expect(rpc.list.mock.calls[0][1]).toEqual({ block_id: "pane-1" });
        fireEvent.click(button(container, "Pause"));
        expect(rpc.save.mock.calls[0][1]).toEqual({ block_id: "pane-1", id: "i1", state: "paused" });
    });

    it("adds one only with a name and an aim", async () => {
        rpc.list.mockResolvedValue(listed());
        const { container } = panel();
        await waitFor(() => expect(container.textContent).toContain("No initiatives."));
        fireEvent.click(button(container, "Add an initiative"));
        expect(button(container, "Save").disabled).toBe(true);
        fireEvent.input(container.querySelector("input")!, { target: { value: "Machines healthy" } });
        fireEvent.input(container.querySelector("textarea")!, { target: { value: "Every machine answers." } });
        fireEvent.submit(container.querySelector("form")!);
        await waitFor(() => expect(rpc.save).toHaveBeenCalled());
        expect(rpc.save.mock.calls[0][1]).toEqual({ block_id: "pane-1", id: undefined, name: "Machines healthy", aim: "Every machine answers.", signs: "", until_ms: 0 });
    });

    it("names every box of the form: a text box by its ghost text, the date beside it", async () => {
        rpc.list.mockResolvedValue(listed());
        const { container } = panel();
        await waitFor(() => expect(container.textContent).toContain("No initiatives."));
        fireEvent.click(button(container, "Add an initiative"));
        const labels = [...container.querySelectorAll("form label")];
        expect(labels.map((l) => l.textContent?.trim())).toEqual(["Name", "What should stay true", "Signs it is on course (optional)", "Ends on (optional)"]);
        const boxes = [...container.querySelectorAll<HTMLInputElement>("form input, form textarea")];
        expect(boxes.map((b) => b.placeholder)).toEqual(["Name", "What should stay true", "Signs it is on course (optional)", ""]);
        expect(labels.map((l) => l.classList.contains("ui-field-label--sr"))).toEqual([true, true, true, false]);
    });

    it("ends one only after it is confirmed in the panel", async () => {
        const { container } = panel();
        await waitFor(() => expect(container.textContent).toContain("Nightly build green"));
        fireEvent.click(button(container, "End"));
        expect(rpc.save).not.toHaveBeenCalled();
        fireEvent.click(button(container, "End initiative"));
        expect(rpc.save.mock.calls[0][1]).toEqual({ block_id: "pane-1", id: "i1", state: "ended" });
    });

    it("shows why a change was refused", async () => {
        rpc.save.mockRejectedValue(new Error("LIMIT: an agent has at most 3 active initiatives"));
        const { container } = panel();
        await waitFor(() => expect(container.textContent).toContain("Nightly build green"));
        fireEvent.click(button(container, "Pause"));
        await waitFor(() => expect(container.querySelector('[role="alert"]')?.textContent).toContain("at most 3"));
    });
});

// The pane's meta changes all the time, mostly for reasons that are not the initiatives'.
describe("InitiativesPanel while the pane changes under it", () => {
    const live = async () => {
        rpc.list.mockImplementation(async () => listed(initiative()));
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ title: "a" });
        const shown = render(() => <InitiativesPanel blockId="pane-1" meta={meta()} onClose={vi.fn()} />);
        await waitFor(() => expect(shown.container.textContent).toContain("Nightly build green"));
        const moves = async () => {
            setMeta({ title: "b" });
            setMeta({ title: "b", "supervisor:aims": { active: 1, slipped: true } });
            await waitFor(() => expect(rpc.list.mock.calls.length).toBeGreaterThan(1));
            await new Promise((done) => setTimeout(done, 0));
        };
        return { ...shown, setMeta, moves };
    };

    it("reads the list again only when the initiatives' summary moves", async () => {
        const { setMeta } = await live();
        setMeta({ title: "b" });
        setMeta({ title: "c" });
        await new Promise((done) => setTimeout(done, 0));
        expect(rpc.list.mock.calls.length).toBe(1);
    });

    it("keeps what is being typed in an open edit", async () => {
        const { container, moves } = await live();
        fireEvent.click(button(container, "Edit"));
        fireEvent.input(container.querySelector("input")!, { target: { value: "Half typed" } });
        await moves();
        expect(container.querySelector("input")!.value).toBe("Half typed");
    });

    it("keeps the question about ending one", async () => {
        const { container, moves } = await live();
        fireEvent.click(button(container, "End"));
        await moves();
        expect(button(container, "End initiative")).toBeTruthy();
    });

    it("keeps why a change was refused", async () => {
        rpc.save.mockRejectedValue(new Error("LIMIT: an agent has at most 3 active initiatives"));
        const { container, moves } = await live();
        fireEvent.click(button(container, "Pause"));
        await waitFor(() => expect(container.querySelector('[role="alert"]')).not.toBeNull());
        await moves();
        expect(container.querySelector('[role="alert"]')?.textContent).toContain("at most 3");
    });
});

describe("InitiativesPanel when nothing will look", () => {
    const shown = async (meta: Record<string, unknown>) => {
        const view = render(() => <InitiativesPanel blockId="pane-1" meta={meta} onClose={vi.fn()} />);
        await waitFor(() => expect(view.container.textContent).toContain("Nightly build green"));
        return view.container.textContent;
    };

    it("says the person's Off, and only the person's", async () => {
        expect(await shown({ "supervisor:mode": "off", "supervisor:setby": { rank: "person" } })).toContain("switched the Supervisor off for this agent");
        cleanup();
        expect(await shown({ "supervisor:mode": "off", "supervisor:setby": { rank: "lead" } })).not.toContain("switched");
    });
});

describe("InitiativesPanel rows", () => {
    it("show the aim, the end date and what slipped without hovering", async () => {
        rpc.list.mockResolvedValue(
            listed(initiative({ until_ms: Date.UTC(2027, 0, 15, 12), finding: "slipped", finding_at_ms: 1, finding_why: "Nothing has looked at the build." }))
        );
        const { container } = panel();
        await waitFor(() => expect(container.textContent).toContain("The nightly build stays green."));
        expect(container.textContent).toContain("until ");
        expect(container.textContent).toContain("Nothing has looked at the build.");
    });

    it("says who reworded one the agent set", () => {
        expect(initiativeSetBy(initiative({ set_by: "self", changed_by: "person" }))).toMatch(/set by the agent, .*changed by you$/);
    });
});

describe("InitiativesPanel's form", () => {
    const edited = async (over: Partial<SupervisorInitiative>) => {
        rpc.list.mockResolvedValue(listed(initiative(over)));
        const view = panel();
        await waitFor(() => expect(view.container.textContent).toContain("Nightly build green"));
        fireEvent.click(button(view.container, "Edit"));
        return view.container;
    };

    it("keeps an end time it did not touch", async () => {
        // Not at the end of its day, as an agent sets one.
        const until = new Date(2027, 0, 15, 14, 30).getTime();
        const container = await edited({ until_ms: until });
        fireEvent.submit(container.querySelector("form")!);
        await waitFor(() => expect(rpc.save).toHaveBeenCalled());
        expect(rpc.save.mock.calls[0][1].until_ms).toBe(until);
    });

    it("refuses a day that has passed, in words", async () => {
        const container = await edited({});
        fireEvent.input(container.querySelector('input[type="date"]')!, { target: { value: "2020-01-01" } });
        expect(container.querySelector('[role="alert"]')?.textContent).toContain("today or a later day");
        expect(button(container, "Save").disabled).toBe(true);
    });

    it("says beside Save why one was refused, without the code", async () => {
        rpc.save.mockRejectedValue(new Error("SET_BY_HIGHER: the person set this initiative"));
        const container = await edited({});
        fireEvent.submit(container.querySelector("form")!);
        await waitFor(() => expect(container.querySelector('form [role="alert"]')?.textContent).toBe("the person set this initiative"));
    });
});

describe("what is old and what is paused", () => {
    it("dates a finding of another day", () => {
        const long = new Date(2026, 0, 5, 9, 40).getTime();
        expect(initiativeStanding(initiative({ finding: "on_course", finding_at_ms: long }))).toMatch(/on course .*5.*9:40|on course .*Jan.*40/);
        expect(initiativeStanding(initiative({ finding: "on_course", finding_at_ms: Date.now() }))).not.toContain("Jan");
    });

    it("says the day's cap is the limit, and until when", () => {
        expect(looksPausedLine("24 looks today")).toMatch(/^Looks paused until .*\d.*: 24 a day is the most$/);
        expect(looksPausedLine("no judge can be used")).toBe("Looks paused: no judge can be used");
    });

    it("says on the row that all are paused, or that looks are", () => {
        const words = (summary: unknown) =>
            render(() => <SupervisorWords meta={{ agentProvider: "claude", "supervisor:aims": summary }} live={false} />).container.querySelector(".swarm-supervisor-aims")?.textContent;
        expect(words({ active: 0, slipped: false })).toBe("initiatives paused");
        cleanup();
        expect(words({ active: 2, slipped: false, paused: "24 looks today" })).toBe("looks paused");
    });
});

describe("the chip", () => {
    const meta = (summary: unknown) => ({ agentProvider: "claude", "supervisor:aims": summary });
    const chip = (summary: unknown, onInitiatives?: () => void) =>
        render(() => <SupervisorChip meta={meta(summary)} live={false} onSet={vi.fn()} onInitiatives={onInitiatives} />).container.querySelector<HTMLElement>(
            ".swarm-supervisor-chip"
        )!;
    const words = (summary: unknown) => render(() => <SupervisorWords meta={meta(summary)} live={false} />).container;

    it("counts the initiatives in words on the row, and says when one has slipped", () => {
        expect(words({ active: 2, slipped: false }).querySelector(".swarm-supervisor-aims")?.textContent).toBe("2 initiatives");
        expect(chip({ active: 2, slipped: false }).title).toContain("2 initiatives");
        cleanup();
        expect(words({ active: 1, slipped: false }).querySelector(".swarm-supervisor-aims")?.textContent).toBe("1 initiative");
        cleanup();
        expect(words({ active: 1, slipped: true }).textContent).toContain("slipped");
        expect(words({ active: 1, slipped: true }).querySelector(".ui-tag--warn")).not.toBeNull();
        expect(chip({ active: 1, slipped: true }).classList.contains("swarm-supervisor-chip--slipped")).toBe(true);
        cleanup();
        expect(words({ active: 1, slipped: false, stopped: true }).textContent).toContain("reminders stopped");
    });

    it("offers the initiatives in its menu where a card can show them", () => {
        const open = vi.fn();
        fireEvent.click(chip(undefined, open));
        const items = menu.show.mock.calls[0][0] as { label?: string; click?: () => void }[];
        items.find((i) => i.label === "Initiatives…")!.click!();
        expect(open).toHaveBeenCalled();
    });
});
