// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// ☰ → Workspaces (SPEC_WORKSPACES_2026_10_23.md §3.2, §6): a switch asks
// first only when an agent is working, then closes the windows srv closed and
// opens the ones waiting; New asks for a name; Delete confirms; Export and
// Import go through the host's dialogs.

import { beforeEach, describe, expect, it, vi } from "vitest";
import type { UserWorkspaceInfo, WindowAgent, WorkspaceSwitched } from "@/app/store/services";

const h = vi.hoisted(() => ({
    calls: [] as string[],
    agents: [] as WindowAgent[],
    settings: {} as Record<string, unknown>,
    modals: [] as { component: unknown; props: any }[],
    panelRequests: [] as string[],
    list: [] as UserWorkspaceInfo[],
    switched: null as WorkspaceSwitched | null,
    fail: null as string | null,
    dialogPath: null as string | null,
    pushNotification: vi.fn(),
    otherWindows: [] as { label: string; windowId: string | null }[],
    floatingPanes: [] as { label: string; windowId: string | null }[],
    unsavedFiles: {} as Record<string, number>,
}));

const { svc } = vi.hoisted(() => ({
    svc:
        (name: string, result: () => unknown) =>
        async (...args: unknown[]) => {
            h.calls.push(`${name}:${JSON.stringify(args)}`);
            if (h.fail === name) throw new Error(`${name} failed`);
            return result();
        },
}));

vi.mock("@/app/store/services", () => ({
    ObjectService: {
        // Another window's record: how many Editor files it says it holds unsaved.
        GetObject: async (oref: string) => {
            const count = h.unsavedFiles[oref.split(":")[1]];
            return { meta: count === undefined ? {} : { "window:unsavedfiles": count } };
        },
    },
    WorkspaceService: {
        UserWorkspaceAgents: svc("agents", () => h.agents),
        SwitchUserWorkspace: svc("switch", () => h.switched),
        CreateUserWorkspace: svc("create", () => h.switched),
        DeleteUserWorkspace: svc("delete", () => undefined),
        ExportUserWorkspace: svc("export", () => ({ path: h.dialogPath, warnings: [] })),
        PreviewImport: svc("preview", () => ({ name: "Ops", trusted: false, windows: 2, closed: 1, tabs: [{ name: "t", panes: [] }], commands: [], notes: [] })),
    },
}));
vi.mock("@/app/store/user-workspace", () => ({
    workspaceName: () => "Default Workspace",
    refreshWorkspaceList: async () => {
        h.calls.push("list");
        return h.list;
    },
    nextWorkspaceName: (names: string[]) => `next after ${names.join(",")}`,
    renameWorkspace: async (name: string) => {
        h.calls.push(`rename:${name}`);
    },
}));
vi.mock("@/app/init/restored-windows", () => ({
    reopenRestoredWindows: async () => {
        h.calls.push("reopen-beside");
    },
}));
vi.mock("@/app/store/window-identity", () => ({ windowId: () => "win-1" }));
vi.mock("@/store/config-signals", () => ({ settingsAtom: () => h.settings }));
vi.mock("@/store/global", () => ({
    atoms: { client: () => null, muxWindow: () => ({ oid: "win-1" }) },
    openWindowEntriesAtom: () => [{ label: "main", windowId: "win-1" }, ...h.otherWindows],
    openFloatingPaneEntriesAtom: () => h.floatingPanes,
    getApi: () => ({
        closeWindow: async (label?: string) => {
            h.calls.push(`close:${label}`);
        },
        showExportWorkspaceDialog: async (name: string) => {
            h.calls.push(`export-dialog:${name}`);
            return h.dialogPath;
        },
        showImportWorkspaceDialog: async () => {
            h.calls.push("import-dialog");
            return h.dialogPath;
        },
    }),
    pushNotification: h.pushNotification,
}));
vi.mock("@/store/rpc-api", () => ({
    RpcApi: {
        // The import is a websocket command (srv runs a file's commands only for the person's own window).
        WorkspaceImportUserWorkspaceCommand: (_c: unknown, data: Record<string, unknown>) =>
            svc("import", () => ({ ...h.switched, notes: [] }))(data.path, data.run_commands, data.window_id),
        SetConfigCommand: async (_c: unknown, patch: Record<string, unknown>) => {
            h.calls.push(`config:${JSON.stringify(patch)}`);
        },
    },
}));
vi.mock("@/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/modalmodel", () => ({
    openModal: (component: unknown, props: any) => {
        h.modals.push({ component, props });
        return { close: () => {} };
    },
    modalsModel: { isModalOpen: () => false },
}));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({
    revealForQuestion: async (blockId: string) => {
        h.calls.push(`reveal:${blockId}`);
    },
}));
vi.mock("./window-close-confirm", () => ({ WindowCloseConfirm: "WindowCloseConfirm", RemoveWindowConfirm: "RemoveWindowConfirm" }));
vi.mock("@/app/statusbar/workspace-panel-request", () => ({ requestWorkspacePanel: (kind: string) => h.panelRequests.push(kind) }));
vi.mock("./workspace-modals", () => ({
    WorkspaceNameModal: "WorkspaceNameModal",
    WorkspacePickerModal: "WorkspacePickerModal",
}));

