// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * No prior coverage existed for this component (see
 * docs/specs/SPEC_AGENT_RUNTIME_DROPUP_CLOSE_BUTTON_2026_08_07.md §5).
 * Covers both fixes from that spec plus the pre-existing §9.2 "stays open on
 * select" contract, which had never been pinned down by a test either:
 *
 *   1. Selecting a value does NOT close the panel (regression guard for the
 *      already-shipped SPEC_AGENT_RUNTIME_DROPUP_2026_07_09.md §9.2 decision,
 *      and for the focus-blur bug that was silently defeating it in
 *      practice — see AgentRuntimeDropup.tsx's onMouseDown comment on the
 *      option row).
 *   2. The new close button closes the panel.
 *   3. Click-outside still closes the panel.
 *   4. The close button sits outside the role="listbox" subtree.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { replaceProviderModels } from "../providers";
import { AgentRuntimeDropup } from "./AgentRuntimeDropup";

// The process-runtime report the menu listens to; each test sets it.
import { createSignal } from "solid-js";
import type { ProcessRuntime } from "../process-runtime";
const [report, setReport] = createSignal<ProcessRuntime | undefined>(undefined);
vi.mock("../process-runtime", async (importOriginal) => ({
    ...(await importOriginal<typeof import("../process-runtime")>()),
    useProcessRuntime: () => report,
}));

const patchRuntime = vi.fn();
// An srv with no routes for the harness: the panel is the harness's own models, and has no "couldn't be read" note.
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AgentModelPanelCommand: async () => ({ harness: "claude", current: null, previous: null, routes: [] }) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("../runtime-apply", () => ({
    applyRuntimeChange: vi.fn().mockResolvedValue(undefined),
    patchRuntime: (...args: unknown[]) => patchRuntime(...args),
}));

beforeEach(() => {
    patchRuntime.mockReset().mockResolvedValue({});
    setReport(undefined);
});
afterEach(() => cleanup());

function renderDropup() {
    return render(() => (
        <AgentRuntimeDropup blockId="block-1" blockAtom={() => undefined} providerId="claude" />
    ));
}

async function openPanel(): Promise<void> {
    const trigger = screen.getByRole("button", { name: /Runtime settings/i });
    await userEvent.click(trigger);
}

describe("AgentRuntimeDropup — stays open across selections", () => {
    // jsdom doesn't reproduce the real-browser quirk this guards against
    // (clicking a non-focusable element blurs the active element to
    // <body>), so the higher-level "stays open" tests below can't actually
    // detect a regression of the onMouseDown fix by themselves — they'd
    // keep passing even with it removed. This test instead asserts the
    // mechanism directly: the row's mousedown handler must call
    // preventDefault(), which is what stops a real browser from blurring
    // focus out of the panel in the first place. dispatchEvent (which
    // fireEvent wraps) returns false when preventDefault() was called on a
    // cancelable event.
    it("calls preventDefault on an option row's mousedown, to stop the browser from blurring focus out of the panel", async () => {
        renderDropup();
        await openPanel();

        const row = screen.getAllByRole("option")[0];
        const notPrevented = fireEvent.mouseDown(row);
        expect(notPrevented).toBe(false);
    });

    it("does not close the panel when an option row is clicked", async () => {
        renderDropup();
        await openPanel();
        expect(screen.getByRole("listbox")).toBeInTheDocument();

        const row = screen.getAllByRole("option")[0];
        await userEvent.click(row);

        // Still present — the real bug this test guards against closed the
        // panel here despite applySelection() never calling setOpen(false).
        expect(screen.getByRole("listbox")).toBeInTheDocument();
    });

    it("does not close when several options are clicked in sequence", async () => {
        renderDropup();
        await openPanel();

        const rows = screen.getAllByRole("option");
        await userEvent.click(rows[0]);
        await userEvent.click(rows[1]);
        await userEvent.click(rows[2]);

        expect(screen.getByRole("listbox")).toBeInTheDocument();
    });
});

