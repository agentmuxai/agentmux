// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Settings → Window → Workspaces: Export this workspace, Import a workspace. They were in the logo menu and the
// palette. The import confirms in a panel under its row, not in a window modal (the `ui-confirm-panels` skill).

import { Button, ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { hostHas } from "@/util/host-caps";
import { fireAndForget } from "@/util/util";
import { createSignal, For, Show, type JSX } from "solid-js";
import type { ChosenImport } from "@/app/window/workspaces";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";
import { SettingRow } from "../settings-controls";
import "./workspace-transfer.scss";

// ── Search index: found by "export workspace", "import workspace", "backup", "share" ──

export const WORKSPACE_TRANSFER_SETTINGS = {
    exportWorkspace: settingEntry({
        id: "window.workspace_export",
        labelKey: "settings.window.workspaceExport.label",
        descriptionKey: "settings.window.workspaceExport.description",
        section: "window",
        keywords: ["export workspace", "save workspace", "backup", "share", "layout file", "windows and tabs"],
    }),
    importWorkspace: settingEntry({
        id: "window.workspace_import",
        labelKey: "settings.window.workspaceImport.label",
        descriptionKey: "settings.window.workspaceImport.description",
        section: "window",
        keywords: ["import workspace", "open workspace file", "restore", "layout file", "windows and tabs"],
    }),
} satisfies Record<string, SettingsIndexEntry>;

/** The workspaces module is loaded when used, as the logo menu and palette did: it reads the window's stores. */
const workspaces = () => import("@/app/window/workspaces");

/**
 * What an import is about to open, before it opens it: the windows and tabs, what can't be reproduced here, and
 * every terminal command, which runs only if "Run these commands" stays ticked (ticked only for a file this
 * AgentMux saved). The open workspace closes first.
 */
function ImportPanel(props: { chosen: ChosenImport; current: string; onClose: () => void }): JSX.Element {
    const preview = () => props.chosen.preview;
    const [runCommands, setRunCommands] = createSignal(preview().trusted);
    const windows = () => {
        const { windows, closed } = preview();
        return closed > 0
            ? t("workspaceModals.import.windowsClosed", { count: windows, closed })
            : t("workspaceModals.import.windows", { count: windows });
    };
    return (
        <ConfirmPanel
            class="workspace-import-panel"
            title={t("workspaceModals.import.title", { name: preview().name })}
            confirmLabel={t("workspaceModals.import.confirm")}
            cancelLabel={t("workspaceModals.cancel")}
            onConfirm={async () => {
                await (await workspaces()).importChosenWorkspace(props.chosen, runCommands());
                props.onClose();
            }}
            onCancel={props.onClose}
        >
            <div class="workspace-import-preview" data-testid="import-preview">
                <p>
                    {t("workspaceModals.import.description", {
                        windows: windows(),
                        tabs: t("workspaceModals.import.tabs", { count: preview().tabs.length }),
                        current: props.current,
                    })}
                </p>
                <For each={preview().tabs}>
                    {(tab) => (
                        <section>
                            <strong>{tab.name || t("workspaceModals.import.tab")}</strong>
                            <ul>
                                <For each={tab.panes}>{(pane) => <li>{pane}</li>}</For>
                            </ul>
                        </section>
                    )}
                </For>
                <Show when={preview().notes.length > 0}>
                    <section data-testid="import-preview-notes">
                        <strong>{t("workspaceModals.import.notes")}</strong>
                        <ul>
                            <For each={preview().notes}>{(note) => <li>{note}</li>}</For>
                        </ul>
                    </section>
                </Show>
                <Show when={preview().commands.length > 0}>
                    <section data-testid="import-preview-commands">
                        <strong>{t("workspaceModals.import.commands")}</strong>
                        <Show when={!preview().trusted}>
                            <p>{t("workspaceModals.import.untrusted")}</p>
                        </Show>
                        <ul>
                            <For each={preview().commands}>
                                {(cmd) => (
                                    <li>
                                        <code>{cmd}</code>
                                    </li>
                                )}
                            </For>
                        </ul>
                        <label>
                            <input
                                type="checkbox"
                                data-testid="import-preview-run-commands"
                                checked={runCommands()}
                                onChange={(e) => setRunCommands(e.currentTarget.checked)}
                            />{" "}
                            {t("workspaceModals.import.runCommands")}
                        </label>
                    </section>
                </Show>
            </div>
        </ConfirmPanel>
    );
}

/** What stands in a button's place where the host has no file dialog (AgentMux Web). */
const needsDesktop = () => <span class="setting-devices-muted">{t("settings.window.workspaceTransfer.needsDesktop")}</span>;

/** The two rows, and the import's confirm panel under them once a file is chosen. */
export function WorkspaceTransferRows(): JSX.Element {
    const [chosen, setChosen] = createSignal<{ chosen: ChosenImport; current: string } | null>(null);
    const [choosing, setChoosing] = createSignal(false);
    const exportIt = () => fireAndForget(async () => (await workspaces()).exportWorkspace());
    const importIt = () =>
        fireAndForget(async () => {
            if (choosing()) return;
            setChoosing(true);
            try {
                const m = await workspaces();
                const picked = await m.chooseWorkspaceImport();
                if (picked) setChosen({ chosen: picked, current: m.currentWorkspaceName() });
            } finally {
                setChoosing(false);
            }
        });
    return (
        <>
            <SettingRow
                id={WORKSPACE_TRANSFER_SETTINGS.exportWorkspace.id}
                label={WORKSPACE_TRANSFER_SETTINGS.exportWorkspace.label}
                description={WORKSPACE_TRANSFER_SETTINGS.exportWorkspace.description}
                control={
                    <Show when={hostHas("nativeDialogs")} fallback={needsDesktop()}>
                        <Button onClick={exportIt}>{t("settings.window.workspaceExport.button")}</Button>
                    </Show>
                }
            />
            <SettingRow
                id={WORKSPACE_TRANSFER_SETTINGS.importWorkspace.id}
                label={WORKSPACE_TRANSFER_SETTINGS.importWorkspace.label}
                description={WORKSPACE_TRANSFER_SETTINGS.importWorkspace.description}
                control={
                    <Show when={hostHas("nativeDialogs")} fallback={needsDesktop()}>
                        <Button onClick={importIt} disabled={choosing()}>
                            {t("settings.window.workspaceImport.button")}
                        </Button>
                    </Show>
                }
            />
            {/* keyed: a new pick builds a new panel, so one file's "run commands" tick never carries to the next */}
            <Show when={chosen()} keyed>
                {(c) => <ImportPanel chosen={c.chosen} current={c.current} onClose={() => setChosen(null)} />}
            </Show>
        </>
    );
}
