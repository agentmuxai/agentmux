// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Inline media for the agent's own messages
 * (SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md §4.1): the pane provides the
 * agent's working directory, and `MarkdownBlock` turns it into `<Markdown
 * media>`. Context rather than a prop for the same reason as
 * `agent-dormancy.tsx`: the render path runs through performance-critical
 * virtualization code that shouldn't grow a prop it only forwards.
 *
 * Only `MarkdownBlock` reads this. Tool results and file previews render
 * `<Markdown>` without `media`, so content the agent didn't write can't make
 * the pane fetch anything.
 */

import { remoteTargetOf } from "@/app/store/remote-pane-guard";
import { handBackVideo, openMediaInEditor, type MarkdownMediaOpts, type MediaGallery } from "@/app/element/markdown-media";
import { createContext, createSignal, Show, useContext, type Accessor, type JSX } from "solid-js";
import { MessageImageLightbox } from "./components/MessageImageLightbox";
import { AgentDormancyProvider } from "./agent-dormancy";
import { AgentPaneFilesProvider, type AgentPaneFiles } from "./agent-open-in-editor";
import { ToolResultLoaderProvider, type ToolResultLoader } from "./tool-result-loader";
import { isContainerAgentType, isContainerRuntime, parseRuntimeKind } from "@/util/runtime-kind";

/** Outside an agent pane: no inline media. */
const AgentMediaContext = createContext<Accessor<MarkdownMediaOpts | undefined>>(() => undefined);

export function AgentMediaProvider(props: {
    baseDir: Accessor<string>;
    /** The agent pane: srv reads a container agent's message paths from its own folders (see `MediaOwner`). */
    blockId?: Accessor<string | undefined>;
    /** A file of the message is opened by srv, not as a path of this computer: any agent not known to run on this host. */
    confined?: Accessor<boolean>;
    children: JSX.Element;
}): JSX.Element {
    // The preview that steps through one message's images and videos, over the whole tab: one per pane, opened by
    // a click on an image or a video's enlarge button.
    const [gallery, setGallery] = createSignal<MediaGallery>();
    const media = (): MarkdownMediaOpts => ({
        baseDir: props.baseDir(),
        openGallery: setGallery,
        blockId: props.blockId?.(),
        confined: props.confined?.() ?? false,
    });
    return (
        <AgentMediaContext.Provider value={media}>
            {props.children}
            {/* Fail closed: a pane called confined with no pane id to name reads nothing, in a preview either. */}
            <Show when={!(props.confined?.() && !props.blockId?.()) && gallery()}>
                {(g) => (
                    <MessageImageLightbox
                        blockId={props.blockId?.()}
                        items={g().items}
                        index={g().index}
                        start={g().start}
                        onClose={(back) => {
                            setGallery(undefined);
                            if (back) handBackVideo(back);
                        }}
                        onOpenEditor={(path) => {
                            setGallery(undefined);
                            openMediaInEditor(path, { blockId: props.blockId?.(), confined: props.confined?.() ?? false });
                        }}
                    />
                )}
            </Show>
        </AgentMediaContext.Provider>
    );
}

export function useAgentMedia(): Accessor<MarkdownMediaOpts | undefined> {
    return useContext(AgentMediaContext);
}

/**
 * `media`, for a row a container agent may have written (`fromContainer`, from srv's `amx.writer`) in a pane that is not
 * a container's: nothing it names is read as a path of this computer or from this pane, so the row is shown as in a
 * confined pane with no pane to ask (the fail-closed case above). In a pane already confined, or for any other row,
 * `media` as it is.
 */
export function mediaForRow(
    media: Accessor<MarkdownMediaOpts | undefined>,
    fromContainer: () => boolean | undefined
): Accessor<MarkdownMediaOpts | undefined> {
    return () => {
        const m = media();
        return m && fromContainer() && !m.confined ? { ...m, confined: true, blockId: undefined } : m;
    };
}

/**
 * The agent pane's render-path contexts in one place: dormancy, the
 * working directory its own messages resolve images against — the actual
 * launch cwd (`cmd:cwd`) first, else the
 * definition's `working_directory` — and what a tool call's file needs to
 * open (`agent-open-in-editor.tsx`).
 */
export function AgentPaneProviders(props: {
    dormant: Accessor<boolean>;
    /** The pane's block: its `oid` is where "Open in editor" splits from. */
    block: Accessor<{ oid?: string; meta?: Record<string, unknown> } | null | undefined>;
    agent: Accessor<{ working_directory?: string; agent_type?: string } | null | undefined>;
    /** Reads an unloaded tool result back (tool-result-loader.tsx). */
    loadToolResult?: ToolResultLoader;
    children: JSX.Element;
}): JSX.Element {
    const baseDir = (): string => (props.block()?.meta?.["cmd:cwd"] as string) || props.agent()?.working_directory || "";
    // Only when known to run on this host: the pane's `agentMode` says at once, its definition may still be loading.
    const onHost = (): boolean => {
        const mode = props.block()?.meta?.["agentMode"];
        const kind = parseRuntimeKind(mode);
        if (kind) return !isContainerRuntime(kind);
        const type = props.agent()?.agent_type;
        return type != null && !isContainerAgentType(type);
    };
    // Another computer's agent, or one over SSH: a path of theirs is never opened as a path of this computer.
    const elsewhere = (): boolean => {
        const meta = props.block()?.meta;
        const connection = meta?.["connection"];
        return remoteTargetOf(meta) != null || (typeof connection === "string" && connection !== "" && connection !== "local");
    };
    const files = (): AgentPaneFiles | undefined => {
        const blockId = props.block()?.oid;
        return blockId && !elsewhere() ? { blockId, baseDir: baseDir(), confined: !onHost() } : undefined;
    };
    return (
        <AgentDormancyProvider dormant={props.dormant}>
            <AgentMediaProvider baseDir={baseDir} blockId={() => props.block()?.oid} confined={() => !onHost()}>
                <AgentPaneFilesProvider files={files}>
                    {props.loadToolResult ? (
                        <ToolResultLoaderProvider load={props.loadToolResult}>{props.children}</ToolResultLoaderProvider>
                    ) : (
                        props.children
                    )}
                </AgentPaneFilesProvider>
            </AgentMediaProvider>
        </AgentDormancyProvider>
    );
}
