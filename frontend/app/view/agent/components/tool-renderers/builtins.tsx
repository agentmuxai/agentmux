// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The built-in result renderers: one per coarse tool kind, plus the
 * catch-all. Moved out of ToolOverlayLog.tsx
 * (SPEC_AGENT_PANE_TOOL_DESCRIPTORS_2026_09_26.md §2.5), which ended the
 * DispatchCard ↔ ToolOverlayLog import cycle: DispatchCard's no-match
 * fallback delegates to renderAgent / renderTask / renderWorkflow here.
 * Registered through tool-renderers/index.ts, like every other renderer.
 */

import { Markdown } from "@/app/element/markdown";
import { pushNotification } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { withoutAskMarker } from "@/app/util/open-asks-first";
import { formatBytes } from "@/util/format-bytes";
import { hostHas } from "@/util/host-caps";
import { Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui/Button";

import { codeDoc, markdownBodyText } from "../../preview-text/docs";
import type { PreviewDoc } from "../../preview-text/types";
import type { ResultFileFacts } from "../../providers/claude-translator";
import { fileRangeOf, formatFileRangeLong } from "../../../../agent-model/file-range";
import type { WriterTag } from "../../../../agent-model/node-types";
import type { ToolNode } from "../../../../agent-model/types";
import { BashOutputViewer } from "../BashOutputViewer";
import { CompactResult } from "../CompactResult";
import { DiffViewer } from "../DiffViewer";
import { OutputHiddenMarker } from "../OutputHiddenMarker";
import { PreviewLines, TruncatedMarker } from "../PreviewLines";
import { ResultImages, resultImagesOf } from "../ResultImages";
import { capText, MAX_TOOL_OUTPUT_LINES } from "../output-cap";
import { terminalText } from "../terminal-text";
import { anyTool, byKind, type ToolRendererEntry } from "./registry";
import { t } from "@/app/i18n/i18n";

// Per-tool result renderers, registered through BUILTIN_RENDERERS so the open-ended tool universe can be routed by name/shape rather than
// a closed switch — these are the built-in (coarse-kind) entries. The bodies are
// the former `switch` arms verbatim; behavior is unchanged. See
// SPEC_TOOL_RESULT_RENDERER_REGISTRY_2026_06_17.md (Phase 1).

/** Open a file with the system's default app, and say so when that fails: a file a container agent can write is not
 *  opened from here (it asks first, in a Files pane), and the person is told instead of nothing happening. */
function openWithTheSystemsApp(path: string): void {
    void RpcApi.FsOpenCommand(TabRpcClient, { path }).catch((e) =>
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: t("toolBuiltins.openFailed"),
            message: withoutAskMarker(e instanceof Error ? e.message : String(e)),
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 8000,
        })
    );
}

function renderEdit(node: ToolNode): JSX.Element {
    const range = fileRangeOf(node);
    return (
        <div class="agent-tool-edit">
            <Show when={range}>
                <div class="agent-tool-edit-range">
                    <span class="agent-tool-read-range">{formatFileRangeLong(range!)}</span>
                </div>
            </Show>
            <DiffViewer params={node.params as any} result={node.result as any} status={node.status} />
        </div>
    );
}

function renderBash(node: ToolNode): JSX.Element {
    return <BashOutputViewer result={node.result as any} />;
}

const isMarkdownPath = (path: string): boolean => path.endsWith(".md") || path.endsWith(".mdx");

/**
 * The file-preview pipeline Read and Write share
 * (SPEC_AGENT_PANE_PREVIEW_CLEANUPS_2026_09_26.md §4): a markdown file renders
 * as markdown, anything else as code through the preview text stage
 * (`preview-text/docs.ts` `codeDoc`: gutter as line numbers, tabs expanded,
 * dedented and narrowed, highlighted per line), with the hidden-lines marker
 * for a head-capped file. `classPrefix` keeps each tool's class names.
 */
