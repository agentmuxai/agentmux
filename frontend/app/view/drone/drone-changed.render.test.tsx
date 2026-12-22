// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The notice under the Drone bar when someone else saved the open drone: it says who, and offers the choice only when there are unsaved edits. */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DroneDefinition } from "@/types/rpc/DroneDefinition";

const rpc = vi.hoisted(() => ({ state: vi.fn(), get: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneCardsCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDronePayloadSchemaCommand: () => Promise.resolve(null),
        ListBundlesCommand: () => Promise.resolve([]),
        JobsTemplatesListCommand: () => Promise.resolve({ templates: [] }),
        GetDroneStateCommand: () => rpc.state(),
        GetDroneCommand: () => rpc.get(),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// Several parts of the pane listen for the same event: every listener hears it.
const listeners = new Set<() => void>();
const handlers = { get: (_event: string) => () => [...listeners].forEach((l) => l()), clear: () => listeners.clear() };
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: () => void) => {
        if (event === "drones:changed") listeners.add(handler);
        return () => listeners.delete(handler);
    },
}));

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

const drone = (name: string): DroneDefinition => ({
    id: "d1",
    name,
    description: "",
    graph: { nodes: [{ id: "n0", position: { x: 0, y: 0 }, data: { kind: "variables" } }], edges: [] },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
});

let model: DroneViewModel;
let revision = "r1";
let current = drone("Mine");
const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};
const button = (root: HTMLElement, label: string) => [...root.querySelectorAll("button")].find((b) => b.textContent?.trim() === label);

beforeEach(async () => {
    revision = "r1";
    current = drone("Mine");
    rpc.state.mockImplementation(async () => ({ revision, saved_by: "agent:opaz", saved_at: 1 }));
    rpc.get.mockImplementation(async () => current);
    model = new DroneViewModel({ blockId: "drone-changed-render-block", meta: () => ({ "drone:section": "drones" }) } as any);
    await flush();
    await model.openDrone("d1");
    await flush();
});

afterEach(() => {
    cleanup();
    model.dispose();
    handlers.clear();
    vi.clearAllMocks();
});

describe("the notice that someone else saved the open drone", () => {
    it("says who, with no choice, when the pane had nothing unsaved", async () => {
        const { container } = render(() => <DroneView model={model} />);
        revision = "r2";
        current = drone("Mine, changed");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("opaz changed this drone"));
        expect(button(container, "Use theirs")).toBeUndefined();
        fireEvent.click(button(container, "OK")!);
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')).toBeNull());
    });

    it("offers theirs or mine when there are unsaved edits, and keeps the edits until one is chosen", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Mine, renamed");
        revision = "r2";
        current = drone("Theirs");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("while you were editing"));
        expect(model.draftAtom().name).toBe("Mine, renamed");
        fireEvent.click(button(container, "Use theirs")!);
        await waitFor(() => expect(model.draftAtom().name).toBe("Theirs"));
        expect(container.querySelector('[data-testid="drone-changed"]')).toBeNull();
    });

    it("keeps an open trigger form that was typed in, and asks", async () => {
        const { container } = render(() => <DroneView model={model} />);
        fireEvent.click(button(container, "Add trigger")!);
        const name = () => container.querySelector<HTMLInputElement>(".drone-when-editor input");
        fireEvent.input(name()!, { target: { value: "Mondays" } });
        revision = "r2";
        current = drone("Theirs");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("while you were editing"));
        expect(name()?.value).toBe("Mondays");
        expect(model.draftAtom().name).toBe("Mine");
    });

    it("reloads over a trigger form nothing was typed in, as before", async () => {
        const { container } = render(() => <DroneView model={model} />);
        fireEvent.click(button(container, "Add trigger")!);
        revision = "r2";
        current = drone("Theirs");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(model.draftAtom().name).toBe("Theirs"));
        expect(container.querySelector(".drone-when-editor")).toBeNull();
    });
});
