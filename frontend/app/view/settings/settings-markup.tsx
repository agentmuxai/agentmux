// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The two marks a Settings string may carry, so a section does not style words by hand (settings-type.scss):
//   <value>1</value>              a default, a range, a key name or an example: drawn italic, in the main colour
//   <warn>Restart required.</warn>  a caution: drawn in the warning colour, and written as words so it never rests on colour
// A string with neither is drawn as it was. The search index and a screen reader read the text without the marks.

import { For, type JSX } from "solid-js";

type Run = { kind: "text" | "value" | "warn"; text: string };

const MARK = /<(value|warn)>([^<]*)<\/\1>/g;

/** The runs of `text`: its words, and each marked stretch with what it is. */
export function settingRuns(text: string): Run[] {
    const runs: Run[] = [];
    let at = 0;
    for (const m of text.matchAll(MARK)) {
        if ((m.index ?? 0) > at) runs.push({ kind: "text", text: text.slice(at, m.index) });
        runs.push({ kind: m[1] as "value" | "warn", text: m[2] });
        at = (m.index ?? 0) + m[0].length;
    }
    if (at < text.length) runs.push({ kind: "text", text: text.slice(at) });
    return runs;
}

/** Whether `text` carries a mark. */
export function hasSettingMarkup(text: string): boolean {
    return new RegExp(MARK.source).test(text);
}

/** `text` without its marks: for the search index, a tooltip's label and a screen reader. */
export function plainSettingText(text: string): string {
    return settingRuns(text)
        .map((r) => r.text)
        .join("");
}

/** `text` drawn with its marks. */
export function SettingText(p: { text: string }): JSX.Element {
    return (
        <For each={settingRuns(p.text)}>
            {(run) => (run.kind === "value" ? <em class="settings-value">{run.text}</em> : run.kind === "warn" ? <span class="settings-warning">{run.text}</span> : run.text)}
        </For>
    );
}
