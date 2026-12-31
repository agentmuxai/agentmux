// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A status bar text cut into label, number and unit, so each can take its own colour.

import { createMemo, Index, type JSX } from "solid-js";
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
    // A reading arrives every second or so. The same text changes nothing, and new text is written into the same spans:
    // the bar measures its layout again whenever its elements are replaced (status-bar-row-edges.ts).
    const text = createMemo(() => props.text);
    const parts = createMemo(() => tintParts(text()));
    return (
        <span class="sb" data-field={props.field}>
            <Index each={parts()}>{(p) => <span class={`sb-${p().kind}`}>{p().text}</span>}</Index>
        </span>
    );
}

/** The words before and after the version in the chip's text: a translation may put some on either side. */
export function aroundVersion(text: string, version: string): [string, string] {
    const at = text.indexOf(version);
    return at < 0 ? [text, ""] : [text.slice(0, at), text.slice(at + version.length)];
}

/** The version chip's "v0.60.104": the mark takes the hue, the version reads as one number. */
export function VersionText(props: { version: string }): JSX.Element {
    const around = () => aroundVersion(t("versionTag.v", { version: props.version }), props.version);
    return (
        <span class="sb" data-field="version">
            <span class="sb-l">{around()[0]}</span>
            <span class="sb-n">{props.version}</span>
            <span class="sb-l">{around()[1]}</span>
        </span>
    );
}
