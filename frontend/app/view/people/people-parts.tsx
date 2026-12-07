// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The parts the People pane's rail and main area are given: the People section and a person's page. They register through
// people-sections.ts, so the pane does not know them; this file loads with the first pane (people.tsx).

import { PersonPageView } from "./person-page";
import { getPeopleClient, setPeopleClient } from "./people-client";
import { createRpcPeopleClient } from "./people-client-rpc";
import { PeopleSection } from "./people-section";
import { registerPeopleSection, registerPersonPage, registerPersonShareAction } from "./people-sections";
import { PersonShareAction } from "./share/person-share-action";

let registered = false;

/** Registers the People section (rail order 10) and the person's page, once, and gives them srv's client unless one is set. */
export function registerPeopleParts(): void {
    if (!getPeopleClient()) setPeopleClient(createRpcPeopleClient());
    if (registered) return;
    registered = true;
    registerPeopleSection({ id: "people", labelKey: "people.section.people", order: 10, render: (host) => <PeopleSection host={host} /> });
    registerPersonPage((person, host) => <PersonPageView person={person} host={host} />);
    registerPersonShareAction((person) => <PersonShareAction personId={person} />);
}
