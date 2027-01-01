// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Editor's toolbar row for a non-text viewer: the viewer's own controls
 * first, then what every viewer offers (show the file as another viewer,
 * follow the folder, reveal it, open it with the system's app), and the
 * file's facts at the end. Only for the tab in front.
 * docs/specs/SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.3.
 */

import { ConfirmPanel, IconButton, SegmentedControl } from "@/app/element/ui";
import { revealInFileManagerLabel } from "@/app/util/file-manager-label";
import { createSignal, For, Show, type JSX } from "solid-js";
import { VIEWER_LABELS, type ViewerId } from "./viewer-choice";
import { t } from "@/app/i18n/i18n";

export interface ViewerBarProps {
    /** The viewer's own controls (zoom, background…). */
    start?: JSX.Element;
    /** Facts about the file: dimensions, size, type. */
    facts?: string[];
    viewer: ViewerId;
    /** The viewers this file can be shown in; a switch when there are two or more. */
    options: ViewerId[];
    onReopenWith: (viewer: ViewerId) => void;
    /** Set for a viewer that can follow its folder. */
    followFolder?: { on: boolean; toggle: () => void };
    /** Absent for dropped bytes, which have no file on disk. */
    onReveal?: () => void;
    onOpenWithSystem?: OpenWithSystem;
}

/** Opens the file with the system's app. Resolves `true` when nothing was opened because that would run the file and
 *  the person has not said yes to it (`runConfirmed`). */
export type OpenWithSystem = ((runConfirmed?: boolean) => unknown) & { asking?: () => void };

export function ViewerBar(props: ViewerBarProps): JSX.Element {
    // "Run this file?", for a file srv says the system would run.
    const [asksToRun, setAsksToRun] = createSignal(false);
    const openWithSystem = () => void Promise.resolve(props.onOpenWithSystem?.()).then((runs) => setAsksToRun(runs === true));

    return (
        <>
        <div class="editor-mode-toolbar editor-viewer-bar" role="toolbar" aria-label={t("editorViewerBar.aria")} data-zoom-scope="chrome">
            <Show when={props.start}>
                <div class="editor-viewer-bar-group">{props.start}</div>
            </Show>
            <Show when={props.options.length > 1}>
                <SegmentedControl<ViewerId>
                    density="compact"
                    ariaLabel={t("editorViewerBar.showFileAs")}
                    options={props.options.map((id) => ({ value: id, label: VIEWER_LABELS[id].label, title: t("editorViewerBar.showAs", { label: VIEWER_LABELS[id].label.toLowerCase() }) }))}
                    value={props.viewer}
                    onChange={(v) => props.onReopenWith(v)}
                />
            </Show>
            <div class="editor-viewer-bar-group">
                <Show when={props.followFolder}>
                    {(f) => (
                        <IconButton
                            icon="arrows-rotate"
                            density="compact"
                            pressed={f().on}
                            label={f().on ? t("editorViewerBar.following") : t("editorViewerBar.follow")}
                            onClick={() => f().toggle()}
                        />
                    )}
                </Show>
                <Show when={props.onReveal}>
                    {(reveal) => <IconButton icon="folder-open" density="compact" label={revealInFileManagerLabel()} onClick={() => reveal()()} />}
                </Show>
                <Show when={props.onOpenWithSystem}>
                    <IconButton icon="arrow-up-right-from-square" density="compact" label={t("editorViewerBar.openSystem")} onClick={openWithSystem} />
                </Show>
            </div>
            <Show when={props.facts?.length}>
                <div class="editor-viewer-bar-facts" role="status" aria-live="polite">
                    <For each={props.facts}>{(f) => <span>{f}</span>}</For>
                </div>
            </Show>
        </div>
        <Show when={asksToRun()}>
            <ConfirmPanel
                title={t("infoCard.runTitle")}
                confirmLabel={t("infoCard.run")}
                cancelLabel={t("editorViewerBar.cancel")}
                destructive
                onConfirm={() => {
                    setAsksToRun(false);
                    void props.onOpenWithSystem?.(true);
                }}
                onCancel={() => setAsksToRun(false)}
            >
                {t("editorViewerBar.runBody")}
            </ConfirmPanel>
        </Show>
        </>
    );
}
