// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mos", async (importOriginal) => {
    const orig = await importOriginal<any>();
    return {
        ...orig,
        callBackendService: vi.fn(async () => []),
    };
});

vi.mock("@/app/store/rpc-util", async (importOriginal) => {
    const orig = await importOriginal<any>();
    return {
        ...orig,
        TabRpcClient: {
            rpcCall: vi.fn(async (cmd: string) => {
                if (cmd === "swarm.other-instances" || cmd === "swarm.other_instances") return { hosts: [] };
                if (cmd === "tower.sample") return { tasks: [], history: [] };
                return {};
            }),
        },
    };
});

import { memberMismatch, type PaneTabMember } from "./lazy-pane-tab";
import type { PaneTabHostContext, PaneTabInstance, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { makeTestHostApi } from "@/app/host/test-host";

import { atlasPaneTab } from "@/app/view/atlas/atlas";
import { auditPaneTab } from "@/app/view/audit/audit";
import { browserPaneTab } from "@/app/view/browser/browser";
import { connectorsPaneTab } from "@/app/view/connectors/connectors";
import { dronePaneTab } from "@/app/view/drone/drone";
import { editorPaneTab } from "@/app/view/editor/editor";
import { factoryPaneTab } from "@/app/view/factory/factory";
import { filesPaneTab } from "@/app/view/files/files";
import { kanbanPaneTab } from "@/app/view/kanban/kanban";
import { memoryPaneTab } from "@/app/view/memory/memory";
import { peoplePaneTab } from "@/app/view/people/people";
import { settingsPaneTab } from "@/app/view/settings/settings";
import { swarmPaneTab } from "@/app/view/swarm/swarm";
import { toolchainPaneTab } from "@/app/view/toolchain/toolchain";
import { towerPaneTab } from "@/app/view/tower/tower";
import { vaultPaneTab } from "@/app/view/vault/vault";

const lazyPanes: Array<{
    name: string;
    manifest: PaneTabManifest;
    load: () => Promise<{ create(ctx: PaneTabHostContext): PaneTabInstance }>;
}> = [
    { name: "atlas", manifest: atlasPaneTab, load: () => import("@/app/view/atlas/atlas-instance") },
    { name: "audit", manifest: auditPaneTab, load: () => import("@/app/view/audit/audit-instance") },
    { name: "browser", manifest: browserPaneTab, load: () => import("@/app/view/browser/browser-instance") },
    { name: "connectors", manifest: connectorsPaneTab, load: () => import("@/app/view/connectors/connectors-instance") },
    { name: "drone", manifest: dronePaneTab, load: () => import("@/app/view/drone/drone-instance") },
    { name: "editor", manifest: editorPaneTab, load: () => import("@/app/view/editor/editor-instance") },
    { name: "factory", manifest: factoryPaneTab, load: () => import("@/app/view/factory/factory-instance") },
    { name: "files", manifest: filesPaneTab, load: () => import("@/app/view/files/files-instance") },
    { name: "kanban", manifest: kanbanPaneTab, load: () => import("@/app/view/kanban/kanban-instance") },
    { name: "memory", manifest: memoryPaneTab, load: () => import("@/app/view/memory/memory-instance") },
    { name: "people", manifest: peoplePaneTab, load: () => import("@/app/view/people/people-instance") },
    { name: "settings", manifest: settingsPaneTab, load: () => import("@/app/view/settings/settings-instance") },
    { name: "swarm", manifest: swarmPaneTab, load: () => import("@/app/view/swarm/swarm-instance") },
    { name: "toolchain", manifest: toolchainPaneTab, load: () => import("@/app/view/toolchain/toolchain-instance") },
    { name: "tower", manifest: towerPaneTab, load: () => import("@/app/view/tower/tower-instance") },
    { name: "vault", manifest: vaultPaneTab, load: () => import("@/app/view/vault/vault-instance") },
];

function makeHostContext(): PaneTabHostContext {
    return {
        blockId: "test-block",
        meta: () => ({}),
        setMeta: vi.fn(async () => {}),
        isFocused: () => false,
        visibility: () => "active",
        splitterDragging: () => false,
    };
}

const flush = () => new Promise((r) => setTimeout(r, 0));

const originalApi = window.api;

beforeEach(() => {
    window.api = makeTestHostApi();
});

afterEach(() => {
    window.api = originalApi;
    vi.restoreAllMocks();
});

describe("lazily loaded pane tabs", () => {
    for (const { name, manifest, load } of lazyPanes) {
        it(`${name}: lazy manifest declared members match real instance`, async () => {
            const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
            const ctx = makeHostContext();

            // 1. Stand-in declared members from manifest.create(ctx)
            let standIn!: PaneTabInstance;
            const disposeStandIn = createRoot((d) => {
                standIn = manifest.create(ctx);
                return d;
            });
            const declared = Object.keys(standIn).filter(
                (k) => k !== "component" && k !== "dispose"
            ) as PaneTabMember[];
            disposeStandIn();

            // 2. Real instance from load().create(ctx)
            const module = await load();
            let real!: PaneTabInstance;
            const disposeReal = createRoot((d) => {
                real = module.create(ctx);
                return d;
            });

            // Compare members
            const mismatch = memberMismatch(declared, real);

            await flush();

            const paneTabErrors = errorSpy.mock.calls
                .map((call) => call[0])
                .filter((arg) => typeof arg === "string" && arg.includes("[pane-tab]"));

            disposeReal();
            try { real.dispose?.(); } catch {}

            expect(mismatch, `${name} has member mismatch`).toEqual([]);
            expect(paneTabErrors).toEqual([]);
        });
    }
});