function FilePreview(props: {
    path: string;
    /** The code view. */
    doc: PreviewDoc;
    /** What the markdown view shows. */
    markdown: string;
    classPrefix: "agent-tool-read" | "agent-tool-write";
}): JSX.Element {
    return (
        <Show
            when={isMarkdownPath(props.path)}
            fallback={<PreviewLines doc={props.doc} class={`${props.classPrefix}-content`} />}
        >
            <div class={`${props.classPrefix}-content ${props.classPrefix}-md`}>
                {/* scrollable={false}, same as MarkdownBlock: this
                        preview lives inside the virtualized document,
                        which owns the scroll. (Scrollable markdown used to
                        build an OverlayScrollbars instance per mount, 46% of
                        `flushPendingNodes` under load:
                        ANALYSIS_AGENT_PANE_FLUSH_REMOUNT_CHURN_2026_09_23.md §2.) */}
                <Markdown text={props.markdown} scrollable={false} />
            </div>
            <Show when={props.doc.hidden}>
                <OutputHiddenMarker hidden={props.doc.hidden!.count} noun="line" from="head" />
            </Show>
            <Show when={props.doc.truncated}>
                <TruncatedMarker kept={props.doc.truncated!} />
            </Show>
        </Show>
    );
}

/**
 * Claude Code appends notes for the model to the end of a Read's text
 * (`<system-reminder>…</system-reminder>`, e.g. the token cap's "PARTIAL
 * view" note). The range line already says what they say, and inside the code
 * they broke the gutter, so the preview shows only the file. Only trailing
 * notes are taken off: a file may mention the tag itself.
 */
const TRAILING_NOTE_RE = /(?:^|\n)<system-reminder>[\s\S]*?<\/system-reminder>\s*$/;

export function withoutTrailingNotes(text: string): string {
    let out = text;
    for (let m = TRAILING_NOTE_RE.exec(out); m; m = TRAILING_NOTE_RE.exec(out)) out = out.slice(0, m.index);
    return out.trimEnd();
}

/**
 * One line for a Read that returned something other than the file's text: an
 * image (its type, dimensions and size), a PDF (its size and the pages asked
 * for), or a file unchanged since the last Read. Null for a text Read.
 */
