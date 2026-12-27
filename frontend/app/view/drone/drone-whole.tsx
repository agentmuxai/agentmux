// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A native box cannot wrap its own text: in a very narrow pane, or at a high pane zoom, a select's choice, a date and an
// input's example are cut. These say them again in words under the box; the stylesheet (drone-view.scss) shows the
// words only where the box is too narrow for them.

import { Show, type ComponentProps, type JSX } from "solid-js";

import { Select } from "@/app/element/ui";

/** A choice longer than this is cut a step sooner than a short one. */
const LONG = 14;

/** An id or a zone name ("agent.turn_ended", "Europe/Berlin") has no space to wrap at: let it break after its dots,
 *  underscores and slashes. */
export const breakable = (text: string) => text.replace(/[._/](?=\S)/g, "$&\u200B");

/** A box's choice or example in words. Hidden from assistive tech, which has it from the box. */
export const Whole = (p: { text: string | undefined; example?: boolean }): JSX.Element => (
    <Show when={p.text}>
        {(text) => (
            <span
                class="drone-whole"
                classList={{ "drone-whole--long": text().length > LONG, "drone-whole--example": !!p.example }}
                aria-hidden="true"
            >
                {breakable(text())}
            </span>
        )}
    </Show>
);

/** A `Select` whose chosen option can be read whole in a box too narrow for it. */
export function WholeSelect(props: ComponentProps<typeof Select>): JSX.Element {
    const chosen = () => {
        const label = props.options?.find((o) => o.value === props.value)?.label;
        return typeof label === "string" ? label : undefined;
    };
    return (
        <>
            <Select {...props} />
            <Whole text={chosen()} />
        </>
    );
}
