// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Opening things from the Files pane: an entry, a folder in a new tab, a permanent delete behind its
 * confirmation, and paths to the clipboard. Split out of FilesView.
 */

import type { FsEntry } from "@/types/rpc/FsEntry";
import { errorText } from "./files-model";
import { askedFirstAgent, asksToRun } from "@/app/util/open-asks-first";
import { openFolderInNewTab, openInEditor, openInPane, openTargetOf, openWithOs, runsWhenOpenedByOs } from "./files-open";
import type { FilesLocal } from "./files-view-state";
import { t } from "@/app/i18n/i18n";
import { hostLacks } from "@/util/host-caps";

export type FilesOpening = ReturnType<typeof useFilesOpening>;

export function useFilesOpening(fv: FilesLocal) {
    const { model, setConfirm } = fv;

    /** A file with the system's default app. A program, a shortcut or a script asks first (`mustAsk`, or srv saying
     *  the system would run it); and a file a container agent can write asks first too, naming the agent (srv says
     *  so). Each yes is sent with the open. Both are panels in this pane. */
    const openWithDefaultApp = (entry: FsEntry, mustAsk: boolean = runsWhenOpenedByOs(entry.name)): void => {
        if (model.refuseInRoot(t("filesWhat.openingOther"))) return;
        // AgentMux Web: the app would start on srv's machine.
        if (hostLacks("nativeDialogs")) return model.setStatus({ text: t("filesModel.needsDesktop"), tone: "error" });
        const path = model.pathOf(entry.name);
        const fail = (err: unknown) => model.setStatus({ text: t("filesModel.openFailed", { name: entry.name, error: errorText(err) }), tone: "error" });
        const askToRun = (confirmed: boolean): void =>
            void setConfirm({
                title: t("filesOpening.runTitle", { name: entry.name }),
                message: t("filesOpening.program", { name: entry.name }),
                confirmLabel: t("infoCard.run"),
                onConfirm: () => go(confirmed, true),
            });
        const go = (confirmed: boolean, runConfirmed: boolean): void => {
            void openWithOs(path, model.blockId, confirmed, runConfirmed).catch((err) => {
                if (asksToRun(err)) return askToRun(confirmed);
                const agent = askedFirstAgent(err);
                if (agent === null) return fail(err);
                setConfirm({
                    title: t("filesOpening.openTitle", { name: entry.name }),
                    message: agent
                        ? t("filesOpening.byAgent", { name: entry.name, agent })
                        : t("filesOpening.byAnAgent", { name: entry.name }),
                    confirmLabel: t("kanban.drawer.open"),
                    onConfirm: () => go(true, runConfirmed),
                });
            });
        };
        if (!mustAsk) return go(false, false);
        askToRun(false);
    };

    const openEntry = (entry: FsEntry): void => {
        const path = model.pathOf(entry.name);
        if (entry.is_dir) {
            void model.navigate(path);
            return;
        }
        const target = openTargetOf(entry.name);
        if (target !== "editor" && model.refuseInRoot(t("filesWhat.openingFile"))) return;
        const fail = (err: unknown) => model.setStatus({ text: t("filesModel.openFailed", { name: entry.name, error: errorText(err) }), tone: "error" });
        // On a host: in an editor on that host; nothing else opens there yet.
        if (model.connection()) {
            if (target === "editor") void openInPane("editor", path, model.blockId, model.connection()).catch(fail);
            else model.notOnHost(t("filesWhat.openingPrograms"));
            return;
        }
        if (target === "editor") void openInEditor(model, path).catch(fail);
        else openWithDefaultApp(entry, target === "program");
    };

    /** A folder in a new Files tab of this pane (Ctrl+Enter, middle-click,
     *  the menu); Ctrl+T opens the folder shown. */
    const openInNewTab = (dir: string): void => {
        if (model.refuseInRoot(t("filesWhat.newTab"))) return;
        void openFolderInNewTab(model.blockId, dir, model.connection() || undefined).catch((err) =>
            model.setStatus({ text: t("filesOpening.newTabFailed", { error: errorText(err) }), tone: "error" })
        );
    };

    const askDeletePermanently = (list: FsEntry[]): void => {
        if (list.length === 0) return;
        const what = list.length === 1 ? `"${list[0].name}"` : t("filesItems.count", { count: list.length });
        const folders = list.some((e) => e.is_dir) ? ` ${t("filesOpening.folders")}` : "";
        setConfirm({
            title: t("filesOpening.deleteTitle", { what }),
            message: t("filesOpening.deleteMessage", { folders }),
            confirmLabel: t("filesOpening.deleteConfirm"),
            onConfirm: () => void model.deletePermanently(list),
        });
    };

    const copyPaths = (list: FsEntry[], quiet = false): void => {
        const text = list.map((e) => model.pathOf(e.name)).join("\n");
        void navigator.clipboard?.writeText(text).then(
            () => {
                if (!quiet) model.setStatus({ text: list.length === 1 ? t("filesOpening.copiedPath") : t("filesOpening.copiedPaths", { count: list.length }), tone: "info" }, 2500);
            },
            () => model.setStatus({ text: t("filesOpening.clipboardFailed"), tone: "error" })
        );
    };

    return { openEntry, openWithDefaultApp, openInNewTab, askDeletePermanently, copyPaths };
}