function readFactsLine(node: ToolNode): string | null {
    const file = (node.result as { file?: ResultFileFacts } | undefined)?.file;
    if (file?.kind === "unchanged") return t("toolBuiltins.unchanged");
    const images = resultImagesOf(node.result);
    const parts: string[] = [];
    if (file?.kind === "pdf") {
        parts.push("PDF");
        const pages = (node.params as { pages?: unknown } | undefined)?.pages;
        if (typeof pages === "string" && pages.trim() !== "") parts.push(t("toolBuiltins.pages", { pages: pages.trim() }));
    } else if (images.length > 0 || file?.kind === "image") {
        const type = images[0]?.mediaType
            .replace(/^image\//i, "")
            .replace(/\+xml$/i, "")
            .toUpperCase();
        parts.push(type ? t("toolBuiltins.typedImage", { type }) : t("toolBuiltins.image"));
        if (file?.width && file?.height) parts.push(`${file.width} × ${file.height}`);
    } else {
        return null;
    }
    if (file?.size != null) parts.push(formatBytes(file.size));
    return parts.join(" · ");
}

/**
 * The file a Read or Write shows as rendered Markdown (what `renderRead` and
 * `renderWrite` hand `FilePreview`), for the preview's "Open in editor"
 * button (ToolBlock); undefined when it shows no Markdown.
 */
export function markdownPreviewPath(node: ToolNode): string | undefined {
    const path: string = (node.params as any)?.file_path ?? "";
    if (!isMarkdownPath(path)) return undefined;
    if (node.tool === "Write") return (node.params as any)?.content ? path : undefined;
    if (node.tool === "Read") {
        const raw: string | undefined = (node.result as any)?.content;
        return !readFactsLine(node) && raw ? path : undefined;
    }
    return undefined;
}

function renderRead(node: ToolNode): JSX.Element {
    const filePath = (node.params as any).file_path ?? "";
    const raw: string | undefined = (node.result as any)?.content;
    const facts = readFactsLine(node);
    const file = (node.result as { file?: ResultFileFacts } | undefined)?.file;
    const images = resultImagesOf(node.result);
    // An image, PDF or unchanged-file Read has a note for the model as its
    // text, not the file: the facts line replaces it.
    const content = facts ? undefined : raw ? withoutTrailingNotes(raw) : raw;
    // Head-capped (a file is read top-down), the gutter taken off as line
    // numbers, tabs expanded from the code's own start, then dedented over
    // the VISIBLE lines only (SPEC_TOOL_PREVIEW_DEDENT_2026_08_08.md §3.2.1)
    // and narrowed: preview-text/docs.ts codeDoc.
    const doc = content ? codeDoc(content, { path: filePath, gutter: true }) : null;
    const range = fileRangeOf(node);
    return (
        <div class="agent-tool-read">
            <div class="agent-tool-file-path-row">
                <Show when={range}>
                    <span class="agent-tool-read-range">{formatFileRangeLong(range!)}</span>
                </Show>
                <span class="agent-tool-file-path">{filePath}</span>
            </div>
            <Show when={facts}>
                <div class="agent-tool-read-facts">
                    <span>{facts}</span>
                    <Show when={file?.kind === "pdf" && filePath}>
                        <Button
                            density="compact"
                            class="agent-tool-read-open"
                            title={t("builtinTools.openWithDefault")}
                            onClick={() => openWithTheSystemsApp(filePath)}
                        >
                            {t("builtinTools.open")}
                        </Button>
                        <Show when={hostHas("nativeDialogs")}>
                            <Button
                                density="compact"
                                class="agent-tool-read-open"
                                title={t("builtinTools.showInFileManager")}
                                onClick={() => void Promise.resolve(window.api?.revealInFileExplorer(filePath)).catch(console.error)}
                            >
                                {t("builtinTools.showInFolder")}
                            </Button>
                        </Show>
                    </Show>
                </div>
            </Show>
            <Show when={images.length > 0}>
                <ResultImages images={images} path={filePath || undefined} width={file?.width} height={file?.height} fromContainer={(node as WriterTag).fromContainer} />
            </Show>
            <Show
                when={doc}
                fallback={
                    <Show when={node.result && !facts}>
                        <CompactResult tool={node.tool} params={node.params as any} result={node.result} />
                    </Show>
                }
            >
                {/* Markdown gets `body`, not `withGutter`: a line-number column
                    is meaningless in rendered markdown and actively corrupts it
                    (a "1\t# Title" line is not a heading;
                    SPEC_TOOL_PREVIEW_DEDENT_2026_08_08.md §2.1). */}
                <FilePreview
                    path={filePath}
                    doc={doc!}
                    markdown={markdownBodyText(content!, { gutter: true })}
                    classPrefix="agent-tool-read"
                />
            </Show>
        </div>
    );
}

function renderWrite(node: ToolNode): JSX.Element {
    const filePath = (node.params as any).file_path ?? "";
    const content: string | undefined = (node.params as any).content;
    const bytes: number | undefined = (node.result as any)?.bytesWritten;
    const doc = content ? codeDoc(content, { path: filePath }) : null;
    const range = fileRangeOf(node);
    return (
        <div class="agent-tool-write">
            <div class="agent-tool-file-path-row">
                <Show when={range}>
                    <span class="agent-tool-read-range">{formatFileRangeLong(range!)}</span>
                </Show>
                <span class="agent-tool-file-path">{filePath}</span>
                <Show when={bytes != null}>
                    <span class="agent-tool-write-bytes">{formatBytes(bytes!)}</span>
                </Show>
            </div>
            <Show when={doc} fallback={<div class="agent-tool-write-info">{t("builtinTools.noContentWritten")}</div>}>
                <FilePreview
                    path={filePath}
                    // No gutter: Write content has no CLI-added line numbers,
                    // and the Read heuristic would misfire on a genuine
                    // tab-delimited file whose every line starts with digits
                    // and a tab, dropping that real column
                    // (SPEC_TOOL_PREVIEW_DEDENT_2026_08_08.md §3.2.3).
                    doc={doc!}
                    // Markdown is indentation-sensitive — four leading spaces
                    // are a code block, and rescaling them to two turns it into
                    // prose. Dedent only for that path (codex P2 on PR #2958);
                    // `formatMarkdownPreview` (dedent.ts) documents why.
                    markdown={markdownBodyText(content!, { gutter: false })}
                    classPrefix="agent-tool-write"
                />
            </Show>
        </div>
    );
}

// No "Pattern:" line: the row header already shows the pattern
// (tool-header.ts). SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.5.
function renderSearch(node: ToolNode): JSX.Element {
    return (
        <div class="agent-tool-search">
            <CompactResult tool={node.tool} params={node.params as any} result={node.result} />
        </div>
    );
}

// Exported (not just module-local) so `DispatchCard.tsx`'s no-match fallback
// can delegate to the SAME per-kind rendering these built-ins already do
// (the report as markdown, no-result gating) instead of a bare
// `CompactResult` call that loses both — reagent/codex P1 on PR #2676: a
// still-running unmatched Agent/Task call was showing raw "No output" and a
// completed one was losing its description entirely, guaranteed to trigger
// on the Agent History tab (which always falls back to CompactResult there).
export function renderAgent(node: ToolNode): JSX.Element {
    // A subagent's report is markdown; render it as such rather than as a
    // compact one-liner (SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.6).
    // No description line: the row header already shows it (tool-header.ts),
    // running or finished.
    // Head-capped like a Read preview: the panel's max-height bounds what's
    // visible, not the DOM, and a subagent report can be very long.
    const text = terminalText(node.result);
    const report = text ? capText(text, MAX_TOOL_OUTPUT_LINES, "head") : null;
    return (
        <div class="agent-tool-agent">
            <Show
                when={report}
                fallback={
                    <Show when={node.result}>
                        <CompactResult tool={node.tool} params={node.params as any} result={node.result} />
                    </Show>
                }
            >
                <div class="agent-tool-agent-report">
                    {/* scrollable={false} — see renderRead's markdown branch. */}
                    <Markdown text={report!.text} scrollable={false} />
                </div>
                <Show when={report!.hiddenLines > 0}>
                    <OutputHiddenMarker hidden={report!.hiddenLines} noun="line" from="head" />
                </Show>
            </Show>
        </div>
    );
}

export function renderTask(node: ToolNode): JSX.Element {
    return (
        <div class="agent-tool-task">
            <CompactResult tool={node.tool} params={node.params as any} result={node.result} />
        </div>
    );
}

export function renderWorkflow(node: ToolNode): JSX.Element {
    // The row header shows the title, or the description when there's no
    // title; repeat the description here only when the header shows the title.
    const params = node.params as any;
    const extraDesc =
        params.title && params.description && params.description !== params.title ? params.description : null;
    return (
        <div class="agent-tool-workflow">
            <Show when={extraDesc}>
                <div class="agent-tool-agent-desc">{extraDesc}</div>
            </Show>
            <Show when={node.result}>
                <CompactResult tool={node.tool} params={node.params as any} result={node.result} />
            </Show>
        </div>
    );
}

export function renderCompactDefault(node: ToolNode): JSX.Element {
    // An image a tool returned (an MCP screenshot) shows as the image, with
    // the result's text below it.
    const images = resultImagesOf(node.result);
    if (images.length === 0)
        return <CompactResult tool={node.tool} params={node.params as Record<string, unknown>} result={node.result} />;
    const text = (node.result as { content?: unknown }).content;
    return (
        <div class="agent-tool-media-result">
            <ResultImages images={images} fromContainer={(node as WriterTag).fromContainer} />
            <Show when={typeof text === "string" && text.trim() !== ""}>
                <CompactResult
                    tool={node.tool}
                    params={node.params as Record<string, unknown>}
                    result={{ content: text }}
                />
            </Show>
        </div>
    );
}

// Built-ins sit at priority 0 and the catch-all below everything; rich,
// name- or shape-matched renderers (WebSearch, mcp__* tools, DispatchCard, …)
// sit above (see registry.ts for the priority convention).
export const BUILTIN_RENDERERS: readonly ToolRendererEntry[] = [
    { priority: 0, label: "builtin:Edit", match: byKind("Edit"), render: renderEdit },
    { priority: 0, label: "builtin:Bash", match: byKind("Bash"), render: renderBash },
    { priority: 0, label: "builtin:Read", match: byKind("Read"), render: renderRead },
    { priority: 0, label: "builtin:Write", match: byKind("Write"), render: renderWrite },
    { priority: 0, label: "builtin:Search", match: byKind("Grep", "Glob"), render: renderSearch },
    { priority: 0, label: "builtin:Agent", match: byKind("Agent"), render: renderAgent },
    { priority: 0, label: "builtin:Task", match: byKind("Task"), render: renderTask },
    { priority: 0, label: "builtin:Workflow", match: byKind("Workflow"), render: renderWorkflow },
    { priority: -Infinity, label: "builtin:default", match: anyTool, render: renderCompactDefault },
];
