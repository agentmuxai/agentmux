// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Open in editor" for a file the agent read or wrote
 * (SPEC_AGENT_PANE_TOOL_PEEK_ON_LINE_AND_MD_OPEN_IN_EDITOR_2026_10_11.md §2):
 * the agent pane provides its block id, so the editor opens split to its
 * right, and its working directory, which a relative path resolves against.
 * Context rather than a prop, as in `agent-media.tsx`: the render path runs
 * through the virtualized list, which shouldn't grow a prop it only forwards.
 *
 * A container agent's paths are inside its container, so no button shows for it.
 */

import { IconButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { takeFloatRequest } from "@/app/store/float-modifier";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { showBlockWithoutFocus } from "@/app/util/reveal-block";
import { createContext, Show, useContext, type Accessor, type JSX } from "solid-js";

export interface AgentPaneFiles {
    /** The agent pane's block: the editor opens to its right. */
    blockId: string;
    /** What a relative path resolves against. */
    baseDir: string;
    /** A container agent (or one not yet known to be on the host): srv opens its files, this pane reads none. */
    confined?: boolean;
}

/** Nothing to open outside an agent pane, or for an agent whose files aren't on this computer. */
const AgentPaneFilesContext = createContext<Accessor<AgentPaneFiles | undefined>>(() => undefined);

export function AgentPaneFilesProvider(props: {
    files: Accessor<AgentPaneFiles | undefined>;
    children: JSX.Element;
}): JSX.Element {
    return <AgentPaneFilesContext.Provider value={props.files}>{props.children}</AgentPaneFilesContext.Provider>;
}

export function useAgentPaneFiles(): Accessor<AgentPaneFiles | undefined> {
    return useContext(AgentPaneFilesContext);
}

/** `path` as is when absolute (POSIX, `~`, a Windows drive or UNC path), else under `baseDir`. */
export function resolveAgentPath(path: string, baseDir: string): string {
    if (!baseDir || /^(\/|~|[A-Za-z]:[\\/]|\\\\)/.test(path)) return path;
    const sep = baseDir.includes("\\") && !baseDir.includes("/") ? "\\" : "/";
    return baseDir.replace(/[\\/]+$/, "") + sep + path;
}

/**
 * `path` in the editor the agent's tab shows, as another document tab, or,
 * when the tab shows none (none open, minimized, behind another pane tab,
 * or another pane magnified), in a new editor pane split right of the agent
 * pane. srv decides which (`find_editor_block`); a new pane's file tree is
 * collapsed, the Editor's default for a pane opened on a file. No `tree_expanded`: srv
 * doesn't reuse a pane when one is given.
 */
async function openInEditorBeside(files: AgentPaneFiles, path: string): Promise<void> {
    // A Ctrl+click (Cmd on macOS): an Editor window of its own (srv doesn't reuse a pane for a floating one).
    const floating = takeFloatRequest();
    const opened = (await RpcApi.PaneOpenCommand(
        TabRpcClient,
        {
            view: "editor",
            file: resolveAgentPath(path, files.baseDir),
            split_direction: "right",
            split_reference_block_id: files.blockId,
            reuse_editor_pane: true,
            ...(floating ? { floating: true } : {}),
        },
        {}
    )) as { block_id?: string } | undefined;
    // A new pane beside a magnified agent pane would stay hidden behind it,
    // and the click would look like it did nothing: show it (un-magnify,
    // without moving focus). The frontend places a new pane a moment after
    // srv answers, so try for a short while.
    const blockId = opened?.block_id;
    // A floating window is its own window: nothing here to un-magnify.
    if (!blockId || floating) return;
    for (let i = 0; i < SHOW_TRIES; i++) {
        if (await showBlockWithoutFocus(blockId)) return;
        await new Promise((r) => setTimeout(r, SHOW_TRY_MS));
    }
}

const SHOW_TRIES = 10;
const SHOW_TRY_MS = 50;

/** The button, for a Markdown preview's top-right actions; nothing outside a host agent's pane. */
export function OpenInEditorButton(props: { path: string }): JSX.Element {
    const files = useAgentPaneFiles();
    return (
        <Show when={files() && !files()!.confined && props.path ? files() : undefined}>
            {(f) => (
                <IconButton
                    class="agent-tool-open-in-editor"
                    icon="file-lines"
                    label={t("agentOpenInEditor.label")}
                    density="compact"
                    onClick={(e: MouseEvent) => {
                        // Inside the tool's panel: a click here isn't a click on the tool.
                        e.stopPropagation();
                        openInEditorBeside(f(), props.path).catch((err) =>
                            console.warn("[agent] couldn't open the file in an editor", err)
                        );
                    }}
                />
            )}
        </Show>
    );
}
