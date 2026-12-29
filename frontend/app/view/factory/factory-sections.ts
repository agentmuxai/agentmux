// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane's sections, as data, laid out as the Drone's (drone-sections.ts): its manifest (factory.tsx) declares
// them without loading the pane. Factories (the default): the cards and one factory's page. Runs: the work going through them.

import type { PaneSections } from "@/app/store/pane-sections";

export type FactorySection = "factories" | "runs";

export const FACTORY_SECTIONS: PaneSections<FactorySection> = {
    default: "factories",
    items: [
        { id: "factories", label: "Factories", icon: "industry" },
        { id: "runs", label: "Runs", icon: "calendar-check" },
    ],
};
