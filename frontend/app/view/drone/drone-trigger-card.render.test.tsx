// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The When-to-run card at the top of the canvas names what starts the drone: a run by hand, and each trigger saved
// with the drone, with its actions. It is a view of the draft's triggers, not a node of the graph. Real
// DroneViewModel and DroneView; only RPC is mocked.

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

let savedTriggers: unknown[] = [];
const jobsAct = vi.fn((_req: unknown) => Promise.resolve({ ok: true, run_id: null, outcome: null, error: null }));
const upsertDrone = vi.fn((_req: unknown) => Promise.resolve({ id: "drone-1", name: "", graph: { nodes: [], edges: [] }, triggers: [] }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        ListBundlesCommand: () => Promise.resolve([]),
        GetDroneCommand: () => Promise.resolve({ id: "drone-1", triggers: savedTriggers }),
        GetDroneStateCommand: () => Promise.resolve({ revision: 1 }),
        UpsertDroneCommand: (_client: unknown, req: unknown) => upsertDrone(req),
        JobsActCommand: (_client: unknown, req: unknown) => jobsAct(req),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";
import { triggerKindIcon, triggerKindLabel } from "./drone-trigger-kind";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";

let model: DroneViewModel | null = null;

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
    savedTriggers = [];
    jobsAct.mockClear();
    jobsAct.mockResolvedValue({ ok: true, run_id: null, outcome: null, error: null });
    upsertDrone.mockClear();
});

const trigger = (over: Partial<DroneTrigger>): DroneTrigger => ({
    id: "t1",
    name: "Nightly",
    enabled: true,
    paused_reason: "",
    kind: "cron",
    cron: "0 9 * * *",
    tz: "UTC",
    source: "",
    delay: 0,
    max_per_hour: 0,
    policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"] },
    owner: "",
    created_by: "",
    created_by_uid: "",
    last_written_by: "",
    outputs: [],
    secrets: [],
    ...over,
});

function mount(triggers: DroneTrigger[]) {
    model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
    model.showCanvas();
    model.setPayloadSchema({ by_hand: [], triggers: [], jobs: [] });
    for (const t of triggers) model.upsertTrigger(t);
    return render(() => <DroneView model={model!} />);
}

const tiles = (root: HTMLElement) => [...root.querySelectorAll(".drone-trigger-tile")].map((r) => r.textContent?.replace(/\s+/g, " ").trim());
const tileNamed = (root: HTMLElement, name: string) => [...root.querySelectorAll(".drone-trigger-tile")].find((r) => r.textContent?.includes(name))!;

