// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The When-to-run editor's conversions: a form becomes the trigger the draft saves, with the
// stored trigger's fields the editor does not show carried through untouched, and what stops a
// form being kept said in words.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/view/agent/use-agent-list", () => ({ useAgentList: () => [() => [], () => null] }));

import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import { formFromTrigger, TriggerEditor, triggerFromForm } from "./drone-trigger-editor";
import { droneContent, type DroneViewModel } from "./drone-model";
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
        // A new trigger starts from srv's default results, not an explicit empty list.
        expect(trigger.policy.results).toEqual(["ledger", "task_on_failure"]);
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
        const base = stored({ kind: "event", cron: "", tz: "", source: "poll", filter: { query: "tasks", every_minutes: 15, holder: "x" } });
        const form = formFromTrigger(base);
        form.delay = "10";
        form.maxPerHour = "2";
        const { trigger, errors } = triggerFromForm(form, base, "D");
        expect(errors).toEqual([]);
        expect(trigger).toMatchObject({ kind: "event", source: "poll", delay: 10, max_per_hour: 2 });
        // Filter keys the editor does not collect ride through while the source is unchanged.
        expect(trigger.filter).toMatchObject({ query: "tasks", every_minutes: 15, holder: "x" });
    });

    it("collects the filter srv requires for a new event trigger, per source", () => {
        const fresh = (source: string) => {
            const form = formFromTrigger(null);
            form.kind = "event";
            form.source = source;
            return form;
        };

        const appEvent = triggerFromForm(fresh("app_event"), null, "D");
        expect(appEvent.errors).toEqual([]);
        expect(appEvent.trigger.filter).toEqual({ event: "agent.turn_ended" });

        const watch = fresh("file_watch");
        expect(triggerFromForm(watch, null, "D").errors).toEqual(["File watch: give the folder to watch (an absolute path)."]);
        watch.filterPath = "/home/user/project";
        watch.filterChange = "modified";
        const watched = triggerFromForm(watch, null, "D");
        expect(watched.errors).toEqual([]);
        expect(watched.trigger.filter).toEqual({ path: "/home/user/project", change: "modified" });

        const hook = fresh("webhook_local");
        hook.filterSecretHash = "nope";
        expect(triggerFromForm(hook, null, "D").errors).toEqual(["Webhook: give the secret's SHA-256 as 64 lowercase hex characters."]);
        hook.filterSecretHash = "a".repeat(64);
        expect(triggerFromForm(hook, null, "D").trigger.filter).toEqual({ secret_sha256: "a".repeat(64) });

        const poll = fresh("poll");
        expect(triggerFromForm(poll, null, "D").errors).toEqual(["Poll: every_minutes, a whole number of minutes from 1 to 1440."]);
        poll.filterEveryMinutes = "30";
        expect(triggerFromForm(poll, null, "D").trigger.filter).toEqual({ query: "tasks", every_minutes: 30 });

        const expectForm = fresh("expect");
        expect(triggerFromForm(expectForm, null, "D").errors).toEqual([
            "Expect: name the trigger it watches.",
            "Expect: within_minutes, a whole number of minutes from 1 to 43200.",
        ]);
        expectForm.filterJob = "nightly";
        expectForm.filterWithinMinutes = "60";
        expect(triggerFromForm(expectForm, null, "D").trigger.filter).toEqual({ job: "nightly", within_minutes: 60 });
    });

    it("collects what a poll of jobs and of api additionally require", () => {
        const pollForm = (query: string) => {
            const form = formFromTrigger(null);
            form.kind = "event";
            form.source = "poll";
            form.filterQuery = query;
            form.filterEveryMinutes = "30";
            return form;
        };

        const jobs = pollForm("jobs");
        expect(triggerFromForm(jobs, null, "D").errors).toEqual(["Poll of triggers: name the trigger whose runs it watches."]);
        jobs.filterJob = "nightly";
        expect(triggerFromForm(jobs, null, "D").trigger.filter).toEqual({ query: "jobs", every_minutes: 30, job: "nightly" });

        const api = pollForm("api");
        api.filterEveryMinutes = "3";
        expect(triggerFromForm(api, null, "D").errors).toEqual(["Poll of api: give the https address, written out.", "Poll of api: every_minutes is 5 or more."]);
        api.filterUrl = "https://example.com/list";
        api.filterEveryMinutes = "30";
        expect(triggerFromForm(api, null, "D").trigger.filter).toEqual({ query: "api", every_minutes: 30, url: "https://example.com/list" });
    });

    it("drops a poll query's own keys when the query changes to one that does not take them", () => {
        const base = stored({ kind: "event", cron: "", tz: "", source: "poll", filter: { query: "tasks", every_minutes: 15, holder: "alice" } });
        const form = formFromTrigger(base);
        form.filterQuery = "agents";
        const { trigger, errors } = triggerFromForm(form, base, "D");
        expect(errors).toEqual([]);
        expect(trigger.filter).toEqual({ query: "agents", every_minutes: 15 });
    });

    it("keeps an app event's own filter fields while the event is unchanged, drops them when it changes", () => {
        const base = stored({ kind: "event", cron: "", tz: "", source: "app_event", filter: { event: "agent.turn_ended", outcome: "failed" } });
        const same = triggerFromForm(formFromTrigger(base), base, "D");
        expect(same.errors).toEqual([]);
        expect(same.trigger.filter).toEqual({ event: "agent.turn_ended", outcome: "failed" });

        const changedForm = formFromTrigger(base);
        changedForm.filterEvent = "app.started";
        const changed = triggerFromForm(changedForm, base, "D");
        expect(changed.errors).toEqual([]);
        expect(changed.trigger.filter).toEqual({ event: "app.started" });
    });

    it("drops the old source's filter when the source changes", () => {
        const base = stored({ kind: "event", cron: "", tz: "", source: "file_watch" });
        const form = formFromTrigger(base);
        form.source = "app_event";
        const { trigger, errors } = triggerFromForm(form, base, "D");
        expect(errors).toEqual([]);
        expect(trigger.filter).toEqual({ event: "agent.turn_ended" });
    });
});

