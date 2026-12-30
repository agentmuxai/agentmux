// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The template picker rows and the factory ledger list
 * (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.4, §4): a pick reports the
 * template's id and nothing else, a preview template is marked, and the ledger shows who did
 * each change — with an Undo only when the caller wires undo and the change is still undoable.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const create = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { FactoryCreateCommand: create } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { createFactoryFromTemplate, FactoryLedgerList, FactoryTemplateOptions, type FactoryLedgerData, type FactoryTemplateOption } from "./factory-templates";

afterEach(() => {
    cleanup();
    create.mockClear();
});

function template(overrides: Partial<FactoryTemplateOption> = {}): FactoryTemplateOption {
    return {
        id: "software",
        type: "Software",
        name: "Software factory",
        purpose: "Ideas to shipped releases.",
        version: 1,
        source: "builtin",
        preview: false,
        stages: [
            { id: "backlog", name: "Backlog" },
            { id: "progress", name: "Building" },
        ],
        gate_count: 2,
        staffing: [{ seat: "builder", suggested_model: "a fast one" }],
        ...overrides,
    } as FactoryTemplateOption;
}

function ledger(overrides: Partial<FactoryLedgerData> = {}): FactoryLedgerData {
    return {
        board: { id: "b1", slug: "sw", name: "SW" },
        factory: { template: "software", version: 1, rev: 1 },
        changes: [
            { id: "c2", actor: "builder", actor_kind: "agent", at: 1_700_000_000_000, kind: "change", summary: "Renamed Building", undone: false, undoable: true },
            // The server's own record of a console click: kind "operator", empty actor name.
            { id: "c1", actor: "", actor_kind: "operator", at: 1_699_000_000_000, kind: "create", summary: "Made by you: board, 2 stages", undone: true, undoable: false },
        ],
        ...overrides,
    } as FactoryLedgerData;
}

describe("the template options", () => {
    it("rows name, purpose, stages and gates, and a pick reports only the template id", () => {
        const onPick = vi.fn();
        const view = render(() => <FactoryTemplateOptions templates={[template(), template({ id: "legacy-porting", name: "Legacy porting", preview: true })]} onPick={onPick} />);
        expect(view.container.textContent).toContain("Software factory");
        expect(view.container.textContent).toContain("Ideas to shipped releases.");
        expect(view.container.textContent).toContain("Backlog → Building · 2 checkpoints");
        expect(view.container.textContent).toContain("Preview");
        view.container.querySelectorAll(".factory-template-option")[1].dispatchEvent(new MouseEvent("click", { bubbles: true }));
        expect(onPick).toHaveBeenCalledWith("legacy-porting");
        expect(onPick).toHaveBeenCalledTimes(1);
    });

    it("marks the picked template pressed", () => {
        const view = render(() => <FactoryTemplateOptions templates={[template()]} pickedId="software" onPick={() => undefined} />);
        expect(view.container.querySelector(".factory-template-option")?.getAttribute("aria-pressed")).toBe("true");
    });
});

describe("createFactoryFromTemplate", () => {
    it("creates from the template id, staffing nobody", async () => {
        create.mockResolvedValue({ ok: true, change_set: "cs1", board: { id: "b1", slug: "sw", name: "SW" }, summary: "Made SW", steps: [], staffing: [] });
        const made = await createFactoryFromTemplate("software", "  SW  ");
        expect(create).toHaveBeenCalledWith({}, { template: "software", name: "SW", staff: "none" });
        expect(made).toEqual({ slug: "sw", summary: "Made SW" });
    });
});

describe("the ledger list", () => {
    it("shows each change with its actor, a person's own as You, and an undone mark", () => {
        const view = render(() => <FactoryLedgerList data={ledger()} />);
        expect(view.container.textContent).toContain("From the software template, version 1");
        expect(view.container.textContent).toContain("Renamed Building");
        expect(view.container.textContent).toContain("builder");
        expect(view.container.textContent).toContain("Made by you: board, 2 stages");
        expect(view.container.textContent).toContain("You");
        expect(view.container.textContent).toContain("undone");
    });

    it("offers Undo only on a still-undoable change, and only when the caller wires undo", () => {
        const onUndo = vi.fn(() => Promise.resolve());
        const wired = render(() => <FactoryLedgerList data={ledger()} onUndo={onUndo} undoError="Cannot undo: in use" />);
        expect(wired.container.textContent).toContain("Cannot undo: in use");
        const buttons = wired.container.querySelectorAll("button");
        expect(buttons.length).toBe(1);
        buttons[0].dispatchEvent(new MouseEvent("click", { bubbles: true }));
        expect(onUndo).toHaveBeenCalledWith("c2");
        cleanup();
        const unwired = render(() => <FactoryLedgerList data={ledger()} />);
        expect(unwired.container.querySelectorAll("button").length).toBe(0);
    });

    it("renders nothing for a board with no factory record and no changes", () => {
        const view = render(() => <FactoryLedgerList data={ledger({ factory: null, changes: [] })} />);
        expect(view.container.textContent).toBe("");
    });
});

describe("a template row's picture", () => {
    const rows = (...ids: string[]) =>
        render(() => <FactoryTemplateOptions templates={ids.map((id) => template({ id, name: id }))} onPick={() => undefined} />).container;
    const BUILT_IN = ["software", "software-tried", "research", "docs", "support", "personal", "legacy-porting", "blank"];

    it("gives every built-in template its own, decorative and without a tooltip", () => {
        const container = rows(...BUILT_IN);
        const art = [...container.querySelectorAll(".template-art")];
        expect(art.map((a) => a.getAttribute("data-template-art"))).toEqual(BUILT_IN);
        expect(art.every((a) => a.getAttribute("aria-hidden") === "true")).toBe(true);
        expect(container.querySelector("title")).toBeNull();
        const drawn = art.slice(0, -1).map((a) => a.querySelector("svg")?.innerHTML.replace(/art-[^"#)]*rx-/g, "rx-"));
        expect(new Set(drawn).size).toBe(BUILT_IN.length - 1);
        expect(art[art.length - 1].classList.contains("template-art--empty")).toBe(true);
    });

    it("points each gradient at its own picture", () => {
        const container = rows("software", "research", "docs");
        const ids = [...container.querySelectorAll("linearGradient")].map((g) => g.id);
        expect(new Set(ids).size).toBe(ids.length);
        for (const art of container.querySelectorAll(".template-art")) {
            for (const ref of art.innerHTML.matchAll(/url\(#([^)]+)\)/g)) expect(art.querySelector(`[id="${ref[1]}"]`), ref[1]).not.toBeNull();
        }
    });

    it("leaves a template it has no piece for with its words only", () => {
        const container = rows("made-elsewhere", "constructor");
        expect(container.querySelector(".template-art")).toBeNull();
        expect(container.textContent).toContain("made-elsewhere");
    });
});
