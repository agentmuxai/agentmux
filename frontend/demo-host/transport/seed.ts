// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Invented ids. Nothing here is a real host, person, or fleet name. */
export const DEMO = {
    client: "demo-client",
    window: "demo-window",
    workspace: "demo-ws",
    tab: "demo-tab",
    layout: "demo-layout",
    swarm: "block-swarm",
    kanban: "block-kanban",
} as const;

type Obj = Record<string, unknown>;

function row(otype: string, oid: string, extra: Obj): Obj {
    return { otype, oid, version: 1, meta: {}, ...extra };
}

function leaf(id: string, blockId: string): Obj {
    // A child of a row is a column, the same way a stored layout tree is.
    return { id, flexDirection: "column", size: 1, data: { blockId } };
}

/** The objects a window needs before any view can mount: client, window, workspace, tab, layout, Swarm, Kanban. */
export function seedObjects(): Map<string, Obj> {
    const layout = row("layout", DEMO.layout, {
        focusednodeid: "demo-n-swarm",
        rootnode: {
            id: "demo-root",
            flexDirection: "row",
            size: 1,
            children: [leaf("demo-n-swarm", DEMO.swarm), leaf("demo-n-kanban", DEMO.kanban)],
        },
    });
    const objects: Obj[] = [
        row("client", DEMO.client, { windowids: [DEMO.window] }),
        row("window", DEMO.window, {
            workspaceid: DEMO.workspace,
            pos: { x: 0, y: 0 },
            winsize: { width: 1200, height: 800 },
            lastfocusts: 0,
        }),
        row("workspace", DEMO.workspace, {
            name: "Demo",
            tabids: [DEMO.tab],
            pinnedtabids: [],
            activetabid: DEMO.tab,
        }),
        row("tab", DEMO.tab, {
            name: "Demo",
            layoutstate: DEMO.layout,
            blockids: [DEMO.swarm, DEMO.kanban],
        }),
        layout,
        row("block", DEMO.swarm, { parentoref: `tab:${DEMO.tab}`, meta: { view: "swarm" } }),
        row("block", DEMO.kanban, { parentoref: `tab:${DEMO.tab}`, meta: { view: "kanban" } }),
    ];
    return new Map(objects.map((obj) => [`${obj.otype}:${obj.oid}`, obj]));
}

/** Widget entries so Memory and Editor, which have no palette command, can be clicked. */
export function spikeWidgets(): Record<string, Obj> {
    const entry = (view: string, label: string, order: number): Obj => ({
        label,
        "display:pinned": true,
        "display:order": order,
        blockdef: { meta: { view } },
    });
    return {
        "defwidget@memory": entry("memory", "Memory", 1),
        "defwidget@editor": entry("editor", "Editor", 2),
    };
}
