// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane's sections, as data, laid out as the Drone's (drone-sections.ts): its manifest (factory.tsx) declares
// them without loading the pane. Factories (the default): the cards and one factory's page. Work: the tasks going through them.

import { t } from "@/app/i18n/i18n";
import type { PaneSections } from "@/app/store/pane-sections";

export type FactorySection = "factories" | "work";

export const FACTORY_SECTIONS: PaneSections<FactorySection> = {
    default: "factories",
    items: [
        { id: "factories", get label() { return t("factory.section.factories"); }, icon: "industry" },
        { id: "work", get label() { return t("factory.section.work"); }, icon: "list-check" },
    ],
};
