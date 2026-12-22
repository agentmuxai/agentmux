// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Drone pane's sections, as data: its manifest (drone.tsx) declares them without loading the pane.
// Drones (the default): the cards and the builder. Runs: the history of runs
// (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §4.1). The old `jobs` section id is read as Drones.

import { t } from "@/app/i18n/i18n";
import type { PaneSections } from "@/app/store/pane-sections";

export type DroneSection = "drones" | "runs";

const DRONE_SECTION_LABELS: Record<DroneSection, string> = {
    get runs() {
        return t("drone.section.runs");
    },
    get drones() {
        return t("drone.section.drones");
    },
};

/** The Drone pane's sections, as its manifest declares them (pane-sections.ts). */
export const DRONE_SECTIONS: PaneSections<DroneSection> = {
    default: "drones",
    items: [
        { id: "drones", get label() { return DRONE_SECTION_LABELS.drones; }, icon: "diagram-project" },
        { id: "runs", get label() { return DRONE_SECTION_LABELS.runs; }, icon: "calendar-check" },
    ],
    redirects: { jobs: "drones" },
};
