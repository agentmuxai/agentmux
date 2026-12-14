// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The member picker of a new conversation and of the members panel: a filter box over the agents of this machine and the people of
// paired machines. A row is a toggle; one whose machine cannot be sealed to (not paired with a code) is shown and cannot be picked,
// and says why; one whose machine is off the network is pickable and says it is offline (what is said waits for them).

import { createMemo, createSignal, Index, Show, type JSX } from "solid-js";
import { Button, FilterInput, Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { Candidate } from "./chat-conversations";
import { principalKeyOf } from "./chat-model";

export interface MemberPickerProps {
    candidates: readonly Candidate[];
    /** Keys (`kind:id`) of those picked. */
    picked: ReadonlySet<string>;
    onPick: (candidate: Candidate) => void;
    /** Names the list for assistive technology. */
    label: string;
}

/** The candidates whose name or id holds every word typed. */
export function filterCandidates(all: readonly Candidate[], query: string): Candidate[] {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length === 0) return [...all];
    return all.filter((c) => {
        const text = `${c.principal.name} ${c.principal.id}`.toLowerCase();
        return words.every((w) => text.includes(w));
    });
}

export function MemberPicker(props: MemberPickerProps): JSX.Element {
    const [query, setQuery] = createSignal("");
    const shown = createMemo(() => filterCandidates(props.candidates, query()));
    return (
        <div class="chat-picker">
            <Show when={props.candidates.length > 6}>
                <FilterInput value={query()} onInput={setQuery} placeholder={t("chat.picker.filter")} paneFocus={false} />
            </Show>
            <Show when={shown().length > 0} fallback={<p class="chat-picker-empty">{t(props.candidates.length === 0 ? "chat.picker.none" : "chat.picker.noMatch")}</p>}>
                <ul class="chat-picker-list" aria-label={props.label}>
                    {/* By position, so a row stays the same element when the list is read again (the people arrive after the agents). */}
                    <Index each={shown()}>
                        {(item) => (
                            <li>
                                <Button
                                    variant="row"
                                    class="chat-picker-row"
                                    pressed={props.picked.has(principalKeyOf(item().principal))}
                                    disabled={item().blocked !== undefined}
                                    onClick={() => props.onPick(item())}
                                >
                                    <span class="chat-picker-name">{item().principal.name}</span>
                                    <Tag size="xs">{t(item().principal.kind === "agent" ? "chat.badge.agent" : "chat.badge.person")}</Tag>
                                    <Show when={item().blocked === "no-code"}>
                                        <span class="chat-picker-note">{t("chat.picker.noCode")}</span>
                                    </Show>
                                    <Show when={item().blocked === undefined && item().offline}>
                                        <span class="chat-picker-note">{t("chat.picker.offline")}</span>
                                    </Show>
                                </Button>
                            </li>
                        )}
                    </Index>
                </ul>
            </Show>
        </div>
    );
}
MemberPicker.displayName = "MemberPicker";
