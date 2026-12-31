// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A status bar text cut into label, number and unit, so each can take its own colour.

import { createMemo, For, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";

export function tintParts(text: string): { kind: "l" | "n" | "u"; text: string }[] {
    const parts: { kind: "l" | "n" | "u"; text: string }[] = [];
    for (const m of text.matchAll(/(\d+(?:[.,]\d+)?)(\s?(?:%|[kKMGT]i?B|[kKmMbGT]|B)(?![a-z]))?|(\/)|([^\d/]+)/g)) {
        if (m[1] != null) {
            parts.push({ kind: "n", text: m[1] });
            if (m[2]) parts.push({ kind: "u", text: m[2] });
        } else {
            parts.push({ kind: m[3] ? "u" : "l", text: m[0] });
        }
    }
    return parts;
}

export function Tint(props: { text: string; field: string }): JSX.Element {
    const parts = createMemo(() => tintParts(props.text));
    return (
        <span class="sb" data-field={props.field}>
            <For each={parts()}>{(p) => <span class={`sb-${p.kind}`}>{p.text}</span>}</For>
        </span>
    );
}

/** The version chip's "v0.60.104": the mark takes the hue, the version reads as one number. */
export function VersionText(props: { version: string }): JSX.Element {
    const text = () => t("versionTag.v", { version: props.version });
    return (
        <span class="sb" data-field="version">
            <span class="sb-l">{text().slice(0, text().length - props.version.length)}</span>
            <span class="sb-n">{props.version}</span>
        </span>
    );
}