import { registerUnsavedEditor, UnsavedQuestion } from "@/app/view/editor/editor-unsaved";
import {
    chooseWorkspaceImport,
    confirmLeaving,
    deleteWorkspacePrompt,
    exportWorkspace,
    importChosenWorkspace,
    newWorkspace,
    openWorkspacePicker,
    renameWorkspacePrompt,
    switchWarningText,
    switchWorkspace,
} from "./workspaces";

const agent = (name: string, working: boolean): WindowAgent => ({ block_id: `b-${name}`, name, working });
const ws = (id: string, name: string, current = false): UserWorkspaceInfo => ({ id, name, current, opened_at: 1, windows: 1, closed: 0 });
const lastModal = () => h.modals.at(-1)!;

beforeEach(() => {
    h.calls = [];
    h.agents = [];
    h.settings = {};
    h.modals = [];
    h.panelRequests = [];
    h.list = [ws("a", "Default Workspace", true), ws("b", "Reviews")];
    h.switched = { id: "b", name: "Reviews", closed: [{ window_id: "w2", label: "window-2" }], beside: 1 };
    h.fail = null;
    h.dialogPath = null;
    h.pushNotification.mockReset();
    h.otherWindows = [];
    h.floatingPanes = [];
    h.unsavedFiles = {};
});

describe("the warning before a switch", () => {
    it("names who is working and says the workspace keeps its windows", () => {
        const t = switchWarningText([agent("Korp", true), agent("Loap", true), agent("Idle", false)], "Default Workspace");
        expect(t.title).toBe("Korp and Loap are working. Close Default Workspace?");
        expect(t.description).toBe(
            "This stops 3 agents. Default Workspace keeps its windows, and they open again, agents resuming, when you go back to it."
        );
        expect(switchWarningText([agent("Korp", true)], "W").title).toBe("Korp is working. Close W?");
    });

    it("isn't shown when no agent is working", async () => {
        h.agents = [agent("Idle", false)];
        expect(await confirmLeaving()).toBe(true);
        expect(h.modals).toEqual([]);
    });

    it("isn't shown while agents keep running without a pane: the switch parks them", async () => {
        h.agents = [agent("Korp", true)];
        expect(await confirmLeaving()).toBe(true);
        h.settings = { "agents:always_available": true };
        expect(await confirmLeaving()).toBe(true);
        expect(h.modals).toEqual([]);
    });

    it("is shown when one is, and its answer decides", async () => {
        h.agents = [agent("Korp", true)];
        h.settings = { "agents:always_available": false };
        const yes = confirmLeaving();
        await vi.waitFor(() => expect(h.modals).toHaveLength(1));
        expect(lastModal().component).toBe("WindowCloseConfirm");
        expect(lastModal().props.title).toBe("Korp is working. Close Default Workspace?");
        expect(lastModal().props.confirmLabel).toBe("Close and switch");
        lastModal().props.onConfirm(true);
        expect(await yes).toBe(true);
        expect(h.calls).toContain('config:{"window:confirmcloseworking":false}');

        const no = confirmLeaving();
        await vi.waitFor(() => expect(h.modals).toHaveLength(2));
        lastModal().props.onCancel();
        expect(await no).toBe(false);
    });

    it("follows the window:confirmcloseworking setting", async () => {
        h.agents = [agent("Korp", true)];
        h.settings = { "agents:always_available": false, "window:confirmcloseworking": false };
        expect(await confirmLeaving()).toBe(true);
        expect(h.modals).toEqual([]);
    });
});

