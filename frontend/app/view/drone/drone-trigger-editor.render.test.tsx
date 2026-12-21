// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The When-to-run editor's conversions: a form becomes the trigger the draft saves, with the
// stored trigger's fields the editor does not show carried through untouched, and what stops a
// form being kept said in words.

import { describe, expect, it } from "vitest";

import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import { formFromTrigger, triggerFromForm } from "./drone-trigger-editor";
import { droneContent } from "./drone-model";
import { manualTriggerConstrained } from "./drone-trigger-kind";

const stored = (over: Partial<DroneTrigger> = {}): DroneTrigger => ({
    id: "trg-1",
    name: "Nightly",
    enabled: true,
    paused_reason: "",
    kind: "cron",
    cron: "0 9 * * *",
    tz: "Europe/Berlin",
    source: "",
    filter: { path: "src/**" },
    delay: 30,
    max_per_hour: 4,
    policy: { overlap: "buffer_one", catch_up: "latest", timeout_minutes: 45, retries: 2, max_turns: 9, group: "g1", approval: "none", results: ["r"], caps: { run_usd: 3 } },
    owner: "owner-1",
    created_by: "creator-1",
    created_by_uid: "u1",
    last_written_by: "writer-1",
    template: { id: "tpl", version: "2", hash: "h" },
    params: { mode: "x" },
    outputs: ["out"],
    secrets: [{ name: "tok", vault: "main" }],
    ...over,
});

describe("the trigger form", () => {
    it("reads a stored trigger into the form, numbers as text, blanks when unset", () => {
        const form = formFromTrigger(stored());
        expect(form).toMatchObject({
            name: "Nightly",
            kind: "cron",
            cron: "0 9 * * *",
            tz: "Europe/Berlin",
            overlap: "buffer_one",
            catchUp: "latest",
            timeoutMinutes: "45",
            group: "g1",
            runCap: "3",
            dayCap: "",
        });
    });

    it("keeps every field the editor does not show when a stored trigger is saved back", () => {
        const base = stored();
        const form = formFromTrigger(base);
        form.name = "Renamed";
        const { trigger, errors } = triggerFromForm(form, base, "My drone");
        expect(errors).toEqual([]);
        expect(trigger).toMatchObject({
            id: "trg-1",
            name: "Renamed",
            enabled: true,
            filter: { path: "src/**" },
            delay: 30,
            max_per_hour: 4,
            owner: "owner-1",
            created_by: "creator-1",
            template: { id: "tpl", version: "2", hash: "h" },
            params: { mode: "x" },
            outputs: ["out"],
            secrets: [{ name: "tok", vault: "main" }],
        });
        expect(trigger.policy).toMatchObject({ retries: 2, max_turns: 9, approval: "none", results: ["r"], caps: { run_usd: 3 } });
    });

    it("turns an every form into seconds, and a blank name into the drone's name and kind", () => {
        const form = formFromTrigger(null);
        form.kind = "every";
        form.everyMinutes = "15";
        form.name = "";
        const { trigger, errors } = triggerFromForm(form, null, "Morning drone");
        expect(errors).toEqual([]);
        expect(trigger.seconds).toBe(900);
        expect(trigger.name).toBe("Morning drone · Every");
        expect(trigger.id).toBe("");
    });

    it("says what stops each kind being kept", () => {
        const cronForm = formFromTrigger(null);
        cronForm.cron = "  ";
        expect(triggerFromForm(cronForm, null, "D").errors).toEqual(["Give the cron expression: minute hour day month weekday."]);

        const everyForm = formFromTrigger(null);
        everyForm.kind = "every";
        everyForm.everyMinutes = "0";
        expect(triggerFromForm(everyForm, null, "D").errors).toEqual(["Every: a number of minutes above 0."]);

        const onceForm = formFromTrigger(null);
        onceForm.kind = "once";
        onceForm.onceAt = "";
        expect(triggerFromForm(onceForm, null, "D").errors).toEqual(["Once: pick the date and time."]);
    });

    it("keeps a stored every interval exactly when the field is untouched, even off whole minutes", () => {
        const base = stored({ kind: "every", cron: "", tz: "", seconds: 20 });
        const form = formFromTrigger(base);
        const { trigger, errors } = triggerFromForm(form, base, "D");
        expect(errors).toEqual([]);
        expect(trigger.seconds).toBe(20);
    });

    it("refuses a run-on that sets both a host and a label", () => {
        const form = formFromTrigger(null);
        form.runOnHost = "peer-1";
        form.runOnLabel = "os:linux";
        const { errors } = triggerFromForm(form, null, "D");
        expect(errors).toContain("Run on: set a host or a run-on label, not both.");
    });

    it("keeps a stored once time exactly when the field is untouched", () => {
        const at = new Date(2026, 11, 25, 8, 30).getTime();
        const base = stored({ kind: "once", cron: "", tz: "", at });
        const form = formFromTrigger(base);
        const { trigger, errors } = triggerFromForm(form, base, "D");
        expect(errors).toEqual([]);
        expect(trigger.at).toBe(at);
    });

    it("reads an event form's source, delay and hourly bound", () => {
        const base = stored({ kind: "event", cron: "", tz: "", source: "poll" });
        const form = formFromTrigger(base);
        form.delay = "10";
        form.maxPerHour = "2";
        const { trigger, errors } = triggerFromForm(form, base, "D");
        expect(errors).toEqual([]);
        expect(trigger).toMatchObject({ kind: "event", source: "poll", delay: 10, max_per_hour: 2 });
    });
});

describe("manualTriggerConstrained", () => {
    const manual = (over: Partial<DroneTrigger> = {}): DroneTrigger =>
        stored({ kind: "manual", cron: "", tz: "", policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: [] }, ...over });

    it("is false for a plain manual trigger: the by-hand run under another name", () => {
        expect(manualTriggerConstrained(manual())).toBe(false);
    });

    it("is true when anything extra rides on it, and false for caps fields left unset", () => {
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: [], caps: { run_usd: 5 } } }))).toBe(true);
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: [], caps: {} } }))).toBe(false);
        expect(manualTriggerConstrained(manual({ max_fires: 3 }))).toBe(true);
        expect(manualTriggerConstrained(manual({ policy: { overlap: "buffer_one", catch_up: "skip", retries: 0, approval: "none", results: [] } }))).toBe(true);
    });
});

describe("droneContent with triggers", () => {
    const def = (triggers: DroneTrigger[]) => ({ id: "d1", name: "Drone", graph: { nodes: [], edges: [] }, triggers }) as any;

    it("sees a trigger-only edit as a change, so another writer's save cannot silently replace it", () => {
        const base = def([stored()]);
        const edited = def([stored({ name: "Renamed" })]);
        expect(droneContent(edited)).not.toBe(droneContent(base));
        expect(droneContent(def([]))).not.toBe(droneContent(base));
    });

    it("does not see a pause landing in the draft as an edit", () => {
        const base = def([stored()]);
        const paused = def([stored({ enabled: false, paused_reason: "Paused by you" })]);
        expect(droneContent(paused)).toBe(droneContent(base));
    });

    it("reads a not-yet-saved trigger's client-only id as srv's empty one", () => {
        const unsaved = def([stored({ id: "new:1" })]);
        const asSent = def([stored({ id: "" })]);
        expect(droneContent(unsaved)).toBe(droneContent(asSent));
    });
});