describe("AgentRuntimeDropup — close button", () => {
    it("closes the panel when clicked", async () => {
        renderDropup();
        await openPanel();
        expect(screen.getByRole("listbox")).toBeInTheDocument();

        const closeBtn = screen.getByRole("button", { name: "Close" });
        await userEvent.click(closeBtn);

        expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    });

    it("is not inside the role=listbox subtree", async () => {
        renderDropup();
        await openPanel();

        const listbox = screen.getByRole("listbox");
        const closeBtn = screen.getByRole("button", { name: "Close" });
        expect(listbox.contains(closeBtn)).toBe(false);
    });

    it("does not appear as a role=option row", async () => {
        renderDropup();
        await openPanel();

        for (const option of screen.getAllByRole("option")) {
            expect(option).not.toHaveAttribute("aria-label", "Close");
        }
    });
});

describe("AgentRuntimeDropup — click outside", () => {
    it("closes the panel on an outside click", async () => {
        renderDropup();
        await openPanel();
        expect(screen.getByRole("listbox")).toBeInTheDocument();

        fireEvent.mouseDown(document.body);

        expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    });

    it("does not close on a click inside the panel (option row)", async () => {
        renderDropup();
        await openPanel();

        const row = screen.getAllByRole("option")[0];
        fireEvent.mouseDown(row);

        expect(screen.getByRole("listbox")).toBeInTheDocument();
    });
});

describe("AgentRuntimeDropup — superseded persisted model migration", () => {
    // The live-catalog overlay refreshes CONCRETE option values, so an agent
    // configured before such a bump holds an id no longer in modelOptions().
    // Without migration `modelLabel()` renders the raw id and no row is marked
    // current — the dropdown silently loses its selection display.
    // reagent P1, PR #2990.
    // getRuntimeConfig reads a nested object under "agent:runtime", not
    // dotted keys — see it in buildRuntimeArgs.ts.
    const metaWith = (model: string) => ({
        "agent:runtime": { model, permissionMode: "default", effort: "high" },
    });

    it("migrates a superseded concrete id to its current family member", async () => {
        render(() => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta: metaWith("claude-fable-5") }) as any}
                providerId="claude"
            />
        ));

        await vi.waitFor(() => expect(patchRuntime).toHaveBeenCalled());
        // A patch, not a whole config: only the model is being migrated.
        const patch = patchRuntime.mock.calls[0][2] as { model: string };
        expect(patch).toEqual({ model: expect.stringMatching(/^claude-fable-5-2$/) });
    });

    it("migrates quietly: no restart of the agent and not remembered as the user's pick (G13)", async () => {
        render(() => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta: metaWith("claude-fable-5") }) as any}
                providerId="claude"
            />
        ));
        await vi.waitFor(() => expect(patchRuntime).toHaveBeenCalled());
        // The fourth argument is getMeta, the fifth the options.
        expect(patchRuntime.mock.calls[0][4]).toEqual({ migration: true });
    });

    it("a migration that fails does not break the menu", async () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        patchRuntime.mockImplementationOnce(() => Promise.reject(new Error("rpc down")));
        render(() => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta: metaWith("claude-fable-5") }) as any}
                providerId="claude"
            />
        ));
        await vi.waitFor(() => expect(warn).toHaveBeenCalled());
        warn.mockRestore();
    });

    it("leaves an alias selection untouched", async () => {
        render(() => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta: metaWith("sonnet") }) as any}
                providerId="claude"
            />
        ));

        // Aliases are never superseded, so nothing should be rewritten.
        await new Promise((r) => setTimeout(r, 20));
        expect(patchRuntime).not.toHaveBeenCalled();
    });

    it("leaves an unrecognised id alone rather than guessing a family", async () => {
        render(() => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta: metaWith("some-other-vendor-model-9") }) as any}
                providerId="claude"
            />
        ));

        await new Promise((r) => setTimeout(r, 20));
        expect(patchRuntime).not.toHaveBeenCalled();
    });

    // A Codex pane stored on a model its account no longer offers (gpt-5.5 on
    // 2026-10-22) moves to the account's default once the account's list is
    // known; before that, nothing is guessed. One test, in this order, because
    // the overlay is module state.
    it("moves a Codex pane off a model its account no longer offers, once the account's list is known", async () => {
        const codexPane = () => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta: metaWith("gpt-5.5") }) as any}
                providerId="codex"
            />
        );
        const first = render(codexPane);
        await new Promise((r) => setTimeout(r, 20));
        expect(patchRuntime).not.toHaveBeenCalled();
        first.unmount();

        replaceProviderModels("codex", [
            { value: "gpt-6-astra", label: "GPT-6-Astra" },
            { value: "gpt-5.6-sol", label: "GPT-5.6-Sol" },
        ]);
        render(codexPane);
        await vi.waitFor(() => expect(patchRuntime).toHaveBeenCalled());
        expect(patchRuntime.mock.calls[0][2]).toEqual({ model: "gpt-6-astra" });
        expect(patchRuntime.mock.calls[0][4]).toEqual({ migration: true });
    });
});