describe("manualTriggerConstrained", () => {
    const manual = (over: Partial<DroneTrigger> = {}): DroneTrigger =>
        stored({
            kind: "manual",
            cron: "",
            tz: "",
            outputs: [],
            secrets: [],
            template: undefined,
            params: undefined,
            policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"] },
            ...over,
        });

    it("is false for a plain manual trigger: the by-hand run under another name", () => {
        expect(manualTriggerConstrained(manual())).toBe(false);
    });

    it("is true when anything extra rides on it, and false for caps fields left unset", () => {
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"], caps: { run_usd: 5 } } }))).toBe(true);
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"], caps: {} } }))).toBe(false);
        expect(manualTriggerConstrained(manual({ max_fires: 3 }))).toBe(true);
        expect(manualTriggerConstrained(manual({ run_on: { host: "peer-1" } }))).toBe(true);
        expect(manualTriggerConstrained(manual({ outputs: ["o"] }))).toBe(true);
        expect(manualTriggerConstrained(manual({ template: { id: "t", version: "1", hash: "h" } }))).toBe(true);
        expect(manualTriggerConstrained(manual({ params: { mode: "x" } }))).toBe(true);
        expect(manualTriggerConstrained(manual({ policy: { overlap: "buffer_one", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"] } }))).toBe(true);
        // srv's default results are not a constraint, in either order; any other set is.
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["task_on_failure", "ledger"] } }))).toBe(false);
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: [] } }))).toBe(true);
        expect(manualTriggerConstrained(manual({ policy: { overlap: "skip", catch_up: "skip", retries: 1, approval: "none", results: ["ledger", "task_on_failure"] } }))).toBe(true);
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

describe("the trigger editor's boxes", () => {
    afterEach(cleanup);

    const event = (source: string, filter: Record<string, unknown> = {}) => stored({ kind: "event", source, filter });
    const forms: [string, DroneTrigger, number][] = [
        ["on a schedule", stored(), 12],
        ["every", stored({ kind: "every", seconds: 600 }), 11],
        ["once", stored({ kind: "once", at: 1_900_000_000_000 }), 11],
        ["by hand", stored({ kind: "manual" }), 10],
        ["app event", event("app_event"), 12],
        ["file change", event("file_watch", { path: "src/**", glob: "*.ts" }), 14],
        ["webhook", event("webhook_local", { secret_sha256: "a".repeat(64) }), 13],
        ["poll jobs", event("poll", { query: "jobs", job: "nightly", every_minutes: 10 }), 14],
        ["poll api", event("poll", { query: "api", url: "https://example.com/x", every_minutes: 10 }), 14],
        ["expect", event("expect", { job: "nightly", within_minutes: 90, every_minutes: 60 }), 15],
    ];

    it.each(forms)("say what they are when filled: %s", (_name, trigger, boxes) => {
        const model = { draftAtom: () => ({ name: "D", graph: { nodes: [], edges: [] } }), triggersAtom: () => [], upsertTrigger: () => {}, watchTriggerForm: () => () => {} } as unknown as DroneViewModel;
        const { container } = render(() => <TriggerEditor model={model} trigger={trigger} onClose={() => {}} />);
        const inputs = [...container.querySelectorAll("input")];
        expect(inputs).toHaveLength(boxes);
        for (const input of inputs) {
            const label = container.querySelector(`label[for="${input.id}"]`)!;
            expect(label.textContent).toBeTruthy();
            expect(label.classList.contains("ui-field-label--sr"), label.textContent!).toBe(false);
            // Ghost text is an example value, never a second copy of the heading.
            expect(input.placeholder).not.toBe(label.textContent);
        }
    });
});
