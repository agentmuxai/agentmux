// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A tool row's detail with each file it names as a link into the Editor (a folder opens in Files). */

import { openPathLink } from "@/app/element/link-destinations";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { takeFloatRequest } from "@/app/store/float-modifier";
import { pushNotification } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createMemo, For, type JSX } from "solid-js";
import { toolFilesOf, type ToolFile } from "../../../agent-model/tool-files";
import { toolNameOf } from "../../../agent-model/tool-descriptors";
import type { ToolNode } from "../../../agent-model/types";
import type { WriterTag } from "../../../agent-model/node-types";
import { openInEditorBeside, resolveAgentPath, useAgentPaneFiles, type AgentPaneFiles } from "../agent-open-in-editor";

const FOLDER_TOOLS = new Set(["LS", "list_directory", "list_dir", "ReadFolder", "Grep", "grep"]);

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

function say(message: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("toolFile.failed"),
        message,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + 10_000,
    });
}

function missingText(path: string, status: ToolNode["status"]): string {
    if (status === "running") return t("toolFile.notYet", { path });
    if (status === "success") return t("toolFile.gone", { path });
    return t("toolFile.notWritten", { path });
}

async function openToolFile(files: AgentPaneFiles, file: ToolFile, status: ToolNode["status"]): Promise<void> {
    const floating = takeFloatRequest();
    try {
        // A container agent's path is its own: srv finds it in the agent's folders, or says why not.
        if (files.confined) {
            await openPathLink(file.path, { floating, line: file.line, owner: { confined: true, blockId: files.blockId } });
            return;
        }
        const path = resolveAgentPath(file.path, files.baseDir);
        const there = await lookAt(path);
        if (there === "missing") say(missingText(path, status));
        else if (there === "file") await openInEditorBeside(files, path, { floating, line: file.line });
        else await openPathLink(path, { floating, line: file.line });
    } catch (err) {
        if (!(err as { told?: boolean } | null)?.told) say(err instanceof Error ? err.message : String(err));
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

export function ToolDetail(props: { node: ToolNode; detail: string }): JSX.Element {
    const paneFiles = useAgentPaneFiles();
    // A row a container agent wrote into another agent's pane has no folders to open from: plain text.
    const parts = createMemo(() => {
        const files = paneFiles();
        const foreign = (props.node as WriterTag).fromContainer && !files?.confined;
        return files && !foreign ? pieces(props.detail, toolFilesOf(props.node)) : [props.detail];
    });
    const label = (file: ToolFile): string =>
        t(FOLDER_TOOLS.has(toolNameOf(props.node)) ? "toolFile.openFolder" : "toolFile.open", { path: file.path });
    const open = (e: Event, file: ToolFile): void => {
        // The row opens and closes on a click: this one is for the file.
        e.stopPropagation();
        e.preventDefault();
        const files = paneFiles();
        if (files) void openToolFile(files, file, props.node.status);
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