describe("AgentRuntimeDropup — a Codex pane", () => {
    afterEach(() => replaceProviderModels("codex", []));

    it("offers Codex's own modes and the running model's own effort levels", async () => {
        replaceProviderModels("codex", [
            { value: "gpt-6-astra", label: "GPT-6-Astra", efforts: ["low", "medium", "ultra"], defaultEffort: "low" },
        ]);
        const meta = { "agent:runtime": { model: "gpt-6-astra", permissionMode: "bypass", effort: "max" } };
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => ({ meta }) as any} providerId="codex" />);
        // "max" isn't one of this model's levels: it runs at the model's default.
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.textContent).toContain("Full access · GPT-6-Astra · low");
        await openPanel();
        const rows = screen.getAllByRole("option").map((o) => o.textContent ?? "");
        for (const mode of ["Full access", "Workspace write", "Read only"]) {
            expect(rows.some((r) => r.includes(mode)), mode).toBe(true);
        }
        expect(rows.some((r) => r.includes("Bypass"))).toBe(false);
        expect(rows.some((r) => /^ultra/.test(r))).toBe(true);
        expect(rows.some((r) => /^max/.test(r))).toBe(false);
        await userEvent.click(screen.getAllByRole("option").find((o) => /^ultra/.test(o.textContent ?? ""))!);
        expect(patchRuntime.mock.calls.at(-1)?.[2]).toEqual({ effort: "ultra" });
    });
});

describe("AgentRuntimeDropup — a change is a patch, and a failure is visible", () => {
    const rowByName = (name: RegExp) => screen.getAllByRole("option").find((o) => name.test(o.textContent ?? ""))!;

    it("sends only what was changed, so two quick selections cannot undo each other", async () => {
        renderDropup();
        await openPanel();
        await userEvent.click(rowByName(/Opus/i));
        await userEvent.click(rowByName(/^max/i));
        expect(patchRuntime).toHaveBeenCalledTimes(2);
        expect(patchRuntime.mock.calls[0][2]).toEqual({ model: "opus" });
        expect(patchRuntime.mock.calls[1][2]).toEqual({ effort: "max" });
    });

    it("says so on the trigger when a change could not be applied, and clears on the next one that can", async () => {
        patchRuntime.mockRejectedValueOnce(new Error("controller resync refused"));
        renderDropup();
        await openPanel();
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.className).not.toContain("agent-runtime-dropup-trigger--error");

        await userEvent.click(rowByName(/Opus/i));
        await vi.waitFor(() => expect(trigger.className).toContain("agent-runtime-dropup-trigger--error"));
        expect(trigger.title).toContain("controller resync refused");
        expect(trigger.getAttribute("aria-label")).toContain("failed to apply");

        await userEvent.click(rowByName(/Sonnet/i));
        await vi.waitFor(() => expect(trigger.className).not.toContain("agent-runtime-dropup-trigger--error"));
    });
});

