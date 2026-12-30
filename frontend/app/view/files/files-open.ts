// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Opening a file from the Files pane by its kind (§5.4): most files in an
 * Editor pane beside the Files pane — text and code, and since the Media pane
 * was folded into the Editor also images, video, audio, PDFs, archives and
 * other binaries, which the Editor shows in their own viewer or its info
 * card. Office documents and design files go to the OS's default app. A
 * program asks first.
 * docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §5.4,
 * SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.12.1.
 */

import { takeFloatRequest } from "@/app/store/float-modifier";
import { RpcApi } from "@/app/store/rpc-api";
import { openInEditorPaneOnScreen } from "@/app/util/editor-open";
import { letNextWindowComeForward } from "@/app/util/let-window-come-forward";
import type { LayoutModel } from "@/layout/lib/layoutModel";
import { getLayoutModelForStaticTab } from "@/layout/lib/layoutModelHooks";
import { addWidgetAsPaneTab } from "@/layout/lib/layoutStack";
import { TabRpcClient } from "@/app/store/rpc-util";
import { srvPlatform } from "@/app/store/srv-info";
import type { FilesModel } from "./files-model";
import { extensionOf } from "./files-sort";

type OpenTarget = "editor" | "os" | "program";

/** Documents the system's own apps edit: the Editor only lists their facts,
 *  so they open there. Everything else opens in the Editor. */
const OS_APP = new Set(
    (
        "doc docx xls xlsx ppt pptx odt ods odp pages numbers key " +
        "psd ai sketch fig xcf blend fbx glb gltf stl"
    ).split(" ")
);

/** Files that run something when the OS opens them. */
const PROGRAM = new Set("exe msi com scr lnk app pkg appx msix url reg msp appinstaller diagcab".split(" "));

/** What the system also runs when it opens the file with its default app: a script host, a launcher or a Java
 *  launcher. These files still open in the Editor on a double-click (they are source there); only opening them
 *  with the default app asks first. */
const RUNS_WHEN_OPENED: Partial<Record<NodeJS.Platform, Set<string>>> = {
    win32: new Set("bat cmd vbs vbe js jse wsf wsh hta jar msc cpl pif application appref-ms py pyw".split(" ")),
    darwin: new Set("command tool terminal jar".split(" ")),
    linux: new Set("desktop appimage jar".split(" ")),
};

/** Whether opening `name` with the system's default app runs something (a program, a shortcut, a script). The system is
 *  the server's: the file is there, and that is where it opens. */
export function runsWhenOpenedByOs(name: string): boolean {
    const ext = extensionOf(name);
    if (PROGRAM.has(ext)) return true;
    return !!RUNS_WHEN_OPENED[srvPlatform()]?.has(ext);
}

export function openTargetOf(name: string): OpenTarget {
    const ext = extensionOf(name);
    if (PROGRAM.has(ext)) return "program";
    if (OS_APP.has(ext)) return "os";
    return "editor";
}

/** Opens `path` in the Editor: a tab of the Editor pane on screen when there
 *  is one, else a new Editor pane to the right of the Files pane. A file on a
 *  host opens in an editor on that host. */
export async function openInPane(view: "editor", path: string, besideBlockId: string, connection?: string, confined?: boolean): Promise<void> {
    // A Ctrl+click (Cmd on macOS): an Editor window of its own, not a tab of the one on screen.
    const floating = takeFloatRequest();
    // A confined pane opens through srv, which checks the path against its folder.
    if (!floating && !connection && !confined && (await openInEditorPaneOnScreen(path))) return;
    await RpcApi.PaneOpenCommand(
        TabRpcClient,
        {
            view,
            file: path,
            split_direction: "right",
            split_reference_block_id: besideBlockId,
            ...(floating ? { floating: true } : {}),
            // An editor on the host the file is on (editor-model's connection()).
            ...(connection ? { connection } : {}),
        },
        {}
    );
}

/** A file of `model`'s pane in an Editor pane beside it (a host's file in an editor on that host). */
export function openInEditor(model: FilesModel, path: string): Promise<void> {
    return openInPane("editor", path, model.blockId, model.connection() || undefined, !!model.root());
}

/** `path` with the system's default app. `confirmed`: the person has been asked and said yes (a file a container
 *  agent can write is opened only then). `runConfirmed`: they said yes to running it (srv opens a file that would
 *  run only then). */
export async function openWithOs(path: string, blockId?: string, confirmed?: boolean, runConfirmed?: boolean): Promise<void> {
    await RpcApi.FsOpenCommand(TabRpcClient, {
        path,
        block_id: blockId,
        ...(confirmed ? { confirmed: true } : {}),
        ...(runConfirmed ? { run_confirmed: true } : {}),
    });
}

export async function revealInOs(path: string, blockId?: string): Promise<void> {
    await letNextWindowComeForward();
    await RpcApi.FsRevealCommand(TabRpcClient, { path, block_id: blockId });
}

/** Opens a terminal in `dir`, to the right of the Files pane; on
 *  `connection` (an SSH host) when given, as the folder is there. */
export async function openTerminalHere(dir: string, besideBlockId: string, connection?: string): Promise<void> {
    await RpcApi.PaneOpenCommand(
        TabRpcClient,
        {
            view: "term",
            cwd: dir,
            split_direction: "right",
            split_reference_block_id: besideBlockId,
            ...(connection ? { connection } : {}),
        },
        {}
    );
}

// ── Pane tabs (several Files tabs in one pane) ────────────────────────────
//
// Files uses the app's pane tabs rather than tabs of its own: each tab is a
// whole Files block with its own folder, history and selection, and gets
// reordering, dragging between panes, tear-off and layout persistence from
// the pane-tab system (SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17.md).

/** The pane (leaf) holding `blockId` in the window tab on screen. */
function paneOf(blockId: string): { model: LayoutModel; nodeId: string } | null {
    const model = getLayoutModelForStaticTab();
    const node = model?.getNodeByBlockId(blockId);
    return model && node ? { model, nodeId: node.id } : null;
}

/** A new Files tab on `dir`, beside `fromBlockId` in its pane; on
 *  `connection` (an SSH host) when given. */
export async function openFolderInNewTab(fromBlockId: string, dir: string, connection?: string): Promise<void> {
    const pane = paneOf(fromBlockId);
    if (!pane) throw new Error("This pane isn't in the window tab on screen.");
    await addWidgetAsPaneTab(pane.model, pane.nodeId, {
        meta: { view: "files", "files:path": dir, ...(connection ? { connection } : {}) },
    });
}

export { closeOwnTab } from "@/app/util/close-own-tab";
