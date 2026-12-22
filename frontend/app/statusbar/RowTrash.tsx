// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { IconButton } from "@/app/element/ui";
import { clsx } from "clsx";
import type { JSX } from "solid-js";

/** The trash at the end of a line of the status bar panel. A press on it never reaches the line under it. */
export const RowTrash = (props: { label: string; disabled?: boolean; class?: string; onRemove?: () => void }): JSX.Element => (
    <IconButton
        icon="trash-can"
        density="compact"
        class={clsx("instance-panel-row-action", props.class)}
        label={props.label}
        disabled={props.disabled}
        onClick={(e) => {
            e.stopPropagation();
            props.onRemove?.();
        }}
        onDblClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => e.stopPropagation()}
    />
);
