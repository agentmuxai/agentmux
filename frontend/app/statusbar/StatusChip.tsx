// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import clsx from "clsx";
import { splitProps, type JSX } from "solid-js";

import { Button, type ButtonProps } from "@/app/element/ui";

/**
 * A status bar item that acts on a click (resume, turn off, open its panel): the kit's quiet Button, drawn as a bar
 * readout. Being a real button, the keyboard reaches it with Tab and presses it with Enter or Space, and it shows the
 * bar's focus ring. `class` adds the item's own classes after `status-bar-item clickable status-chip`. While its click
 * handler's promise is unsettled it locks but shows no spinner, so the readout never turns into one.
 */
export function StatusChip(props: Omit<ButtonProps, "tone" | "variant">): JSX.Element {
    const [local, rest] = splitProps(props, ["class", "pending"]);
    return (
        <Button
            {...rest}
            tone="quiet"
            pending={local.pending ?? "lock"}
            class={clsx("status-bar-item clickable status-chip", local.class)}
        />
    );
}
