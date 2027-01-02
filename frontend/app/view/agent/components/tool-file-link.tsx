// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A tool row's detail with each file it names as a link into the Editor (a folder opens in Files). */

import { openPathLink } from "@/app/element/link-destinations";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { takeFloatRequest } from "@/app/store/float-modifier";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createMemo, For, type JSX } from "solid-js";
import { toolFilesOf, type ToolFile } from "../../../agent-model/tool-files";
import { CHANGES_FILES, toolNameOf } from "../../../agent-model/tool-descriptors";
import type { ToolNode } from "../../../agent-model/types";
import type { WriterTag } from "../../../agent-model/node-types";
import { openInEditorBeside, resolveAgentPath, sayOpenFailed, useAgentPaneFiles, type AgentPaneFiles } from "../agent-open-in-editor";

const FOLDER_TOOLS = new Set(["LS", "list_directory", "list_dir", "ReadFolder"]);

/** What a link says it does. A search's path may be one file or a folder, so it promises neither. */
function linkText(tool: string): "toolFile.openFolder" | "toolFile.openPath" | "toolFile.open" {
    if (tool === "Grep" || tool === "grep") return "toolFile.openPath";
    return FOLDER_TOOLS.has(tool) ? "toolFile.openFolder" : "toolFile.open";
}

/** What is at `path`. Only srv saying so makes it missing or a file; anything else is left to `openPathLink`. */
async function lookAt(path: string): Promise<"missing" | "file" | "other"> {
    try {
        const kind = (await RpcApi.FsListCommand(TabRpcClient, { path, limit: 1 }, {}))?.error?.kind;
        if (kind === "not_found") return "missing";
        return kind === "not_a_directory" ? "file" : "other";
    } catch {
        return "other";
    }
}

function missingText(path: string, node: ToolNode): string {
    const { status } = node;
    if (status === "running" || status === "pending_approval" || status === "awaiting_answer") return t("toolFile.notYet", { path });
    if (status === "success") return t("toolFile.gone", { path });
    return t(CHANGES_FILES.has(toolNameOf(node)) ? "toolFile.notWritten" : "toolFile.missing", { path });
}

async function openToolFile(files: AgentPaneFiles, file: ToolFile, node: ToolNode): Promise<void> {
    const floating = takeFloatRequest();
    try {
        // A container agent's path is its own: srv finds it in the agent's folders, or says why not.
        if (files.confined) {
            await openPathLink(file.path, { floating, line: file.line, owner: { confined: true, blockId: files.blockId } });
            return;
        }
        const path = resolveAgentPath(file.path, files.baseDir);
        const there = await lookAt(path);
        if (there === "missing") sayOpenFailed(missingText(path, node));
        else if (there === "file") await openInEditorBeside(files, path, { floating, line: file.line });
        else await openPathLink(path, { floating, line: file.line });
    } catch (err) {
        if (!(err as { told?: boolean } | null)?.told) sayOpenFailed(err instanceof Error ? err.message : String(err));
    }
}

/** `detail` cut into its plain text and the files in it, in order. */
function pieces(detail: string, files: ToolFile[]): (string | ToolFile)[] {
    const out: (string | ToolFile)[] = [];
    let at = 0;
    for (const file of files) {
        const lead = file.lead ?? "";
        const found = detail.indexOf(lead + file.shown, at);
        if (found < 0) continue;
        const start = found + lead.length;
        if (start > at) out.push(detail.slice(at, start));
        out.push(file);
        at = start + file.shown.length;
    }
    if (at < detail.length) out.push(detail.slice(at));
    return out;
}

export function ToolDetail(props: { node: ToolNode; detail: string; onOpen?: () => void }): JSX.Element {
    const paneFiles = useAgentPaneFiles();
    // A row a container agent wrote into another agent's pane has no folders to open from: plain text.
    const parts = createMemo(() => {
        const files = paneFiles();
        const foreign = (props.node as WriterTag).fromContainer && !files?.confined;
        return files && !foreign ? pieces(props.detail, toolFilesOf(props.node)) : [props.detail];
    });
    const label = (file: ToolFile): string => t(linkText(toolNameOf(props.node)), { path: file.path });
    const open = (e: Event, file: ToolFile): void => {
        // The row opens and closes on a click: this one is for the file.
        e.stopPropagation();
        e.preventDefault();
        // Opening can move the row from under the pointer, which then sends no leave: close its hover card now.
        props.onOpen?.();
        const files = paneFiles();
        if (files) void openToolFile(files, file, props.node);
    };
    return (
        <For each={parts()}>
            {(part) =>
                typeof part === "string" ? (
                    part
                ) : (
                    <a
                        class="agent-tool-file-link"
                        role="link"
                        tabindex="0"
                        aria-label={label(part)}
                        // The row's peek already shows a whole path; a shortened one needs its own.
                        {...(part.shown === part.path ? {} : tip(part.path))}
                        onClick={(e) => open(e, part)}
                        onKeyDown={(e) => {
                            if (e.key === "Enter") open(e, part);
                        }}
                    >
                        {part.shown}
                    </a>
                )
            }
        </For>
    );
}