describe("AgentRuntimeDropup — says when the agent is not running what is selected", () => {
    // Defaults with no block meta: bypass / sonnet / high, which a persistent
    // agent is spawned with as `--permission-mode default --model sonnet --effort high`.
    const AGREES: ProcessRuntime = {
        running: true,
        restartPending: false,
        model: "sonnet",
        effort: "high",
        permissionMode: "default",
    };
    const INCIDENT: ProcessRuntime = { ...AGREES, model: undefined, effort: undefined };
    const trigger = () => screen.getByRole("button", { name: /Runtime settings/i });
    const state = () => ({
        differs: trigger().className.includes("agent-runtime-dropup-trigger--differs"),
        pending: trigger().className.includes("agent-runtime-dropup-trigger--pending"),
    });

    afterEach(() => vi.useRealTimers());

    it("shows nothing before the server has reported, or when the process agrees", async () => {
        vi.useFakeTimers();
        renderDropup();
        expect(state()).toEqual({ differs: false, pending: false });
        setReport(AGREES);
        await vi.advanceTimersByTimeAsync(5000);
        expect(state()).toEqual({ differs: false, pending: false });
    });

    it("the incident: a process started on the CLI default under a Sonnet/high menu is flagged", async () => {
        vi.useFakeTimers();
        renderDropup();
        setReport(INCIDENT);
        await vi.advanceTimersByTimeAsync(2000);
        expect(state().differs).toBe(true);
        expect(trigger().title).toContain("not running what is selected");
        expect(trigger().title).toContain("the CLI default");
        expect(trigger().getAttribute("aria-label")).toContain("not running this selection");

        fireEvent.click(trigger());
        expect(screen.getByRole("status").textContent).toContain("Model: selected");
        expect(screen.getByRole("status").textContent).toContain("running the CLI default");
    });

    it("waits a moment before saying so: the old process outlives a change by a beat", async () => {
        vi.useFakeTimers();
        renderDropup();
        setReport(INCIDENT);
        await vi.advanceTimersByTimeAsync(400);
        expect(state().differs).toBe(false);
        setReport(AGREES); // replaced before the delay elapsed
        await vi.advanceTimersByTimeAsync(5000);
        expect(state().differs).toBe(false);
    });

    it("a selection that is on its way in is pending, with no restart button", async () => {
        vi.useFakeTimers();
        renderDropup();
        setReport({ ...INCIDENT, restartPending: true });
        await vi.advanceTimersByTimeAsync(10);
        expect(state()).toEqual({ differs: false, pending: true });
        expect(trigger().title).toContain("Applies after the current turn");
        fireEvent.click(trigger());
        expect(screen.getByRole("status").textContent).toContain("Applies after the current turn");
        expect(screen.queryByRole("button", { name: /Restart to apply/i })).toBeNull();
    });

    it("\"Restart to apply\" re-applies the current selection", async () => {
        vi.useFakeTimers();
        renderDropup();
        setReport(INCIDENT);
        await vi.advanceTimersByTimeAsync(2000);
        fireEvent.click(trigger());
        fireEvent.click(screen.getByRole("button", { name: /Restart to apply/i }));
        expect(patchRuntime).toHaveBeenCalledTimes(1);
        expect(patchRuntime.mock.calls[0][2]).toEqual({});
    });

    it("clears once the restarted process reports the right flags", async () => {
        vi.useFakeTimers();
        renderDropup();
        setReport(INCIDENT);
        await vi.advanceTimersByTimeAsync(2000);
        expect(state().differs).toBe(true);
        setReport(AGREES);
        await vi.advanceTimersByTimeAsync(10);
        expect(state().differs).toBe(false);
    });
});