describe("the When-to-run card", () => {
    it("offers a run by hand with no trigger, and is not a node of the graph", () => {
        const { container } = mount([]);
        expect(container.querySelector(".drone-trigger-title")?.textContent).toBe("When to run");
        expect(tiles(container)).toEqual(["By hand▶ Run"]);
        expect(container.textContent).toContain("Nothing starts this drone on its own yet");
        expect(model!.draftAtom().graph.nodes).toHaveLength(0);
    });

    it("lists each trigger as a tile with how it starts and what you can do to it", () => {
        const { container } = mount([
            trigger({ id: "a", name: "Nightly" }),
            trigger({ id: "b", name: "Issues", kind: "event", source: "poll", cron: "", tz: "" }),
            trigger({ id: "c", name: "Odd", kind: "future_kind", cron: "", tz: "" }),
        ]);
        const texts = tiles(container).join(" | ");
        expect(texts).toContain("NightlyOn a schedule");
        expect(texts).toContain("Issuespoll");
        expect(texts).toContain("Oddfuture_kind");
        expect(texts).toContain("Run now");
        expect(texts).toContain("Pause");
        expect(texts).toContain("Delete");
    });

    it("says, beside a new time, that a trigger which is off stays off until Resume", () => {
        const line = "This trigger is off. Save the drone, then press Resume on it to run at this time.";
        const once = { kind: "once", cron: "", tz: "", at: Date.now() - 60_000 };
        const { container } = mount([
            trigger({ id: "o", name: "Reminder", ...once, enabled: false, paused_reason: "once fired" }),
            trigger({ id: "n", name: "Later", ...once, at: Date.now() + 3_600_000 }),
        ]);
        const open = (name: string) => fireEvent.click(tileNamed(container, name).querySelector(".drone-trigger-tile-main")!);
        const at = () => container.querySelector<HTMLInputElement>('input[type="datetime-local"]')!;

        open("Reminder");
        expect(container.textContent).not.toContain(line);
        fireEvent.input(at(), { target: { value: "2099-01-01T09:00" } });
        expect(container.textContent).toContain(line);

        open("Later");
        fireEvent.input(at(), { target: { value: "2099-01-01T09:00" } });
        expect(container.textContent).not.toContain(line);
    });

    it("lets a zone name under the cron box wrap after each slash, and inside no word", () => {
        const { container } = mount([trigger({ id: "z", name: "Zoned", cron: "0 9 * * 1-5", tz: "America/Argentina/Buenos_Aires" })]);
        fireEvent.click(tileNamed(container, "Zoned").querySelector(".drone-trigger-tile-main")!);
        const hint = container.querySelector(".drone-when-editor .ui-field-hint")!;
        expect(hint.textContent).toBe("weekdays 09:00 America/\u200BArgentina/\u200BBuenos_\u200BAires");
    });

    it("gives each tile its kind's icon, and the by-hand tile a hand", () => {
        const { container } = mount([
            trigger({ id: "a", name: "Nightly" }),
            trigger({ id: "b", name: "Issues", kind: "event", source: "poll", cron: "", tz: "" }),
            trigger({ id: "c", name: "Odd", kind: "future_kind", cron: "", tz: "" }),
        ]);
        const icons = [...container.querySelectorAll(".drone-trigger-tile-icon")].map((i) => i.className);
        expect(icons[0]).toContain("fa-hand");
        expect(icons[1]).toContain("fa-calendar-check");
        expect(icons[2]).toContain("fa-arrows-rotate");
        expect(icons[3]).toContain("fa-circle-dot");
    });

    it("shows no tile for a plain manual trigger, and one for a constrained manual trigger", () => {
        const manual = trigger({ id: "m", name: "Plain", kind: "manual", cron: "", tz: "" });
        const capped = trigger({
            id: "c",
            name: "Careful",
            kind: "manual",
            cron: "",
            tz: "",
            policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"], caps: { run_usd: 5 } },
        });
        const { container } = mount([manual, capped]);
        const texts = tiles(container).join(" | ");
        expect(texts).toContain("Careful");
        expect([...container.querySelectorAll(".drone-trigger-tile")]).toHaveLength(2);
    });

    it("opens the editor from a tile and saves the name into the draft", async () => {
        const { container } = mount([trigger({ id: "a", name: "Nightly" })]);
        fireEvent.click(tileNamed(container, "Nightly").querySelector(".drone-trigger-tile-main")!);
        const nameInput = container.querySelector(".drone-when-editor input") as HTMLInputElement;
        expect(nameInput).toBeTruthy();
        fireEvent.input(nameInput, { target: { value: "Every night" } });
        const save = [...container.querySelectorAll(".drone-when-actions button")].find((b) => b.textContent?.includes("Save trigger"))!;
        fireEvent.click(save);
        await waitFor(() => expect(model!.triggersAtom()[0].name).toBe("Every night"));
        expect(model!.triggersAtom()).toHaveLength(1);
    });

    it("adds a trigger through the editor, with no id until the drone is saved", async () => {
        const { container } = mount([]);
        fireEvent.click([...container.querySelectorAll("button")].find((b) => b.textContent?.includes("Add trigger"))!);
        const nameInput = container.querySelector(".drone-when-editor input") as HTMLInputElement;
        fireEvent.input(nameInput, { target: { value: "Weekday mornings" } });
        const save = [...container.querySelectorAll(".drone-when-actions button")].find((b) => b.textContent?.includes("Save trigger"))!;
        fireEvent.click(save);
        await waitFor(() => expect(model!.triggersAtom()).toHaveLength(1));
        expect(model!.triggersAtom()[0]).toMatchObject({ name: "Weekday mornings", kind: "cron" });
        // Client-only until the drone is saved; srv's id space starts elsewhere.
        expect(model!.triggersAtom()[0].id).toMatch(/^new:/);
    });

    it("keeps two unsaved triggers distinct, and deleting one leaves the other", async () => {
        const { container } = mount([]);
        model!.upsertTrigger(trigger({ id: "", name: "First", kind: "cron" }));
        model!.upsertTrigger(trigger({ id: "", name: "Second", kind: "every", cron: "", tz: "", seconds: 600 }));
        await waitFor(() => expect(model!.triggersAtom()).toHaveLength(2));
        const ids = model!.triggersAtom().map((t) => t.id);
        expect(ids[0]).not.toBe(ids[1]);
        const del = [...tileNamed(container, "First").querySelectorAll("button")].find((b) => b.textContent?.trim() === "Delete")!;
        fireEvent.click(del);
        await waitFor(() => expect(model!.triggersAtom().map((t) => t.name)).toEqual(["Second"]));
    });

    it("rebuilds the editor when Edit moves from one trigger to another", async () => {
        const { container } = mount([trigger({ id: "a", name: "Alpha" }), trigger({ id: "b", name: "Beta" })]);
        fireEvent.click(tileNamed(container, "Alpha").querySelector(".drone-trigger-tile-main")!);
        const nameInput = () => container.querySelector(".drone-when-editor input") as HTMLInputElement;
        await waitFor(() => expect(nameInput().value).toBe("Alpha"));
        fireEvent.click(tileNamed(container, "Beta").querySelector(".drone-trigger-tile-main")!);
        await waitFor(() => expect(nameInput().value).toBe("Beta"));
        fireEvent.input(nameInput(), { target: { value: "Beta renamed" } });
        const save = [...container.querySelectorAll(".drone-when-actions button")].find((b) => b.textContent?.includes("Save trigger"))!;
        fireEvent.click(save);
        await waitFor(() => expect(model!.triggersAtom().find((t) => t.id === "b")?.name).toBe("Beta renamed"));
        expect(model!.triggersAtom().find((t) => t.id === "a")?.name).toBe("Alpha");
    });

    it("closes the editor when the draft is replaced (New) or saved, so it cannot write into the wrong drone", async () => {
        const { container } = mount([trigger({ id: "a", name: "Nightly" })]);
        fireEvent.click(tileNamed(container, "Nightly").querySelector(".drone-trigger-tile-main")!);
        await waitFor(() => expect(container.querySelector(".drone-when-editor")).toBeTruthy());
        // The draft has a trigger nobody saved, so New asks first.
        model!.newDrone();
        await model!.answerLeave("discard");
        await waitFor(() => expect(container.querySelector(".drone-when-editor")).toBeNull());
        expect(model!.triggersAtom()).toHaveLength(0);

        // Saving the drone hands unsaved triggers their real ids; an editor opened before that must not survive it.
        model!.upsertTrigger(trigger({ id: "", name: "Fresh", kind: "cron" }));
        await waitFor(() => expect(tileNamed(container, "Fresh")).toBeTruthy());
        fireEvent.click(tileNamed(container, "Fresh").querySelector(".drone-trigger-tile-main")!);
        await waitFor(() => expect(container.querySelector(".drone-when-editor")).toBeTruthy());
        await model!.save();
        await waitFor(() => expect(container.querySelector(".drone-when-editor")).toBeNull());
    });

    it("sends an unsaved trigger to srv with no id, so it assigns one", async () => {
        mount([trigger({ id: "", name: "Fresh", kind: "cron" })]);
        await model!.save();
        expect(upsertDrone).toHaveBeenCalled();
        const def = upsertDrone.mock.calls[0][0] as { triggers: { id: string; name: string }[] };
        expect(def.triggers).toHaveLength(1);
        expect(def.triggers[0].id).toBe("");
        expect(def.triggers[0].name).toBe("Fresh");
    });

    it("pauses through jobs.act and shows the recorded pause on the tile", async () => {
        savedTriggers = [trigger({ id: "a", name: "Nightly", enabled: false, paused_reason: "Paused by you" })];
        const { container } = mount([trigger({ id: "a", name: "Nightly" })]);
        // A saved drone's draft carries its id, which the re-read of the trigger's state needs.
        (model as any).setDraftStore("id", "drone-1");
        const pause = [...tileNamed(container, "Nightly").querySelectorAll("button")].find((b) => b.textContent?.trim() === "Pause")!;
        fireEvent.click(pause);
        await waitFor(() => expect(jobsAct).toHaveBeenCalledWith({ action: "pause", job_id: "a" }));
        await waitFor(() => expect(tileNamed(container, "Nightly").textContent).toContain("Paused by you"));
        expect(tileNamed(container, "Nightly").textContent).toContain("Resume");
    });

    it("says why srv refused a Resume", async () => {
        jobsAct.mockRejectedValue(new Error("the drone's Agent step names no agent it may run as"));
        const { container } = mount([trigger({ id: "a", name: "Nightly", enabled: false })]);
        (model as any).setDraftStore("id", "drone-1");
        const resume = [...tileNamed(container, "Nightly").querySelectorAll("button")].find((b) => b.textContent?.trim() === "Resume")!;
        fireEvent.click(resume);
        await waitFor(() =>
            expect(container.querySelector(".drone-trigger-note-error")?.textContent).toBe(
                "That didn't happen: the drone's Agent step names no agent it may run as"
            )
        );
    });

    it("asks before a Resume that lets the drone change things outside, and resumes on yes", async () => {
        jobsAct.mockResolvedValueOnce({
            ok: false,
            run_id: null,
            outcome: null,
            error: "Turning this drone on lets it change things outside AgentMux. Check what it will do, then confirm",
            needs_confirmation: "turn_on",
            lines: ["merge: sends POST https://api.example.com/merge"],
        } as any);
        const { container } = mount([trigger({ id: "a", name: "Nightly", enabled: false })]);
        (model as any).setDraftStore("id", "drone-1");
        const resume = [...tileNamed(container, "Nightly").querySelectorAll("button")].find((b) => b.textContent?.trim() === "Resume")!;
        fireEvent.click(resume);
        await waitFor(() => expect(container.querySelector(".ui-confirm-panel")).not.toBeNull());
        const panel = container.querySelector(".ui-confirm-panel")!;
        expect(panel.textContent).toContain("merge: sends POST https://api.example.com/merge");
        expect(jobsAct).toHaveBeenCalledTimes(1);
        fireEvent.click([...panel.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Turn it on")!);
        await waitFor(() => expect(jobsAct).toHaveBeenLastCalledWith({ action: "resume", job_id: "a", confirm_turn_on: true }));
        await waitFor(() => expect(container.querySelector(".ui-confirm-panel")).toBeNull());
    });

    it("deletes a trigger from the draft", async () => {
        const { container } = mount([trigger({ id: "a", name: "Nightly" })]);
        const del = [...tileNamed(container, "Nightly").querySelectorAll("button")].find((b) => b.textContent?.trim() === "Delete")!;
        fireEvent.click(del);
        await waitFor(() => expect(model!.triggersAtom()).toHaveLength(0));
    });

    it("keeps its Run in step with the bar's: off when the drone cannot run", () => {
        const { container } = mount([]);
        const run = container.querySelector("button.drone-trigger-tile") as HTMLButtonElement;
        expect(run.disabled).toBe(!model!.validate().ok || model!.runningAtom());
    });

    it("names the kinds it knows and leaves another as it is", () => {
        expect(triggerKindLabel("cron")).toBe("On a schedule");
        expect(triggerKindLabel("every")).toBe("Every");
        expect(triggerKindLabel("once")).toBe("Once");
        expect(triggerKindLabel("manual")).toBe("By hand");
        expect(triggerKindLabel("event", "file_watch")).toBe("file change");
        expect(triggerKindLabel("timer")).toBe("On a schedule");
        expect(triggerKindLabel("future_kind")).toBe("future_kind");
    });

    it("icons every kind it knows, and an unknown kind gets the neutral dot", () => {
        expect(triggerKindIcon("cron")).toBe("calendar-check");
        expect(triggerKindIcon("every")).toBe("arrows-rotate");
        expect(triggerKindIcon("once")).toBe("clock");
        expect(triggerKindIcon("manual")).toBe("hand");
        expect(triggerKindIcon("event", "webhook_local")).toBe("link");
        expect(triggerKindIcon("event", "file_watch")).toBe("eye");
        expect(triggerKindIcon("event", "app_event")).toBe("bell");
        expect(triggerKindIcon("event", "expect")).toBe("circle-question");
        expect(triggerKindIcon("future_kind")).toBe("circle-dot");
    });
});
