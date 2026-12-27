// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the Editor draws around an open file: the Markdown mode toolbar and preview, the panel for a file that would not open, the language server's install banner and its status chip. */

import { createMemo, onCleanup, type Accessor, type JSX } from "solid-js";
import { Show } from "solid-js";
import { Markdown } from "@/app/element/markdown";
import { usePaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { AgentSearchBar } from "@/app/view/agent/components/AgentSearchBar";
import { useWindowHidden } from "@/app/view/agent/render-dormant";
import { Button, CloseButton, SegmentedControl } from "@/app/element/ui";
import { redactSecrets } from "@/app/errors/redact";
import { t } from "@/app/i18n/i18n";
import { keyLabel } from "@/app/keybindings";
import { gatedPlaceOf } from "./editor-protected-gate";
import type { EditorMode, EditorViewModel } from "./editor-model";
import type { PreviewFind } from "./editor-preview-find";
import { isDroppedPath } from "./viewers/viewer-tabs";
import { previewMedia } from "./editor-preview-media";
import { lspBannerKey } from "./editor-lsp-status";
import { installHintFor } from "./lsp/install-hints";
import type { LspState } from "./lsp/lsp-client";

/** Preview, Source and Split, for a Markdown file. */
export function EditorModeToolbar(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    return (
        <div class="editor-mode-toolbar" data-zoom-scope="chrome">
            <SegmentedControl<EditorMode>
                density="compact"
                ariaLabel={t("editorPanels.viewMode")}
                options={[
                    { value: "preview", label: t("editorPanels.preview"), title: t("editorPanels.previewTip", { key: keyLabel("mod+shift+v") }) },
                    { value: "source", label: t("editorPanels.source"), title: t("editorPanels.sourceTip") },
                    { value: "split", label: t("editorPanels.split"), title: t("editorPanels.splitTip") },
                ]}
                value={model.editorMode()}
                onChange={(mode) => model.setEditorMode(mode)}
            />
        </div>
    );
}

/** Full-pane panel for a file that failed to load: it replaces the CodeMirror body for the active tab while the error sticks. */
export function EditorErrorPanel(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    return (
        <div class="editor-error-panel" role="alert">
            <div class="editor-error-panel-icon" aria-hidden="true">⚠</div>
            <div class="editor-error-panel-title">{t("editorPanels.openFailed")}</div>
            <div class="editor-error-panel-path">{model.filePathAtom()}</div>
            <div class="editor-error-panel-message">{model.errorAtom()}</div>
            <div class="editor-error-panel-actions">
                {/* A dropped file has no place to read it from again. */}
                <Show when={!isDroppedPath(model.filePathAtom() ?? "")}>
                    <Button tone="accent" onClick={() => model.tryLoadAgain()}>
                        {t("editorPanels.tryAgain")}
                    </Button>
                </Show>
                <Button
                    onClick={() => {
                        const tab = model.activeTabAtom();
                        if (tab) model.closeTab(tab.id);
                    }}
                >
                    {t("editorPanels.closeTab")}
                </Button>
            </div>
        </div>
    );
}

/** A tab restored with the pane whose file is in a folder macOS asks the person about: reading it now would
 *  raise the system prompt with no word from them, so the pane says so and waits for Open. */
export function EditorProtectedNotice(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    return (
        <div class="editor-error-panel editor-protected-notice" role="status">
            <div class="editor-error-panel-path">{model.filePathAtom()}</div>
            <div class="editor-error-panel-message editor-protected-notice-message">
                {t("editorPanels.protectedFolder", { place: gatedPlaceOf(model) ?? "" })}
            </div>
            <Button class="editor-error-panel-close" onClick={() => model.gate.release(model.activeIdAtom() ?? "")}>
                {t("editorPanels.openProtectedFolder", { place: gatedPlaceOf(model) ?? "" })}
            </Button>
        </div>
    );
}

/** The language server's binary isn't on PATH: how to install it. Or the folder is a container agent's:
 *  that no server runs on the host for it. Dismissable per session. */
export function EditorLspBanner(props: {
    state: Accessor<LspState | null>;
    onDismiss: (language: string) => void;
    onCopy: (text: string) => void;
}): JSX.Element {
    return (
        <>
            {(() => {
                const state = props.state();
                if (state?.kind === "notOnHost") {
                    const key = lspBannerKey(state)!;
                    return (
                        <div class="editor-lsp-banner" role="status">
                            <div class="editor-lsp-banner-row">
                                <span class="editor-lsp-banner-icon" aria-hidden="true">ⓘ</span>
                                <span class="editor-lsp-banner-text">{t("editor.lsp.notOnHost")}</span>
                                <CloseButton size="sm" label={t("editor.lsp.dismissBanner")} onClick={() => props.onDismiss(key)} />
                            </div>
                        </div>
                    );
                }
                if (!state || state.kind !== "missing") return null;
                const hint = installHintFor(state.language);
                return (
                    <div class="editor-lsp-banner" role="status">
                        <div class="editor-lsp-banner-row">
                            <span class="editor-lsp-banner-icon" aria-hidden="true">ⓘ</span>
                            <span class="editor-lsp-banner-text">
                                {t("editorPanels.notInstalled", { name: hint?.serverName ?? state.language })}
                            </span>
                            <CloseButton
                                size="sm"
                                label={t("editor.lsp.dismissBanner")}
                                onClick={() => props.onDismiss(state.language)}
                            />
                        </div>
                        <Show when={hint}>
                            <div class="editor-lsp-banner-row editor-lsp-banner-install">
                                <span>{t("editorPanels.install")}</span>
                                <code class="editor-lsp-banner-cmd">{hint!.install}</code>
                                <Button
                                    density="compact"
                                    // SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md §5 — moved to the redacted path.
                                    onClick={() => props.onCopy(redactSecrets(hint!.install))}
                                    title={t("editorPanels.copyTip")}
                                >
                                    {t("hexViewer.copy")}
                                </Button>
                                <a
                                    class="editor-lsp-banner-docs"
                                    href={hint!.docs}
                                    target="_blank"
                                    rel="noopener noreferrer"
                                >
                                    {t("editorPanels.docs")}
                                </a>
                            </div>
                        </Show>
                    </div>
                );
            })()}
        </>
    );
}

/** The preview beside (or in place of) the source of a Markdown file. */
export function EditorMarkdownPreview(props: { model: EditorViewModel; text: Accessor<string>; find: PreviewFind }): JSX.Element {
    const model = props.model;
    const find = props.find;
    // The preview going away (the source view, another kind of file) takes its find with it.
    onCleanup(() => {
        find.setContent(undefined);
        find.close(true);
    });
    const visibility = usePaneTabVisibility(model.blockId);
    const windowHidden = useWindowHidden();
    // A document's images load only while its pane is on screen: a heavy preview in a hidden tab must never put its
    // image reads on the visible tab's main thread.
    const media = createMemo(() => {
        const m = previewMedia(model.filePathAtom(), model.connection(), !!model.activeTabAtom()?.isScratch);
        return m ? { ...m, visible: () => visibility() === "active" && !windowHidden() } : undefined;
    });
    return (
        <div
            class="editor-preview-pane"
            style={
                model.editorMode() === "split"
                    ? { height: `${model.previewHeightAtom()}px`, flex: "0 0 auto" }
                    : { flex: "1 1 auto" }
            }
        >
            <Show when={find.visible()}>
                <div
                    class="editor-preview-find"
                    ref={(el) => find.setBar(el)}
                    onKeyDown={(e) => {
                        // F3 and Shift+F3 step, as in the agent pane's find.
                        if (e.key !== "F3") return;
                        e.preventDefault();
                        if (e.shiftKey) find.prev();
                        else find.next();
                    }}
                >
                    <AgentSearchBar
                        visible={find.visible}
                        onSearch={find.search}
                        onNext={find.next}
                        onPrev={find.prev}
                        onClose={() => find.close()}
                        matchIndex={find.index}
                        matchCount={find.count}
                    />
                </div>
            </Show>
            {/* tabindex -1: a click in the document puts the keyboard here, so Ctrl+F reaches the editor's keys. */}
            <div class="editor-preview-content" tabindex="-1" ref={(el) => find.setContent(el)}>
                <Markdown
                    textAtom={() => props.text()}
                    contentClass="editor-preview-markdown-content"
                    // Local images in the document render, relative to its
                    // folder; none for a document on an SSH host.
                    media={media()}
                />
            </div>
        </div>
    );
}

/** Bottom-of-pane indicator of the language server's state. */
export function EditorLspStatusChip(props: { kind: string; text: string }): JSX.Element {
    return (
        <div class="editor-lsp-status" data-kind={props.kind}>
            <span class="editor-lsp-status-dot" />
            <span class="editor-lsp-status-text">{props.text}</span>
        </div>
    );
}
