// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Editor's body for a tab whose viewer isn't text: the image, audio and
 * video, PDF, hex or info card viewer, with the shared toolbar. Only the tab in
 * front is mounted (a video behind another tab stops), and a tab's viewer
 * remounts when the tab or its viewer changes, not on a follow-folder swap.
 * docs/specs/SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.1, §4.3.
 */

import { pushNotification } from "@/app/store/global";
import { createMemo, Match, Show, Switch, type JSX } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { asksToRun, withoutAskMarker } from "@/app/util/open-asks-first";
import { writeText as clipboardWriteText } from "@/util/clipboard";
import { copyEditorMedia } from "../editor-media-copy";
import type { EditorViewModel } from "../editor-model";
import { createFollowFolder } from "./follow-folder";
import { AvViewer } from "./media/av-viewer";
import { ImageViewer } from "./image/image-viewer";
import { HexViewer } from "./hex/hex-viewer";
import { InfoCard } from "./info/info-card";
import { LargeTextViewer } from "./large/large-text-viewer";
import { PdfViewer } from "./pdf/pdf-viewer";
import { TableViewer } from "./table/table-viewer";
import { ViewerBar, type ViewerBarProps } from "./viewer-bar";
import { isProgramPath, TEXT_MAX_BYTES, textNeedsSwitch, type ViewerId } from "./viewer-choice";
import { droppedFileOf, isDroppedPath, neighbourInFolder } from "./viewer-tabs";
import "./viewers.scss";
import { t } from "@/app/i18n/i18n";

export function ViewerHost(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    // Remount on a new tab or a new viewer; a path change inside the tab
    // (follow-folder, [ / ]) only moves the viewer to the new file.
    const key = createMemo(() => {
        const tab = model.activeTabAtom();
        return tab ? `${tab.id}|${model.activeViewer()}` : "";
    });
    return (
        <Show when={key()} keyed>
            {(k: string) => {
                const [tabId, viewer] = k.split("|");
                return <ViewerFor model={model} tabId={tabId} viewer={viewer as ViewerId} />;
            }}
        </Show>
    );
}

/** The switch over the text editor for a file that isn't text (an image or
 *  binary shown as text): the only way back to its own viewer. A delimited
 *  file gets it too, to reach its table. Any other text file shown as text
 *  gets none. */
export function TextViewerSwitch(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    const tabId = () => model.activeTabAtom()?.id ?? null;
    const options = (): ViewerId[] => {
        const probe = model.viewerTabs.probe(tabId());
        return probe && textNeedsSwitch(probe) ? model.viewerTabs.options(tabId(), "text") : [];
    };
    const reopen = (v: ViewerId) => {
        const id = tabId();
        if (id) model.reopenWith(id, v);
    };
    return (
        <Show when={options().length > 1}>
            <ViewerBar viewer="text" options={options()} onReopenWith={reopen} />
        </Show>
    );
}

/** Open the file with the system's app for it, and say so when that fails. Resolves `true`, having opened nothing,
 *  when that would run the file and `runConfirmed` doesn't say the person agreed: the caller asks. */
function openWithTheSystemsApp(path: string, runConfirmed: boolean): Promise<boolean> {
    return RpcApi.FsOpenCommand(TabRpcClient, { path, ...(runConfirmed ? { run_confirmed: true } : {}) }).then(
        () => false,
        (e) => {
            if (asksToRun(e)) return true;
            pushNotification({
                icon: "fa-triangle-exclamation",
                title: t("viewerHost.openFailed"),
                message: withoutAskMarker(e instanceof Error ? e.message : String(e)),
                timestamp: new Date().toISOString(),
                type: "error",
                expiration: Date.now() + 8000,
            });
            return false;
        }
    );
}

/** A PDF's external link: a Browser pane beside this one, never the app. */
function openLinkBeside(blockId: string, url: string): void {
    void RpcApi.PaneOpenCommand(TabRpcClient, { view: "browser", url, split_direction: "right", split_reference_block_id: blockId }, {}).catch(() => {});
}

