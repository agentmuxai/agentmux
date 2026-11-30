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
import { createEffect, createMemo, createSignal, For, Index, onCleanup, Show, type JSX } from "solid-js";
import { highlightDoc, type CodeToken } from "../preview-text/highlight";
import { carryTokens, reuseTokens, type KeptTokens } from "../preview-text/keep-tokens";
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

export function PreviewLines(props: PreviewLinesProps): JSX.Element {
    const [tokens, setTokens] = createSignal<(CodeToken[] | null)[] | null>(null);
    // A streamed preview is a new doc on every flush and almost all of it is last flush's lines: lines whose text did
    // not change keep their tokens (the same arrays), so only the lines that did change are rebuilt.
    let kept: KeptTokens | null = null;
    createEffect(() => {
        const doc = props.doc;
        if (doc.kind !== "code" && doc.kind !== "diff") {
            kept = null;
            setTokens(null);
            return;
        }
        const carried = carryTokens(kept, doc);
        setTokens(carried);
        let cancelled = false;
        onCleanup(() => (cancelled = true));
        void highlightDoc(doc).then((t) => {
            if (cancelled) return;
            const next = reuseTokens(carried, t);
            kept = next ? { kind: doc.kind, lang: doc.lang, lines: doc.lines, tokens: next } : null;
            setTokens(next);
        });
    });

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
                <Index each={props.doc.lines}>
                    {(line, i) => (
                        <div
                            class={clsx(
                                "agent-preview-line",
                                line().marker && `agent-preview-line--${MARKER_CLASS[line().marker!]}`,
                                line().stream && `agent-preview-line--${line().stream}`
                            )}
                        >
                            <Show when={gutterWidth() > 0}>
                                <span class="agent-preview-gutter" aria-hidden="true">
                                    {line().number ?? ""}
                                </span>
                            </Show>
                            <Show when={hasMarkers() && line().marker !== "@@"}>
                                <span class="agent-preview-marker" aria-hidden="true">
                                    {line().marker}
                                </span>
                            </Show>
                            <span class="agent-preview-text">
                                <LineText line={line()} tokens={tokens()?.[i] ?? null} linkify={props.linkify} />
                            </span>
                        </div>
                    )}
                </Index>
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
                ? "… earlier text cut: over a million characters"
                : "… text cut here: over a million characters"}
        </div>
    );
}

function LineText(props: { line: PreviewLine; tokens: CodeToken[] | null; linkify?: boolean }): JSX.Element {
    return (
        <Show
            when={props.tokens}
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
            <For each={props.tokens}>{(t) => <span class="sh-tok" style={t.vars}>{t.content}</span>}</For>
        </Show>
    );
}