describe("AgentRuntimeDropup — effort only where it applies", () => {
    const withModel = (model: string) => ({
        meta: { "agent:runtime": { model, permissionMode: "default", effort: "high" } },
    });
    const renderWith = (model: string) =>
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => withModel(model) as any} providerId="claude" />);

    it("a model that takes effort shows the effort rows and the effort in the label", async () => {
        renderWith("sonnet");
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.textContent).toMatch(/high/);
        await userEvent.click(trigger);
        expect(screen.getAllByRole("option").some((o) => /^max/i.test(o.textContent ?? ""))).toBe(true);
    });

    it("Haiku does not: the effort rows can't be picked, no effort in the label, and it says why", async () => {
        renderWith("haiku");
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.textContent).not.toMatch(/high/);
        await userEvent.click(trigger);
        const max = screen.getAllByRole("option").find((o) => /^max/i.test(o.textContent ?? ""))!;
        expect(max.getAttribute("aria-disabled")).toBe("true");
        await userEvent.click(max);
        expect(patchRuntime).not.toHaveBeenCalled();
        expect(screen.getByText(/Not applied — Haiku does not use it/)).toBeTruthy();
    });

    it("decides on the model the process RUNS: a definition's own Haiku under a Sonnet selection (Codex P1 on #4152)", async () => {
        const meta = {
            "agent:runtime": { model: "sonnet", permissionMode: "default", effort: "high" },
            "agent:provider_flags": "--model claude-haiku-4-5-20251001",
        };
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => ({ meta }) as any} providerId="claude" />);
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.textContent).not.toMatch(/high/);
        await userEvent.click(trigger);
        expect(screen.getByText(/Not applied — Haiku does not use it/)).toBeTruthy();
    });

    it("a concrete Haiku id is treated the same", async () => {
        renderWith("claude-haiku-4-5-20251001");
        expect(screen.getByRole("button", { name: /Runtime settings/i }).textContent).not.toMatch(/high/);
    });
});

describe("AgentRuntimeDropup — shows what the agent really runs, and a pick holds", () => {
    // A definition that pins Opus (its provider_flags), under a stored Sonnet selection.
    const pinned = {
        meta: {
            "agent:runtime": { model: "sonnet", permissionMode: "default", effort: "high" },
            "agent:provider_flags": "--model opus --effort low",
        },
    };
    const renderPinned = () =>
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => pinned as any} providerId="claude" />);

    it("the label and the selected rows are the definition's model and effort, not the stored selection", async () => {
        renderPinned();
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.textContent).toMatch(/Opus/);
        expect(trigger.textContent).not.toMatch(/Sonnet/);
        expect(trigger.textContent).toMatch(/low/);
        await userEvent.click(trigger);
        const selected = screen.getAllByRole("option").filter((o) => o.getAttribute("aria-selected") === "true");
        const names = selected.map((o) => o.textContent ?? "");
        expect(names.some((n) => /Opus/i.test(n))).toBe(true);
        expect(names.some((n) => /^low/i.test(n))).toBe(true);
        expect(names.some((n) => /Sonnet/i.test(n))).toBe(false);
    });

    it("picking another model sends the pick (patchRuntime then takes the definition's flag out of the pane)", async () => {
        renderPinned();
        await userEvent.click(screen.getByRole("button", { name: /Runtime settings/i }));
        await userEvent.click(screen.getAllByRole("option").find((o) => /Sonnet/i.test(o.textContent ?? ""))!);
        expect(patchRuntime).toHaveBeenCalledTimes(1);
        expect(patchRuntime.mock.calls[0][2]).toEqual({ model: "sonnet" });
    });
});

describe("AgentRuntimeDropup — the mode a definition pins is the mode shown (muxreview P2 on #4161)", () => {
    const meta = {
        "agent:runtime": { model: "sonnet", permissionMode: "bypass", effort: "high" },
        "agent:provider_flags": "--permission-mode plan",
    };
    it("the label and the selected Mode row show Plan, not the stored Bypass", async () => {
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => ({ meta }) as any} providerId="claude" />);
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger.textContent).toMatch(/Plan/);
        expect(trigger.textContent).not.toMatch(/Bypass/);
        await userEvent.click(trigger);
        const selected = screen.getAllByRole("option").filter((o) => o.getAttribute("aria-selected") === "true").map((o) => o.textContent ?? "");
        expect(selected.some((t) => /^Plan/.test(t))).toBe(true);
        expect(selected.some((t) => /^Bypass/.test(t))).toBe(false);
    });
});

