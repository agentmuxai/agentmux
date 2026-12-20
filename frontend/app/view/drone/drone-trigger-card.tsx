// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Trigger card: what starts this drone, a strip above the canvas (so it never covers a node). It is a view, not
// a node of the graph and not a second scheduler: the jobs that run the drone own their triggers (real-world jobs
// spec §3.1), so the card lists them and opens that job in this pane's Jobs view; "By hand" is the run the bar's Run
// button also makes. Each start is a square tile with its kind's icon, so the tiles read at a glance and wrap to the
// pane's width instead of running off it in one long line.

import { For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { makeIconClass } from "@/util/util";
import { openDroneJob } from "./open-drone";
import type { JobPayload } from "@/types/rpc/JobPayload";
import type { DroneViewModel } from "./drone-model";
import { DroneFireAgents } from "./drone-fire-agents";

/** What a job's trigger kind reads as; a kind this build does not know shows as it is named. */
export function triggerKindLabel(kind: string): string {
    switch (kind) {
        case "timer":
            return t("drone.trigger.kindTimer");
        case "app_event":
            return t("drone.trigger.kindAppEvent");
        case "file_watch":
            return t("drone.trigger.kindFileWatch");
        case "webhook_local":
            return t("drone.trigger.kindWebhook");
        case "poll":
            return t("drone.trigger.kindPoll");
        case "expect":
            return t("drone.trigger.kindExpect");
        default:
            return kind;
    }
}

/** The icon a start's kind carries wherever the start appears; a kind this build does not know gets a neutral dot. */
export function triggerKindIcon(kind: string): string {
    switch (kind) {
        case "timer":
            return "clock";
        case "app_event":
            return "bell";
        case "file_watch":
            return "eye";
        case "webhook_local":
            return "link";
        case "poll":
            return "arrows-rotate";
        case "expect":
            return "circle-question";
        default:
            return "circle-dot";
    }
}

export const TriggerCard = (p: { model: DroneViewModel }): JSX.Element => {
    const m = p.model;
    const jobs = (): JobPayload[] => m.payloadSchemaAtom()?.jobs ?? [];
    const canRun = () => m.validate().ok && !m.runningAtom();
    return (
        <section class="drone-trigger" style={{ zoom: m.zoom() }} aria-label={t("drone.trigger.title")}>
            <h3 class="drone-trigger-title">{t("drone.trigger.title")}</h3>
            <div class="drone-trigger-tiles">
                <Button
                    class="drone-trigger-tile"
                    disabled={!canRun()}
                    aria-label={`${t("drone.trigger.byHand")} · ${m.runningAtom() ? t("drone.trigger.running") : t("drone.trigger.run")}`}
                    onClick={() => m.run()}
                >
                    <i class={`drone-trigger-tile-icon ${makeIconClass("hand", false)}`} aria-hidden="true" />
                    <span class="drone-trigger-tile-name">{t("drone.trigger.byHand")}</span>
                    <span class="drone-trigger-tile-kind">{m.runningAtom() ? t("drone.trigger.running") : t("drone.trigger.run")}</span>
                </Button>
                <For each={jobs()}>
                    {(job) => (
                        <Button
                            class="drone-trigger-tile"
                            aria-label={`${job.job_name} · ${triggerKindLabel(job.trigger)}`}
                            onClick={() => void openDroneJob(job.job_id, m.blockId)}
                        >
                            <i class={`drone-trigger-tile-icon ${makeIconClass(triggerKindIcon(job.trigger), false)}`} aria-hidden="true" />
                            <span class="drone-trigger-tile-name" {...tip(job.job_name)}>
                                {job.job_name}
                            </span>
                            <span class="drone-trigger-tile-kind">{triggerKindLabel(job.trigger)}</span>
                        </Button>
                    )}
                </For>
            </div>
            <Show when={m.draftAtom().id}>
                <DroneFireAgents droneId={() => m.draftAtom().id} />
            </Show>
            <Show when={m.draftAtom().id && jobs().length === 0}>
                <p class="drone-trigger-note">{t("drone.trigger.noJobs")}</p>
            </Show>
        </section>
    );
};
