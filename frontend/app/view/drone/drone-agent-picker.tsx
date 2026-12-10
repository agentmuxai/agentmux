// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Drone's agent field: a text box that suggests the person's agents as they type (the harness mark, the name, its id), with
// the arrow keys, Enter and Escape. It stays a text box: a name that is not in the list can still be written.
// reactive-coverage: one-shot the list is read when the field mounts and again on every `agents:changed`, by the shared agent list

import { createMemo, createSignal, createUniqueId, For, Show, type JSX } from "solid-js";

import { TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { useAgentList } from "@/app/view/agent/use-agent-list";
import { SwarmProviderIcon, localProviderUnknown } from "@/app/view/swarm/swarm-provider-icon";

import { agentChoices, type AgentChoice } from "./drone-agent-choices";

export const AgentPicker = (p: {
    value: string;
    onChange: (value: string) => void;
    /** What choosing an agent writes: its id, or its name. */
    writes: "slug" | "name";
    onContextMenu?: JSX.EventHandlerUnion<HTMLInputElement, MouseEvent>;
}): JSX.Element => {
    const [agents] = useAgentList();
    const [open, setOpen] = createSignal(false);
    const [active, setActive] = createSignal(0);
    const listId = createUniqueId();
    const choices = createMemo(() => agentChoices(agents() ?? [], p.value, p.writes));
    const optionId = (i: number) => `${listId}-${i}`;
    const shown = () => open() && choices().length > 0;

    const pick = (c: AgentChoice) => {
        p.onChange(c.value);
        setOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
        const n = choices().length;
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            if (n === 0) return;
            e.preventDefault();
            setOpen(true);
            setActive((i) => (e.key === "ArrowDown" ? (i + 1) % n : (i - 1 + n) % n));
        } else if (e.key === "Enter" && shown()) {
            e.preventDefault();
            pick(choices()[Math.min(active(), n - 1)]);
        } else if (e.key === "Escape" && open()) {
            // Closes the suggestions only: the node stays selected.
            e.preventDefault();
            e.stopPropagation();
            setOpen(false);
        }
    };

    return (
        <div class="drone-agent-picker nodrag">
            <TextInput
                variant="plain"
                class="drone-input nodrag"
                role="combobox"
                autocomplete="off"
                aria-autocomplete="list"
                aria-expanded={shown()}
                aria-controls={listId}
                aria-activedescendant={shown() ? optionId(Math.min(active(), choices().length - 1)) : undefined}
                value={p.value}
                onInput={(e) => {
                    p.onChange(e.currentTarget.value);
                    setActive(0);
                    setOpen(true);
                }}
                onFocus={() => setOpen(true)}
                onBlur={() => setOpen(false)}
                onKeyDown={onKeyDown}
                onContextMenu={p.onContextMenu}
            />
            <Show when={shown()}>
                <ul class="drone-agent-list nowheel" id={listId} role="listbox" aria-label={t("drone.agentPicker.label")}>
                    <For each={choices()}>
                        {(c, i) => (
                            <li
                                id={optionId(i())}
                                role="option"
                                aria-selected={i() === active()}
                                class="drone-agent-option"
                                classList={{ "drone-agent-option--active": i() === active() }}
                                // Before the box loses focus: a click on a suggestion must not close the list first.
                                onPointerDown={(e) => {
                                    e.preventDefault();
                                    pick(c);
                                }}
                                onPointerEnter={() => setActive(i())}
                            >
                                <SwarmProviderIcon provider={c.provider} unknownTitle={localProviderUnknown()} />
                                <span class="drone-agent-option-name">{c.name}</span>
                                <Show when={c.slug !== c.name}>
                                    <span class="drone-agent-option-id">{c.slug}</span>
                                </Show>
                            </li>
                        )}
                    </For>
                </ul>
            </Show>
        </div>
    );
};