describe("switching", () => {
    it("asks srv, closes the windows it closed and opens the ones waiting beside", async () => {
        await switchWorkspace(ws("b", "Reviews"));
        expect(h.calls).toEqual(["agents:[]", 'switch:["b","win-1"]', "close:window-2", "reopen-beside", "list"]);
    });

    it("does nothing for the open workspace", async () => {
        await switchWorkspace(ws("a", "Default Workspace", true));
        expect(h.calls).toEqual([]);
    });

    it("does nothing when the user keeps the workspace open", async () => {
        h.agents = [agent("Korp", true)];
        h.settings = { "agents:always_available": false };
        const done = switchWorkspace(ws("b", "Reviews"));
        await vi.waitFor(() => expect(h.modals).toHaveLength(1));
        lastModal().props.onCancel();
        await done;
        expect(h.calls.some((c) => c.startsWith("switch:"))).toBe(false);
    });

    it("says so when srv can't", async () => {
        h.fail = "switch";
        await switchWorkspace(ws("b", "Reviews"));
        expect(h.pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", title: "Couldn't open Reviews", message: "switch failed" }));
        expect(h.calls.some((c) => c.startsWith("close:"))).toBe(false);
    });

    it("the palette's Open Workspace… lists every workspace and opens the one chosen", async () => {
        await openWorkspacePicker();
        expect(lastModal().component).toBe("WorkspacePickerModal");
        expect(lastModal().props.workspaces).toEqual(h.list);
        lastModal().props.onPick(h.list[1]);
        await vi.waitFor(() => expect(h.calls).toContain('switch:["b","win-1"]'));
    });
});

describe("New Workspace…", () => {
    it("asks for a name, prefilled with the next free one, then creates and switches", async () => {
        h.switched = { id: "n", name: "Ops", closed: [], beside: 0 };
        await newWorkspace();
        const m = lastModal();
        expect(m.component).toBe("WorkspaceNameModal");
        expect(m.props.initial).toBe("next after Default Workspace,Reviews");
        expect(m.props.confirmLabel).toBe("Create");
        await m.props.onSubmit("Ops");
        expect(h.calls).toContain('create:["Ops","win-1"]');
        expect(h.calls).not.toContain("reopen-beside");
    });
});

describe("unsaved Editor text", () => {
    const switched = () => h.calls.some((c) => c.startsWith("switch:") || c.startsWith("create:") || c.startsWith("import:"));
    const editor = () => {
        const question = new UnsavedQuestion();
        const unregister = registerUnsavedEditor("b-editor", { names: () => ["notes.md"], question });
        return { question, unregister };
    };

    it("is asked about in this window's Editor, and Keep open keeps the workspace", async () => {
        const { question, unregister } = editor();
        const done = switchWorkspace(ws("b", "Reviews"));
        await vi.waitFor(() => expect(question.names()).toEqual(["notes.md"]));
        expect(h.calls).toContain("reveal:b-editor");
        expect(switched()).toBe(false);
        question.answer(false);
        await done;
        expect(switched()).toBe(false);
        expect(h.modals).toEqual([]);
        unregister();
    });

    it("is asked before New Workspace switches, and Discard goes ahead", async () => {
        const { question, unregister } = editor();
        await newWorkspace();
        const done = lastModal().props.onSubmit("Ops");
        await vi.waitFor(() => expect(question.names()).toEqual(["notes.md"]));
        expect(switched()).toBe(false);
        question.answer(true);
        await done;
        expect(h.calls).toContain('create:["Ops","win-1"]');
        unregister();
    });

    it("in another window keeps the workspace open, and says why", async () => {
        h.otherWindows = [{ label: "window-2", windowId: "w2" }];
        h.unsavedFiles = { w2: 2 };
        await switchWorkspace(ws("b", "Reviews"));
        expect(switched()).toBe(false);
        expect(h.pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ type: "warning", title: "Couldn't open Reviews", message: expect.stringContaining("Another window has unsaved changes.") })
        );
    });

    it("in a floating pane keeps the workspace open too", async () => {
        h.floatingPanes = [{ label: "float-1", windowId: "f1" }];
        h.unsavedFiles = { f1: 1 };
        await switchWorkspace(ws("b", "Reviews"));
        expect(switched()).toBe(false);
    });

    it("keeps the workspace open when another window can't be checked", async () => {
        h.otherWindows = [{ label: "window-2", windowId: "w2" }];
        await switchWorkspace(ws("b", "Reviews"));
        expect(switched()).toBe(false);
        expect(h.pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ message: expect.stringContaining("Couldn't check another window for unsaved changes.") })
        );
    });

    it("asks nothing when the other windows say they hold none", async () => {
        h.otherWindows = [{ label: "window-2", windowId: "w2" }, { label: "window-3", windowId: null }];
        h.unsavedFiles = { w2: 0 };
        await switchWorkspace(ws("b", "Reviews"));
        expect(switched()).toBe(true);
        expect(h.pushNotification).not.toHaveBeenCalled();
    });
});

