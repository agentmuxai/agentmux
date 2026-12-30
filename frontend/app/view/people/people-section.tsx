// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The People section of the rail: the people you know, each with a face, a name, how they reach you (Paired, Teammate) and
// how many things you share with them; a filter; and "Add a person", which opens the pairing panel inside the section.

import { createMemo, createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { Button, EmptyState, Tag, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { registeredAddPersonPanel, type PeopleSectionHost } from "./people-sections";
import { filterPeople, initialOf, personName, trustChips, type Person } from "./people-model";
import { clearStale, peopleList, peopleStale, peopleStatus, reloadPeople, retainPeople } from "./people-store";

/** A person's face: a square with their first letter (a picture arrives with the LAN profile). */
export function Face(props: { person: Pick<Person, "name" | "nickname"> }): JSX.Element {
    return (
        <span class="people-face" aria-hidden="true">
            {initialOf(props.person)}
        </span>
    );
}

const trustLabel = (chip: "paired" | "teammate") => (chip === "teammate" ? t("people.trust.teammate") : t("people.trust.paired"));

export function TrustChips(props: { person: Pick<Person, "sources"> }): JSX.Element {
    return (
        <For each={trustChips(props.person)}>
            {(chip) => (
                <Tag tone={chip === "teammate" ? "accent" : "neutral"} size="xs" icon={chip === "teammate" ? "user-group" : "link"}>
                    {trustLabel(chip)}
                </Tag>
            )}
        </For>
    );
}

function PersonRow(props: { person: Person; selected: boolean; onSelect: () => void }): JSX.Element {
    const label = () =>
        [personName(props.person), trustChips(props.person).map(trustLabel).join(", "), t("people.row.youShare", { count: props.person.you_share })]
            .filter(Boolean)
            .join(", ");
    return (
        <li class="people-row" data-selected={props.selected ? "true" : undefined}>
            <Button variant="row" class="people-row-item" aria-current={props.selected ? "true" : undefined} aria-label={label()} onClick={props.onSelect}>
                <Face person={props.person} />
                <span class="people-row-text">
                    <span class="people-row-name">{personName(props.person)}</span>
                    <span class="people-row-sub">{t("people.row.youShare", { count: props.person.you_share })}</span>
                </span>
                <span class="people-row-chips" aria-hidden="true">
                    <TrustChips person={props.person} />
                </span>
            </Button>
        </li>
    );
}

/** What "Add a person" opens: the pairing panel when one is registered, else a plain note. */
function AddPersonArea(props: { onClose: () => void }): JSX.Element {
    return (
        <div class="people-add-panel">
            <Show
                when={registeredAddPersonPanel()}
                fallback={
                    <>
                        <p class="people-add-note">{t("people.add.unavailable")}</p>
                        <Button density="compact" onClick={props.onClose}>
                            {t("people.add.close")}
                        </Button>
                    </>
                }
            >
                {(panel) => panel()(props.onClose)}
            </Show>
        </div>
    );
}

function PeopleList(props: { people: Person[]; host: PeopleSectionHost; filtered: boolean }): JSX.Element {
    return (
        <Show when={props.people.length > 0} fallback={<p class="people-empty">{props.filtered ? t("people.filter.none") : t("people.empty")}</p>}>
            <ul class="people-list">
                <For each={props.people}>
                    {(person) => <PersonRow person={person} selected={props.host.selectedPerson() === person.person_id} onSelect={() => props.host.selectPerson(person.person_id)} />}
                </For>
            </ul>
        </Show>
    );
}

/** What an action that found its entry changed has to say, over the list it left the person at. */
function StaleNotice(): JSX.Element {
    return (
        <Show when={peopleStale()}>
            {(text) => (
                <p class="person-notice person-notice--error" role="alert">
                    {text()}
                    <Button density="compact" tone="quiet" onClick={clearStale}>
                        {t("people.dismiss")}
                    </Button>
                </p>
            )}
        </Show>
    );
}

/** The section's body. It holds the People store for as long as it is on screen. */
export function PeopleSection(props: { host: PeopleSectionHost }): JSX.Element {
    onCleanup(retainPeople());
    const [query, setQuery] = createSignal("");
    const [adding, setAdding] = createSignal(false);
    const shown = createMemo(() => filterPeople(peopleList(), query()));
    return (
        <div class="people-people">
            <div class="people-people-tools">
                <TextInput
                    density="compact"
                    type="search"
                    class="people-filter"
                    aria-label={t("people.filter.label")}
                    placeholder={t("people.filter.placeholder")}
                    value={query()}
                    onInput={(e) => setQuery(e.currentTarget.value)}
                />
                <Button density="compact" icon="user-plus" pressed={adding()} onClick={() => setAdding((on) => !on)}>
                    {t("people.add.button")}
                </Button>
            </div>
            <StaleNotice />
            <Show when={adding()}>
                <AddPersonArea onClose={() => setAdding(false)} />
            </Show>
            <Show when={peopleStatus() !== "unavailable"} fallback={<p class="people-empty">{t("people.unavailable")}</p>}>
                <Show when={peopleStatus() !== "error"} fallback={<ErrorLine />}>
                    <Show when={peopleStatus() !== "loading"} fallback={<p class="people-empty">{t("people.loading")}</p>}>
                        <PeopleList people={shown()} host={props.host} filtered={query().trim() !== ""} />
                    </Show>
                </Show>
            </Show>
        </div>
    );
}

function ErrorLine(): JSX.Element {
    return (
        <EmptyState
            variant="fill"
            icon="triangle-exclamation"
            actions={
                <Button tone="accent" density="compact" icon="rotate-right" onClick={() => reloadPeople()}>
                    {t("people.error.retry")}
                </Button>
            }
        >
            {t("people.error.body")}
        </EmptyState>
    );
}