function ViewerFor(props: { model: EditorViewModel; tabId: string; viewer: ViewerId }): JSX.Element {
    const model = props.model;
    const tab = () => model.tabsAtom().find((t) => t.id === props.tabId);
    const path = () => tab()?.filePath ?? "";
    const dropped = () => isDroppedPath(path());
    const file = () => (dropped() ? droppedFileOf(path()) : undefined);
    const probe = () => model.viewerTabs.probe(props.tabId);
    const revision = () => model.viewerTabs.revision(props.tabId);
    // The yes to "Run this file?" is for the file that was asked about: after stepping to another, nothing runs.
    let askedAbout = "";
    const openWithSystem = (runConfirmed?: boolean) => {
        if (runConfirmed === true && path() !== askedAbout) return;
        askedAbout = path();
        return openWithTheSystemsApp(askedAbout, runConfirmed === true);
    };
    const follows = () => !!tab()?.followFolder;
    const canFollow = () => !dropped() && (props.viewer === "image" || props.viewer === "media");

    createFollowFolder({
        blockId: model.blockId,
        path,
        enabled: () => canFollow() && follows(),
        onNewer: (p) => model.retargetTab(props.tabId, p),
        onRewritten: () => {},
    });

    const bar = (): Omit<ViewerBarProps, "start" | "facts"> => ({
        viewer: props.viewer,
        options: model.viewerTabs.options(props.tabId, props.viewer, file()),
        onReopenWith: (v) => model.reopenWith(props.tabId, v),
        followFolder: canFollow() ? { on: follows(), toggle: () => model.setFollowFolder(props.tabId, !follows()) } : undefined,
        onReveal: dropped() ? undefined : () => void model.revealInExplorer(path()),
        // A program opens only from the info card, which asks before running it.
        onOpenWithSystem: dropped() || isProgramPath(path()) ? undefined : openWithSystem,
    });
    const mime = () => probe()?.mime || file()?.type || "";
    const openLink = (url: string) => openLinkBeside(model.blockId, url);

    return (
        <Switch>
            <Match when={props.viewer === "image"}>
                <ImageViewer
                    path={dropped() ? "" : path()}
                    file={file()}
                    revision={revision()}
                    mime={mime()}
                    size={probe()?.size}
                    bar={bar()}
                    onCopy={() => copyEditorMedia(model)}
                    onStep={dropped() ? undefined : (d) => void neighbourInFolder(path(), props.viewer, d).then((p) => p && model.retargetTab(props.tabId, p)).catch(() => {})}
                />
            </Match>
            <Match when={props.viewer === "media"}>
                <AvViewer
                    path={dropped() ? "" : path()}
                    file={file()}
                    revision={revision()}
                    mime={mime() || "video/mp4"}
                    size={probe()?.size}
                    bar={bar()}
                />
            </Match>
            <Match when={props.viewer === "pdf"}>
                <PdfViewer
                    path={dropped() ? "" : path()}
                    file={file()}
                    revision={revision()}
                    size={probe()?.size}
                    bar={bar()}
                    onOpenLink={openLink}
                    blockId={model.blockId}
                    zoom={model.zoomAtom}
                />
            </Match>
            <Match when={props.viewer === "hex"}>
                <HexViewer path={dropped() ? "" : path()} file={file()} revision={revision()} size={probe()?.size} blockId={model.blockId} memoryKey={path()} bar={bar()} />
            </Match>
            <Match when={props.viewer === "large"}>
                <LargeTextViewer path={dropped() ? "" : path()} revision={revision()} probe={probe()} blockId={model.blockId} bar={bar()} />
            </Match>
            <Match when={props.viewer === "table"}>
                <TableViewer path={dropped() ? "" : path()} revision={revision()} probe={probe()} blockId={model.blockId} bar={bar()} />
            </Match>
            <Match when={props.viewer === "info"}>
                <InfoCard
                    path={path()}
                    file={file()}
                    probe={probe()}
                    bar={bar()}
                    onOpenAsHex={() => model.reopenWith(props.tabId, "hex")}
                    note={
                        probe()?.kind === "text" && (probe()?.size ?? 0) > TEXT_MAX_BYTES
                            ? "This text file is larger than the editor opens (10 MB): open it as text to read it in parts."
                            : undefined
                    }
                    onOpenAsText={dropped() ? undefined : () => model.reopenWith(props.tabId, (probe()?.size ?? 0) > TEXT_MAX_BYTES ? "large" : "text")}
                    onOpenWithSystem={dropped() ? undefined : openWithSystem}
                    onReveal={dropped() ? undefined : () => void model.revealInExplorer(path())}
                    onCopyPath={dropped() ? undefined : () => void clipboardWriteText(path()).catch(() => {})}
                />
            </Match>
        </Switch>
    );
}