describe("Rename workspace…", () => {
    it("is asked in the status bar panel's heading, not in a modal", () => {
        renameWorkspacePrompt();
        expect(h.panelRequests).toEqual(["rename"]);
        expect(h.modals).toEqual([]);
    });
});

describe("Delete workspace…", () => {
    it("is asked in the status bar panel when another workspace exists, not in a modal", async () => {
        await deleteWorkspacePrompt();
        expect(h.panelRequests).toEqual(["delete"]);
        expect(h.modals).toEqual([]);
    });

    it("says so when only the open workspace exists", async () => {
        h.list = [ws("a", "Default Workspace", true)];
        await deleteWorkspacePrompt();
        expect(h.modals).toEqual([]);
        expect(h.panelRequests).toEqual([]);
        expect(h.pushNotification).toHaveBeenCalledWith(expect.objectContaining({ title: "No other workspace to delete" }));
    });
});

describe("Export… and Import…", () => {
    it("Export… writes the file the dialog picked, and nothing when cancelled", async () => {
        await exportWorkspace();
        expect(h.calls).toEqual(["export-dialog:Default Workspace"]);
        h.dialogPath = "C:/w/Default Workspace.agentmux-workspace.json";
        await exportWorkspace();
        expect(h.calls).toContain(`export:${JSON.stringify([h.dialogPath])}`);
        expect(h.pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "info", message: h.dialogPath }));
    });

    it("Import… previews the chosen file, then imports it as a new workspace and switches", async () => {
        h.dialogPath = "C:/w/Ops.agentmux-workspace.json";
        h.switched = { id: "n", name: "Ops", closed: [], beside: 1 };
        const chosen = await chooseWorkspaceImport();
        expect(chosen).toMatchObject({ path: h.dialogPath, preview: { name: "Ops" } });
        // The confirm is a panel in Settings, not a modal.
        expect(h.modals).toEqual([]);
        await importChosenWorkspace(chosen!, false);
        expect(h.calls).toContain(`import:${JSON.stringify([h.dialogPath, false, "win-1"])}`);
        expect(h.calls).toContain("reopen-beside");
        expect(h.pushNotification).toHaveBeenCalledWith(expect.objectContaining({ title: "Imported Ops", message: "2 windows, 1 tab." }));
    });

    it("Import… picks nothing when the dialog is cancelled", async () => {
        h.dialogPath = null;
        expect(await chooseWorkspaceImport()).toBeNull();
        expect(h.calls).not.toContain("preview");
    });

    it("Import… reports a file it can't read", async () => {
        h.dialogPath = "C:/w/bad.agentmux-workspace.json";
        h.fail = "preview";
        expect(await chooseWorkspaceImport()).toBeNull();
        expect(h.modals).toEqual([]);
        expect(h.pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", title: "Couldn't read the file" }));
    });
});
