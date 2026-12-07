// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The rail of the People pane is a list of sections: People (the persons, their presence and trust), Conversations (channels,
// direct and group messages: Chat), Messengers (bridges to other tools, after beta), and room for later person things. Chat's
// Conversations section is built in; the others register theirs here, so each is a change of its own. A person's page, opened
// from the rail, a share control or the Swarm, is registered the same way.

import { createSignal, type Accessor, type JSX } from "solid-js";

/** What a section is given to draw itself and to open a person. */
export interface PeopleSectionHost {
    /** The person whose page is open in this pane, or null. */
    selectedPerson: Accessor<string | null>;
    /** Opens the person's page in this pane. */
    selectPerson: (id: string) => void;
    /** Leaves the person's page (they were removed): back to the rail in a narrow pane. */
    clearPerson: () => void;
    /** Opens a conversation in this pane (a person's page offers the direct message). */
    selectConversation: (id: string) => void;
}

export interface PeopleSection {
    id: string;
    /** i18n key of the heading. */
    labelKey: string;
    /** Where it sits in the rail: People 10, Conversations 20, Messengers 30. */
    order: number;
    render: (host: PeopleSectionHost) => JSX.Element;
}

/** The person's page: the direct message, the trust state, what is shared each way and which agents they may message. */
export type PersonPage = (person: string, host: PeopleSectionHost) => JSX.Element;

const [sections, setSections] = createSignal<readonly PeopleSection[]>([]);
const [personPage, setPersonPage] = createSignal<PersonPage | null>(null);

/** The registered sections (not the built-in Conversations), in rail order. */
export const registeredPeopleSections = sections;

/** The renderer of a person's page, or null while none is registered. */
export const registeredPersonPage = personPage;

/** Adds a section (one of the same id is replaced); returns the way to take it out again. */
export function registerPeopleSection(section: PeopleSection): () => void {
    setSections((list) => [...list.filter((s) => s.id !== section.id), section].sort((a, b) => a.order - b.order));
    return () => setSections((list) => list.filter((s) => s !== section));
}

/** Sets the person's page; returns the way to take it out again. */
export function registerPersonPage(render: PersonPage): () => void {
    setPersonPage(() => render);
    return () => setPersonPage((now) => (now === render ? null : now));
}

/** The panel "Add a person" opens inside the section: the pairing flow, which People never completes itself. `close` shuts it. */
export type AddPersonPanel = (close: () => void) => JSX.Element;

/** The "+ Share something" control of a person's page: a button that opens the share panel for that person. */
export type PersonShareAction = (person: string) => JSX.Element;

function slot<T>() {
    const [value, setValue] = createSignal<T | null>(null);
    const register = (next: T): (() => void) => {
        setValue(() => next);
        return () => setValue((now) => (now === next ? null : now));
    };
    return [value, register] as const;
}

const [addPanel, registerAddPersonPanel] = slot<AddPersonPanel>();
const [shareAction, registerPersonShareAction] = slot<PersonShareAction>();

export { registerAddPersonPanel, registerPersonShareAction };
/** The registered pairing panel, or null while none is (the section then says pairing is not available here). */
export const registeredAddPersonPanel = addPanel;
/** The registered share control, or null while none is (the page then shows no "Share something"). */
export const registeredPersonShareAction = shareAction;
