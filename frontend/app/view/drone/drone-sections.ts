// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Drone pane's sections, as data: its manifest (drone.tsx) declares them without loading the pane.
// Jobs (the default): everything that runs by itself. Drones: the cards and the builder
// (docs/specs/SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18.md §3.1).

import { t } from "@/app/i18n/i18n";
import type { PaneSections } from "@/app/store/pane-sections";

export type DroneSection = "jobs" | "drones";

export const DRONE_SECTION_LABELS: Record<DroneSection, string> = {
    get jobs() {
        return t("drone.section.jobs");
    },
    get drones() {
        return t("drone.section.drones");
    },
};

/** The Drone pane's sections, as its manifest declares them (pane-sections.ts). */
export const DRONE_SECTIONS: PaneSections<DroneSection> = {
    default: "jobs",
    items: [
        { id: "jobs", get label() { return DRONE_SECTION_LABELS.jobs; }, icon: "calendar-check" },
        { id: "drones", get label() { return DRONE_SECTION_LABELS.drones; }, icon: "diagram-project" },
    ],
};