describe("AgentRuntimeDropup — the Mode section doesn't promise prompting that doesn't happen", () => {
    const withMeta = (agentMode?: string) => ({ meta: { ...(agentMode ? { agentMode } : {}), "agent:runtime": { model: "sonnet", permissionMode: "default", effort: "high" } } });
    const open = async (agentMode?: string) => {
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => withMeta(agentMode) as any} providerId="claude" />);
        await userEvent.click(screen.getByRole("button", { name: /Runtime settings/i }));
        return screen.getAllByRole("option").map((o) => o.textContent ?? "");
    };

    it("a persistent agent: Default says its asks are allowed automatically; Plan says it does NOT stop edits", async () => {
        const rows = await open("host");
        const text = rows.join(" | ");
        expect(text).not.toMatch(/prompt all/i);
        expect(text).not.toMatch(/AI classifier/i);
        expect(text).not.toMatch(/read-only/i);
        expect(rows.find((r) => /^Default/.test(r))).toMatch(/auto-approved/);
        expect(rows.find((r) => /^Plan/.test(r))).toMatch(/does NOT stop edits/);
        expect(rows.find((r) => /^Bypass/.test(r))).toContain("no prompts");
    });

    it("keeps the full explanation as the row's tooltip", async () => {
        await open("host");
        const plan = screen.getAllByRole("option").find((o) => /^Plan/.test(o.textContent ?? ""))!;
        expect(plan.getAttribute("data-hover-tip")).toMatch(/plan is approved automatically/);
        expect(plan.querySelector(".agent-runtime-dropup-text .agent-runtime-dropup-description")?.textContent).toMatch(/does NOT stop edits/);
    });

    it("a container agent is offered only what its turns run, says why, and shows a saved Default as Bypass", async () => {
        const rows = await open("container");
        expect(rows.filter((r) => /^(Bypass|Auto|Accept|Plan|Default)/.test(r))).toHaveLength(2);
        expect(rows.find((r) => /^Plan/.test(r))).toContain("read-only");
        expect(document.body.textContent).toContain("A container agent runs in Bypass or Plan only");
        const selected = screen.getAllByRole("option").filter((o) => o.getAttribute("aria-selected") === "true");
        expect(selected.some((o) => /^Bypass/.test(o.textContent ?? ""))).toBe(true);
        expect(screen.getByRole("button", { name: /Runtime settings/i }).textContent).toMatch(/^Bypass/);
    });

});

