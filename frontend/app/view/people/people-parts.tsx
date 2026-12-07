// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The parts the People pane's rail and main area are given: the People section and a person's page. They register through
// people-sections.ts, so the pane does not know them; this file loads with the first pane (people.tsx).

import { PersonPageView } from "./person-page";
import { PeopleSection } from "./people-section";
import { registerPeopleSection, registerPersonPage } from "./people-sections";

let registered = false;

/** Registers the People section (rail order 10) and the person's page, once. */
export function registerPeopleParts(): void {
    if (registered) return;
    registered = true;
    registerPeopleSection({ id: "people", labelKey: "people.section.people", order: 10, render: (host) => <PeopleSection host={host} /> });
    registerPersonPage((person, host) => <PersonPageView person={person} host={host} />);
}
