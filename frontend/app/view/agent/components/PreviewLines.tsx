// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * PreviewLines — the one renderer for every tool preview's text
 * (docs/reports/REPORT_TOOL_PREVIEW_TEXT_PIPELINE_2026_10_08.md §5.2).
 *
 * Takes a {@link PreviewDoc} from `preview-text/` and draws one block per line:
 * the line number or diff marker in its own box, then the text. Because the
 * gutter and marker aren't part of the text, they take no part in tab stops,
 * wrapping or selection, and a diff line's background spans the whole line.
 *
 * Code and diffs are highlighted per line once Shiki resolves; until then (and
 * for languages Shiki can't load) the plain text shows, in the same layout, so
 * nothing moves when the colours arrive. The `mode` decides whether long lines
 * scroll sideways (code, command output) or wrap (prose).
 */

import { LinkifiedText } from "@/app/element/linkified-text";
import "@/app/element/shiki-themed.scss";
import clsx from "clsx";
import { createEffect, createMemo, createSignal, For, onCleanup, Show, untrack, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { highlightDoc, sameTokens, type CodeToken } from "../preview-text/highlight";
import { keepLines } from "../preview-text/keep-lines";
import type { PreviewDoc, PreviewLine, PreviewMode } from "../preview-text/types";
import { OutputHiddenMarker } from "./OutputHiddenMarker";

/** How each kind shows unless the caller says otherwise
 *  (REPORT_TOOL_PREVIEW_TEXT_PIPELINE_2026_10_08.md §8). */
const DEFAULT_MODE: Record<PreviewDoc["kind"], PreviewMode> = {
    code: "scroll",
    diff: "scroll",
    output: "scroll",
    json: "scroll",
    prose: "wrap",
};

const MARKER_CLASS: Record<string, string> = { "+": "add", "-": "del", " ": "ctx", "@@": "hunk" };

interface PreviewLinesProps {
    doc: PreviewDoc;
    mode?: PreviewMode;
    /** Turn URLs in unhighlighted lines into links. */
    linkify?: boolean;
    class?: string;
}

/**
 * Shiki's runs for each row the list draws, keyed by that row's object. A flush used to drop the runs and then put
 * them back: every row was drawn as plain text and then rebuilt with its runs, for each new line of the stream, so
 * `mut childList span.agent-preview-text` was the page's busiest write while panes streamed (the census's 1,750 in a
 * 5 s sample). A row that did not change keeps the exact run array it had, so its runs are not written at all. A row
 * whose text changed drops its runs at once, so the new text shows in the same frame, and gets the fresh ones when
 * Shiki resolves.
 */
function createRunsByRow(
    doc: () => PreviewDoc,
    rows: () => PreviewLine[]
): () => Map<PreviewLine, CodeToken[] | null> | null {
    const [runsByRow, setRunsByRow] = createSignal<Map<PreviewLine, CodeToken[] | null> | null>(null);
    createEffect(() => {
        const preview = doc();
        // Read now: the map is keyed by the very row objects the list draws.
        const drawn = rows();
        if (preview.kind !== "code" && preview.kind !== "diff") {
            setRunsByRow(null);
            return;
        }
        // The rows that did not change keep their runs; a new or changed row goes plain until its fresh runs arrive.
        // Read untracked: the effect writes this signal below, and must not re-run for its own write.
        const previous = untrack(runsByRow);
        if (previous && drawn.length > 0) {
            let dropped = false;
            const kept = new Map<PreviewLine, CodeToken[] | null>();
            for (const row of drawn) {
                const before = previous.get(row);
                if (before === undefined) dropped = true;
                kept.set(row, before ?? null);
            }
            if (dropped || kept.size !== previous.size) setRunsByRow(kept);
        }
        let cancelled = false;
        onCleanup(() => (cancelled = true));
        void highlightDoc(preview).then((fresh) => {
            if (cancelled) return;
            if (!fresh) {
                setRunsByRow(null);
                return;
            }
            const before = untrack(runsByRow);
            const next = new Map<PreviewLine, CodeToken[] | null>();
            for (let i = 0; i < drawn.length; i++) {
                const runs = fresh[i] ?? null;
                const kept = before?.get(drawn[i]);
                next.set(drawn[i], kept !== undefined && sameTokens(kept, runs) ? kept : runs);
            }
            setRunsByRow(next);
        });
    });
    return runsByRow;
}

export function PreviewLines(props: PreviewLinesProps): JSX.Element {
    // A line that did not change stays the same object, so its row is not touched when a stream is drawn again
    // (preview-text/keep-lines.ts).
    const lines = createMemo<PreviewLine[]>((prev) => keepLines(prev, props.doc.lines), []);
    const runsByRow = createRunsByRow(() => props.doc, lines);

    const mode = () => props.mode ?? DEFAULT_MODE[props.doc.kind];
    // Memos: read once per line below, and the gutter width walks every line.
    const gutterWidth = createMemo(() => {
        let max = 0;
        for (const l of props.doc.lines) if (l.number != null) max = Math.max(max, String(l.number).length);
        return max;
    });
    const hasMarkers = createMemo(() => props.doc.kind === "diff");

    return (
        <div
            class={clsx("agent-preview", `agent-preview--${mode()}`, props.class)}
            data-kind={props.doc.kind}
            style={gutterWidth() > 0 ? { "--agent-preview-gutter": `${gutterWidth()}ch` } : undefined}
        >
            <Show when={props.doc.truncated === "tail"}>
                <TruncatedMarker kept="tail" />
            </Show>
            <Show when={props.doc.hidden?.from === "tail"}>
                <OutputHiddenMarker hidden={props.doc.hidden!.count} noun="line" from="tail" />
            </Show>
            <div class="agent-preview-lines">
                <For each={lines()}>
                    {(line) => (
                        <div
                            class={clsx(
                                "agent-preview-line",
                                line.marker && `agent-preview-line--${MARKER_CLASS[line.marker]}`,
                                line.stream && `agent-preview-line--${line.stream}`
                            )}
                        >
                            <Show when={gutterWidth() > 0}>
                                <span class="agent-preview-gutter" aria-hidden="true">
                                    {line.number ?? ""}
                                </span>
                            </Show>
                            <Show when={hasMarkers() && line.marker !== "@@"}>
                                <span class="agent-preview-marker" aria-hidden="true">
                                    {line.marker}
                                </span>
                            </Show>
                            <span class="agent-preview-text">
                                <LineText line={line} runs={() => runsByRow()?.get(line) ?? null} linkify={props.linkify} />
                            </span>
                        </div>
                    )}
                </For>
            </div>
            <Show when={props.doc.hidden?.from === "head"}>
                <OutputHiddenMarker hidden={props.doc.hidden!.count} noun="line" from="head" />
            </Show>
            <Show when={props.doc.truncated === "head"}>
                <TruncatedMarker kept="head" />
            </Show>
        </div>
    );
}

/** Where the character cap cut a preview's text: above the lines when the
 *  latest text was kept, below them when the start was. */
export function TruncatedMarker(props: { kept: "head" | "tail" }): JSX.Element {
    return (
        <div class="agent-output-hidden-marker agent-preview-truncated">
            {props.kept === "tail"
                ? t("previewLines.cutEarlier")
                : t("previewLines.cutHere")}
        </div>
    );
}

function LineText(props: { line: PreviewLine; runs: () => CodeToken[] | null; linkify?: boolean }): JSX.Element {
    return (
        <Show
            when={props.runs()}
            fallback={
                <Show
                    when={props.line.spans}
                    fallback={
                        <Show when={props.linkify} fallback={props.line.text}>
                            <LinkifiedText text={props.line.text} />
                        </Show>
                    }
                >
                    <For each={props.line.spans}>
                        {(s) => (s.classes ? <span class={s.classes}>{s.text}</span> : s.text)}
                    </For>
                </Show>
            }
        >
            <For each={props.runs() ?? undefined}>{(t) => <span class="sh-tok" style={t.vars}>{t.content}</span>}</For>
        </Show>
    );
}