describe("AgentRuntimeDropup — says what the CLI resolved the model to", () => {
    const AGREES: ProcessRuntime = { running: true, restartPending: false, model: "sonnet", effort: "high", permissionMode: "default" };
    const renderWith = (lastReplyModel: string | null | undefined) =>
        render(() => (
            <AgentRuntimeDropup blockId="block-1" blockAtom={() => undefined} providerId="claude" lastReplyModel={lastReplyModel} />
        ));
    const trigger = () => screen.getByRole("button", { name: /Runtime settings/i });
    const notes = () => Array.from(document.querySelectorAll(".agent-runtime-dropup-note")).map((n) => n.textContent ?? "");

    it("shows nothing before there has been a reply", async () => {
        renderWith(null);
        setReport(AGREES);
        await openPanel();
        expect(notes().filter((t) => t.startsWith("Last reply") || t.includes("Last reply"))).toEqual([]);
    });

    it("shows the resolved id without a warning when it matches the selection", async () => {
        renderWith("claude-sonnet-5-5");
        setReport({ ...AGREES, observedModel: "claude-sonnet-5-5" });
        await openPanel();
        const n = notes().find((t) => t.includes("Last reply"));
        expect(n).toBe("Last reply used claude-sonnet-5-5");
    });

    it("warns when the reply came from another family although the process was spawned with the selection", async () => {
        renderWith("claude-opus-5-5");
        setReport({ ...AGREES, observedModel: "claude-opus-5-5" });
        await openPanel();
        const n = notes().find((t) => t.includes("Last reply"))!;
        expect(n).toContain("⚠");
        expect(n).toContain("claude-opus-5-5");
    });

    it("uses what the CLI itself reported when there is no current reply (none yet, or the model was switched since)", async () => {
        renderWith(null);
        setReport({ ...AGREES, effectiveModel: "claude-sonnet-5-5", effectiveEffort: "high" });
        await openPanel();
        const n = notes().find((t) => t.includes("Running"))!;
        expect(n).toBe("Running claude-sonnet-5-5 · effort high");
        expect(notes().some((t) => t.includes("Last reply"))).toBe(false);
    });

    it("believes the reply over the CLI's report: a reply from another model than the one it reports is what answered", async () => {
        renderWith("claude-fable-5-2");
        setReport({ ...AGREES, effectiveModel: "claude-sonnet-5-5", observedModel: "claude-fable-5-2" });
        await openPanel();
        const n = notes().find((t) => t.includes("Last reply"))!;
        expect(n).toContain("⚠");
        expect(n).toContain("claude-fable-5-2");
        expect(n).toContain("the CLI reports claude-sonnet-5-5");
    });

    it("the trigger shows the model the last reply came from, and what was asked, when they differ", () => {
        renderWith("claude-fable-5-2");
        setReport({ ...AGREES, observedModel: "claude-fable-5-2" });
        expect(trigger().textContent).toContain("Fable 5.2 (asked");
        expect(trigger().textContent).toContain("⚠");
        expect(trigger().getAttribute("title")).toContain("claude-fable-5-2");
    });

    it("the trigger does not hold a reply from before a switch against the new selection (srv confirms none yet)", async () => {
        renderWith("claude-fable-5-2");
        setReport(AGREES);
        expect(trigger().textContent).not.toContain("asked");
        expect(trigger().textContent).not.toContain("⚠");
        await openPanel();
        expect(notes().some((t) => t.includes("Last reply"))).toBe(false);
    });

    it("the trigger shows the selection when the reply agrees, and before a reply", () => {
        const { unmount } = renderWith("claude-sonnet-5-5");
        setReport({ ...AGREES, observedModel: "claude-sonnet-5-5" });
        expect(trigger().textContent).not.toContain("asked");
        unmount();
        renderWith(null);
        expect(trigger().textContent).not.toContain("asked");
    });

    it("warns when the CLI reports a different model than the one selected", async () => {
        renderWith(null);
        setReport({ ...AGREES, effectiveModel: "claude-opus-5-5", effectiveEffort: "medium" });
        await openPanel();
        const n = notes().find((t) => t.includes("Running"))!;
        expect(n).toContain("⚠");
        expect(n).toContain("not sonnet");
        expect(n).toContain("not effort high");
    });

    it("does not warn while the process itself is not what is selected (the drift banner says that)", async () => {
        renderWith("claude-opus-5-5");
        setReport({ ...AGREES, model: undefined, effort: undefined, observedModel: "claude-opus-5-5" });
        await openPanel();
        const n = notes().find((t) => t.includes("Last reply"))!;
        expect(n).not.toContain("⚠");
    });
});

