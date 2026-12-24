// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// ☰ → Workspaces, the palette's workspace commands and Settings → Window → Workspaces
// (SPEC_WORKSPACES_2026_10_23.md §3.2, §6). srv switches (`user_workspace_switch.rs`); this side asks first when
// an agent is working, then closes the windows srv closed and opens the ones
// waiting beside this one. Loaded when used, like window-close.ts.

import { t } from "@/app/i18n/i18n";
import { reopenRestoredWindows } from "@/app/init/restored-windows";
import { openModal } from "@/app/store/modalmodel";
import {
    WorkspaceService,
    type UserWorkspaceInfo,
    type WindowAgent,
    type WorkspaceImportPreview,
    type WorkspaceSwitched,
} from "@/app/store/services";
import {
    nextWorkspaceName,
    refreshWorkspaceList,
    workspaceName,
} from "@/app/store/user-workspace";
import { windowId } from "@/app/store/window-identity";
import { settingsAtom } from "@/store/config-signals";
import { atoms, getApi, openFloatingPaneEntriesAtom, openWindowEntriesAtom, pushNotification } from "@/store/global";
import { RpcApi } from "@/store/rpc-api";
import { TabRpcClient } from "@/store/rpc-util";
import { keepsRunningSetting } from "@/app/view/agent/shutdown/keeps-running-text";
import { confirmClosingUnsaved, unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { revealForQuestion } from "@/app/view/editor/editor-unsaved-reveal";
import { DONT_ASK_AGAIN, unsavedIn, warnsBeforeClosing, workingLine } from "./window-close";
import { WindowCloseConfirm } from "./window-close-confirm";
import { requestWorkspacePanel } from "@/app/statusbar/workspace-panel-request";
import { WorkspaceNameModal, WorkspacePickerModal } from "./workspace-modals";

/** `kept: false` for the confirmation of the person's own click (deleted, exported), which the history does not keep. */
function notify(type: "info" | "warning" | "error", title: string, message: string, kept = true): void {
    pushNotification({
        icon: type === "error" ? "triangle-exclamation" : "window-restore",
        title,
        message,
        timestamp: new Date().toISOString(),
        type,
        expiration: Date.now() + (type === "info" ? 6000 : 15000),
        history: kept,
    });
}

const errorText = (err: unknown): string => (err instanceof Error ? err.message : String(err));

const currentName = (): string => workspaceName(atoms.client());

/** The open workspace's name, for the Import panel in Settings. */
export const currentWorkspaceName = currentName;

/** The warning before a switch closes `workspace` while agents in it work:
 *  "Korp and Loap are working. Close Default Workspace?" */
export function switchWarningText(agents: WindowAgent[], workspace: string): { title: string; description: string } {
    return {
        title: t("workspaces.switchTitle", { working: workingLine(agents), workspace }),
        description: t("workspaces.switchStops", { count: agents.length, workspace }),
    };
}

/** Whether to go ahead and close the open workspace: at once when its agents keep running (they are
 *  parked), when none is mid-turn or when the warning is off, else when the user says so. */
export async function confirmLeaving(): Promise<boolean> {
    let agents: WindowAgent[] = [];
    try {
        agents = (await WorkspaceService.UserWorkspaceAgents()) ?? [];
    } catch (e) {
        console.warn("[workspaces] couldn't list the open workspace's agents", e);
    }
    const settings = settingsAtom() as Record<string, unknown>;
    // A switch parks the workspace's agents when they keep running without a pane: nothing is stopped to warn about.
    if (keepsRunningSetting(settings?.["agents:always_available"]) || !warnsBeforeClosing(agents, settings)) return true;
    return new Promise<boolean>((resolve) => {
        openModal(WindowCloseConfirm, {
            ...switchWarningText(agents, currentName()),
            confirmLabel: t("workspaces.closeAndSwitch"),
            onConfirm: (dontAskAgain: boolean) => {
                if (dontAskAgain) {
                    RpcApi.SetConfigCommand(TabRpcClient, DONT_ASK_AGAIN as any).catch(console.error);
                }
                resolve(true);
            },
            onCancel: () => resolve(false),
        });
    });
}

/** After srv switched: close the windows it closed, open the ones waiting
 *  beside this one, and list the workspaces again. */
async function finishSwitch(switched: WorkspaceSwitched): Promise<void> {
    for (const w of switched.closed ?? []) {
        if (!w.label) continue;
        await getApi()
            .closeWindow(w.label)
            .catch((e: unknown) => console.warn("[workspaces] couldn't close a window", w.label, e));
    }
    if (switched.beside > 0) await reopenRestoredWindows();
    void refreshWorkspaceList();
}

/** A switch rebuilds this window and closes the others, and unsaved Editor text lives only in their pages. This
 *  window's Editors are asked, each in its own pane. Another window's can't be, so the workspace stays open (said
 *  under `failure`) when its record says it holds some, or can't be read. */
async function confirmUnsaved(failure: string): Promise<boolean> {
    const own = atoms.muxWindow()?.oid;
    // A window with no id yet is still loading: nothing has been typed in it.
    const others = [...openWindowEntriesAtom(), ...openFloatingPaneEntriesAtom()].flatMap((w) =>
        w.windowId && w.windowId !== own ? [w.windowId] : []
    );
    const counts = await Promise.all(others.map(unsavedIn));
    if (counts.some((count) => count !== 0)) {
        const held = counts.some((count) => (count ?? 0) > 0);
        notify("warning", failure, t(held ? "workspaces.unsavedElsewhere" : "workspaces.unsavedUnchecked"));
        return false;
    }
    return confirmClosingUnsaved(unsavedBlocks(), revealForQuestion);
}

/** Run a switch srv makes (`run`), after the questions that are due. */
async function switchWith(run: () => Promise<WorkspaceSwitched>, failure: string): Promise<WorkspaceSwitched | null> {
    if (!(await confirmUnsaved(failure)) || !(await confirmLeaving())) return null;
    let switched: WorkspaceSwitched;
    try {
        switched = await run();
    } catch (err) {
        notify("error", failure, errorText(err));
        return null;
    }
    await finishSwitch(switched);
    return switched;
}

/** Open workspace `w`, closing the open one. */
export async function switchWorkspace(w: Pick<UserWorkspaceInfo, "id" | "name" | "current">): Promise<void> {
    if (w.current) return;
    await switchWith(() => WorkspaceService.SwitchUserWorkspace(w.id, windowId()), t("workspaces.openFailed", { name: w.name }));
}

/** New Workspace…: ask for a name, then switch to a new workspace with the
 *  default panes. */
export async function newWorkspace(): Promise<void> {
    const list = await refreshWorkspaceList();
    openModal(WorkspaceNameModal, {
        title: t("workspaces.newTitle"),
        description: t("workspaces.closes", { name: currentName() }),
        initial: nextWorkspaceName(list.map((w) => w.name)),
        confirmLabel: t("workspaces.create"),
        onSubmit: async (name: string) => {
            await switchWith(() => WorkspaceService.CreateUserWorkspace(name, windowId()), t("workspaces.createFailed"));
        },
    });
}

/** Open Workspace… (the palette's): choose one from a list. */
export async function openWorkspacePicker(): Promise<void> {
    const list = await refreshWorkspaceList();
    openModal(WorkspacePickerModal, {
        title: t("workspaces.openTitle"),
        description: t("workspaces.closes", { name: currentName() }),
        workspaces: list,
        onPick: (w: UserWorkspaceInfo) => void switchWorkspace(w),
    });
}

/** Rename workspace…: the open one, in the status bar panel's heading. */
export function renameWorkspacePrompt(): void {
    requestWorkspacePanel("rename");
}

/** Delete `w`, a workspace that isn't open. */
export async function deleteWorkspace(w: UserWorkspaceInfo): Promise<void> {
    try {
        await WorkspaceService.DeleteUserWorkspace(w.id);
    } catch (err) {
        notify("error", t("workspaces.deleteFailed", { name: w.name }), errorText(err));
        return;
    }
    await refreshWorkspaceList();
    notify("info", t("workspaces.deleted", { name: w.name }), t("workspaces.agentsKept"), false);
}

/** Delete workspace…: choose one of the others, then confirm, in the status bar panel. */
export async function deleteWorkspacePrompt(): Promise<void> {
    const others = (await refreshWorkspaceList()).filter((w) => !w.current);
    if (others.length === 0) {
        notify("info", t("workspaces.noOther"), t("workspaces.openCantDelete", { name: currentName() }));
        return;
    }
    requestWorkspacePanel("delete");
}

/** Export…: write the open workspace to a file the user picks. */
export async function exportWorkspace(): Promise<void> {
    const name = currentName();
    const path = await getApi()?.showExportWorkspaceDialog?.(name);
    if (!path) return;
    try {
        const result = await WorkspaceService.ExportUserWorkspace(path);
        if (result.warnings.length > 0) {
            notify("warning", t("workspaces.exportedCheck", { name }), [result.path, ...result.warnings].join("\n"));
        } else {
            notify("info", t("workspaces.exported", { name }), result.path, false);
        }
    } catch (err) {
        notify("error", t("workspaces.exportFailed"), errorText(err));
    }
}

/** A workspace file the person picked to import, and what it would open. */
export interface ChosenImport {
    path: string;
    preview: WorkspaceImportPreview;
}

/** Import, step 1: pick a file (an exported workspace, or an older layout file) and read what it would open. The
 *  person then confirms in Settings (`WorkspaceTransferRows`). Null when no file was picked or it can't be read,
 *  which is said in a notification. */
export async function chooseWorkspaceImport(): Promise<ChosenImport | null> {
    const path = await getApi()?.showImportWorkspaceDialog?.();
    if (!path) return null;
    try {
        return { path, preview: await WorkspaceService.PreviewImport(path) };
    } catch (err) {
        notify("error", t("workspaces.readFailed"), errorText(err));
        return null;
    }
}

/** Import, step 2: open the chosen file as a new workspace. The open workspace closes first, after its warning if
 *  one is due. */
export async function importChosenWorkspace({ path, preview }: ChosenImport, runCommands: boolean): Promise<void> {
    let notes: string[] = [];
    const switched = await switchWith(async () => {
        // A websocket command, not a service call: srv runs the file's commands and starts its agents only for
        // the person's own window, and this connection is the proof.
        const r = await RpcApi.WorkspaceImportUserWorkspaceCommand(TabRpcClient, {
            path,
            run_commands: runCommands,
            window_id: windowId(),
        });
        notes = r.notes ?? [];
        return r;
    }, t("workspaces.importFailed"));
    if (!switched) return;
    if (notes.length > 0) {
        notify("warning", t("workspaces.imported", { name: switched.name }), notes.join("\n"));
    } else {
        const counts = t("workspaces.importedCounts", {
            windows: t("workspaceModals.import.windows", { count: preview.windows }),
            tabs: t("workspaceModals.import.tabs", { count: preview.tabs.length }),
        });
        notify("info", t("workspaces.imported", { name: switched.name }), counts);
    }
}
