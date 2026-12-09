// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A translated sentence with parts that are elements rather than text (an agent's name cut to a length, with the whole
 * of it in a tooltip): the sentence stays one key, and each `{{name}}` in it is replaced by what `slots[name]` draws.
 * A name with no slot is filled from `params`, as `t` does.
 */
import { For, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { Params } from "@/app/i18n/translate";

const SLOT = /(\{\{\s*[\w.]+\s*\}\})/;
const NAME = /^\{\{\s*([\w.]+)\s*\}\}$/;

export function Slotted(props: { k: string; params?: Params; slots: Record<string, () => JSX.Element> }): JSX.Element {
    const parts = () => t(props.k, props.params).split(SLOT);
    return (
        <For each={parts()}>
            {(part) => {
                const slot = NAME.exec(part)?.[1];
                const draw = slot ? props.slots[slot] : undefined;
                return draw ? draw() : <>{part}</>;
            }}
        </For>
    );
}