describe("AgentRuntimeDropup — a pick doesn't resize the panel (SPEC_REMOTES_INTO_CONNECTORS_2026_10_08.md §6)", () => {
    const [model, setModel] = createSignal("sonnet");
    const block = () => ({ meta: { "agent:runtime": { model: model(), permissionMode: "default", effort: "high" } } }) as unknown as Block;
    const renderLive = () => render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={block} providerId="claude" />);
    // Everything that takes a line in the panel, in order.
    const lines = () =>
        Array.from(document.querySelectorAll(".agent-runtime-dropup-panel [role=listbox] > *")).map((el) => el.className.split(" ")[0]);

    beforeEach(() => setModel("sonnet"));

    it("keeps the same lines when the model becomes Haiku and back", async () => {
        renderLive();
        await openPanel();
        const before = lines();
        const effortRows = () => Array.from(document.querySelectorAll(".agent-runtime-dropup-row")).filter((r) => /^(low|medium|high|xhigh|max)$/.test(r.textContent ?? ""));
        expect(effortRows().map((r) => r.textContent)).toEqual(["low", "medium", "high", "xhigh", "max"]);
        setModel("haiku");
        expect(effortRows().every((r) => r.getAttribute("aria-disabled") === "true")).toBe(true);
        expect(lines()).toEqual(before);
        setModel("opus");
        expect(lines()).toEqual(before);
    });

    it("keeps the effort rows out of the keyboard's reach while they don't apply", async () => {
        setModel("haiku");
        renderLive();
        await openPanel();
        // All the way round, twice: never onto an effort row.
        for (let i = 0; i < 40; i++) {
            fireEvent.keyDown(document, { key: "ArrowDown" });
            const active = document.querySelector(".agent-runtime-dropup-row.active")!;
            expect(active.classList.contains("is-disabled")).toBe(false);
        }
    });

    it("has the status line and the running-model line before anything is known", async () => {
        renderLive();
        await openPanel();
        expect(screen.getByRole("status").textContent).toContain("Changes apply on the next turn.");
        const note = document.querySelector(".agent-runtime-dropup-note")!;
        expect(note.classList.contains("is-placeholder")).toBe(true);
        expect(note.textContent).toContain("shown after the first reply");
    });

    it("keeps the restart button's place, hidden and out of reach, while it isn't needed", async () => {
        renderLive();
        await openPanel();
        expect(screen.queryByRole("button", { name: /Restart to apply/i })).toBeNull();
        const btn = document.querySelector(".agent-runtime-dropup-drift-btn") as HTMLButtonElement;
        expect(btn.classList.contains("is-hidden")).toBe(true);
        expect(btn.tabIndex).toBe(-1);
        expect(btn.disabled).toBe(true);
    });

    it("holds the trigger's width while the panel is open, and lets go on close", async () => {
        // The trigger's laid-out width, as the strip gives it.
        const sheet = document.createElement("style");
        sheet.textContent = ".agent-runtime-dropup-trigger { width: 123.5px; }";
        document.head.appendChild(sheet);
        try {
            renderLive();
            const trigger = screen.getByRole("button", { name: /Runtime settings/i });
            expect(trigger.style.width).toBe("");
            await openPanel();
            expect(trigger.style.width).toBe("123.5px");
            setModel("haiku");
            expect(trigger.style.width).toBe("123.5px");
            await userEvent.click(screen.getByRole("button", { name: "Close" }));
            expect(trigger.style.width).toBe("");
        } finally {
            sheet.remove();
        }
    });
});

describe("AgentRuntimeDropup — a CLI AgentMux gives no model", () => {
    const gemini = (meta: Record<string, unknown>, lastReplyModel?: string) =>
        render(() => (
            <AgentRuntimeDropup
                blockId="block-1"
                blockAtom={() => ({ meta }) as unknown as Block}
                providerId="gemini"
                lastReplyModel={lastReplyModel}
            />
        ));
    const trigger = () => screen.getByRole("button", { name: /Runtime settings/i });
    const placeholder = { "agent:runtime": { model: "sonnet" } };

    it("names no Claude model, from the pane's placeholder or a list", async () => {
        gemini(placeholder);
        expect(trigger().textContent).toContain("CLI default");
        expect(trigger().textContent).not.toContain("Sonnet");
        await openPanel();
        expect(screen.queryByRole("option", { name: /Sonnet|Opus|Haiku/ })).toBeNull();
        expect(screen.getByText("Gemini CLI chooses its own model")).toBeTruthy();
    });

    it("names the model its last reply came from, once there is one", () => {
        gemini(placeholder, "gemini-2.5-pro");
        expect(trigger().textContent).toContain("gemini-2.5-pro");
        expect(trigger().textContent).not.toContain("asked");
    });

    it("names the model its definition asks for", () => {
        gemini({ ...placeholder, "agent:provider_flags": "--model gemini-2.5-flash" });
        expect(trigger().textContent).toContain("gemini-2.5-flash");
    });
});
