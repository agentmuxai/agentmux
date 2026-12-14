// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * BundleImportSelectModalPanel — Step 1 of the ABF import flow
 * (docs/specs/SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md §4 Step 1).
 *
 * Has almost no UI of its own: it triggers the native `.abf` file dialog
 * on mount, calls `bundle.import.preview` with the picked path, and
 * either advances (`onPreviewed`) or shows the parse/validation error
 * inline with a "Choose a different file" retry — per the spec, an error
 * here surfaces on THIS step rather than advancing.
 */

import { createSignal, onMount, Show, type JSX } from "solid-js";

import { Button } from "@/element/button";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { getApi } from "@/util/app-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { BundleImportPreviewResponse } from "@/app/store/rpc-api";

interface BundleImportSelectModalPanelProps {
    onPreviewed: (filePath: string, preview: BundleImportPreviewResponse) => void;
    onCancel: () => void;
}

export const BundleImportSelectModalPanel = (
    props: BundleImportSelectModalPanelProps,
): JSX.Element => {
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    // Once the user picks a file (or explicitly cancels the OS dialog
    // twice with nothing chosen), we don't want to keep re-firing the
    // native dialog on every render -- track whether we've prompted yet.
    const [awaitingPick, setAwaitingPick] = createSignal(true);

    const pickAndPreview = async () => {
        setError(null);
        setAwaitingPick(false);
        const path = await getApi()?.showOpenBundleDialog?.();
        if (!path) {
            // User cancelled the OS dialog with nothing chosen -- close
            // the whole flow rather than leaving an empty modal open.
            props.onCancel();
            return;
        }
        setBusy(true);
        try {
            const preview = await RpcApi.BundleImportPreviewCommand(TabRpcClient, { file_path: path });
            setBusy(false);
            props.onPreviewed(path, preview);
        } catch (e) {
            setBusy(false);
            setError((e as Error)?.message ?? String(e));
        }
    };

    onMount(() => {
        void pickAndPreview();
    });

    return (
        <>
            <header class="modal-panel-header">
                <h2 class="modal-panel-title">{t("bundleImport.select.title")}</h2>
                <p class="modal-panel-description">
                    <Rich k="bundleImport.select.pick" />
                </p>
            </header>
            <div class="modal-panel-body bundle-import-select-body">
                <Show when={busy()}>
                    <div class="bundle-import-select-status">{t("bundleImport.select.reading")}</div>
                </Show>
                <Show when={error()}>
                    <div class="bundle-import-select-error">{error()}</div>
                </Show>
                <Show when={!busy() && !awaitingPick()}>
                    <Button onClick={() => void pickAndPreview()} className="green">
                        {t("bundleImport.select.another")}
                    </Button>
                </Show>
            </div>
            <footer class="modal-panel-footer">
                <Button onClick={() => props.onCancel()} disabled={busy()} data-modal-dismiss>
                    {t("bundleImport.select.cancel")}
                </Button>
            </footer>
        </>
    );
};

BundleImportSelectModalPanel.displayName = "BundleImportSelectModalPanel";
