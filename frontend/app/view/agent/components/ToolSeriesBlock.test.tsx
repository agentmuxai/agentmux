// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// The line for a series of Browser calls: what it says, that it follows the latest call, what it shows for a
// failure or a wait, the click that opens it and the list a focus shows.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HiddenRunNode, ToolSeries, ToolSeriesStep } from "../../../agent-model/types";
import { HiddenRunBlock } from "./HiddenRunBlock";

const step = (id: string, label: string, over: Partial<ToolSeriesStep> = {}): ToolSeriesStep => ({
    id,
    label,
    status: "success",
    waiting: false,
    ...over,
});

const run = (series: Partial<ToolSeries> = {}, over: Partial<HiddenRunNode> = {}): HiddenRunNode => ({
    type: "hidden_run",
    id: "hidden-run:a",
    counts: [{ kind: "tool", count: 3 }],
    failed: 0,
    open: false,
    hiddenIds: ["a", "b", "c"],
    series: {
        site: "github.com",
        attention: null,
        steps: [step("a", "open · https://github.com"), step("b", "snapshot"), step("c", "click · e12")],
        ...series,
    },
    ...over,
});

afterEach(cleanup);

describe("the Browser series line", () => {
    it("names the site, the step count and the latest step with its state", () => {
        const { container } = render(() => <HiddenRunBlock node={run()} onToggle={() => {}} />);
        const line = container.querySelector(".tool-series-line")!;
        expect(line.textContent).toContain("Browser");
        expect(container.querySelector(".tool-series-site")?.textContent).toBe("github.com");
        expect(container.querySelector(".tool-series-count")?.textContent).toBe("3 steps");
        expect(container.querySelector(".tool-series-latest")?.textContent).toBe("click · e12 · done");
        // A Browser series leads with its own icon and carries no repeat-group status glyph.
        expect(container.querySelector(".tool-series-status")).toBeNull();
        expect(line.getAttribute("aria-label")).toBe("Browser, github.com, 3 steps, click · e12 · done");
    });

    it("follows the latest step as the series runs", () => {
        const [node, setNode] = createSignal(run({ steps: [step("a", "open"), step("b", "click · e5", { status: "running" })] }));
        const { container } = render(() => <HiddenRunBlock node={node()} onToggle={() => {}} />);
        const latest = () => container.querySelector(".tool-series-latest")!;
        expect(latest().textContent).toBe("click · e5 · running…");
        expect(latest().classList.contains("tool-series-latest--running")).toBe(true);
        expect(container.querySelector(".tool-series-count")?.textContent).toBe("2 steps");

        setNode(run({ steps: [step("a", "open"), step("b", "click · e5"), step("c", "wait", { status: "running" })] }));
        expect(latest().textContent).toBe("wait · running…");
        expect(container.querySelector(".tool-series-count")?.textContent).toBe("3 steps");

        setNode(run({ steps: [step("a", "open"), step("b", "click · e5"), step("c", "wait")] }));
        expect(latest().textContent).toBe("wait · done");
    });

    it("shows a failed step on the line itself, with the count", () => {
        const steps = [step("a", "open", { status: "failed" }), step("b", "snapshot"), step("c", "click · e1")];
        const { container } = render(() => <HiddenRunBlock node={run({ steps, attention: "failed" })} onToggle={() => {}} />);
        expect(container.querySelector(".tool-series")?.classList.contains("tool-series--failed")).toBe(true);
        expect(container.querySelector(".tool-series-failed")?.textContent).toBe("1 failed");
    });

    it("shows a step waiting on the person in the line's own words and colour", () => {
        const steps = [step("a", "open"), step("b", "click · e1", { waiting: true })];
        const { container } = render(() => <HiddenRunBlock node={run({ steps, attention: "waiting" })} onToggle={() => {}} />);
        expect(container.querySelector(".tool-series")?.classList.contains("tool-series--waiting")).toBe(true);
        const latest = container.querySelector(".tool-series-latest")!;
        expect(latest.textContent).toBe("click · e1 · waiting for you");
        expect(latest.classList.contains("tool-series-latest--waiting")).toBe(true);
    });

    it("opens on a click and reports its state to assistive tech", () => {
        const onToggle = vi.fn();
        const { container } = render(() => <HiddenRunBlock node={run({}, { open: true })} onToggle={onToggle} />);
        const button = container.querySelector("button")!;
        expect(button.getAttribute("aria-expanded")).toBe("true");
        fireEvent.click(button);
        expect(onToggle).toHaveBeenCalledTimes(1);
    });

    it("lists every step in order, with its state, when the line is focused", () => {
        const steps = [step("a", "open"), step("b", "snapshot", { status: "failed" }), step("c", "click · e1", { status: "running" })];
        const { container } = render(() => <HiddenRunBlock node={run({ steps })} onToggle={() => {}} />);
        expect(document.querySelector(".tool-series-steps")).toBeNull();
        fireEvent.focus(container.querySelector("button")!);
        const items = [...document.querySelectorAll(".tool-series-step")].map((li) => li.textContent);
        expect(items).toEqual(["1opendone", "2snapshotfailed", "3click · e1running…"]);
        fireEvent.blur(container.querySelector("button")!);
        expect(document.querySelector(".tool-series-steps")).toBeNull();
    });

    it("leaves a run of hidden rows as it was", () => {
        const hidden: HiddenRunNode = {
            type: "hidden_run",
            id: "hidden-run:t",
            counts: [{ kind: "tool", count: 2 }],
            failed: 0,
            open: false,
            hiddenIds: ["t", "u"],
        };
        const { container } = render(() => <HiddenRunBlock node={hidden} onToggle={() => {}} />);
        expect(container.textContent).toContain("2 tool calls hidden");
        expect(container.querySelector(".tool-series")).toBeNull();
    });
});

const rstep = (id: string, over: Partial<ToolSeriesStep> = {}): ToolSeriesStep => ({
    id,
    label: "",
    status: "success",
    waiting: false,
    ...over,
});

const repeatRun = (steps: ToolSeriesStep[] = [rstep("a"), rstep("b"), rstep("c")], over: Partial<HiddenRunNode> = {}): HiddenRunNode => ({
    type: "hidden_run",
    id: "hidden-run:t",
    counts: [{ kind: "tool", count: steps.length }],
    failed: steps.filter((s) => s.status === "failed").length,
    open: false,
    hiddenIds: steps.map((s) => s.id),
    series: {
        site: null,
        header: { icon: "🛠️", label: "agentmux · Tasks", detail: "enqueue", detailIsPath: false, range: null },
        attention: steps.some((s) => s.status === "failed") ? "failed" : null,
        steps,
    },
    ...over,
});

describe("a repeat group's line", () => {
    it("shows the repeated call's own header, its number and the state of the group", () => {
        const { container } = render(() => <HiddenRunBlock node={repeatRun()} onToggle={() => {}} />);
        const line = container.querySelector(".tool-series-line")!;
        expect(container.querySelector(".tool-series--repeat")).not.toBeNull();
        expect(container.querySelector(".tool-series-name")?.textContent).toBe("agentmux · Tasks");
        expect(container.querySelector(".tool-series-target")?.textContent).toBe("enqueue");
        expect(container.querySelector(".tool-series-count")?.textContent).toBe("3");
        expect(container.querySelector(".tool-series-latest")?.textContent).toBe("done");
        expect(line.getAttribute("aria-label")).toBe("agentmux · Tasks, enqueue, 3 calls, done");
    });

    it("bumps its number live when a matching row arrives while it is collapsed", () => {
        const [node, setNode] = createSignal(repeatRun([rstep("a"), rstep("b")]));
        const { container } = render(() => <HiddenRunBlock node={node()} onToggle={() => {}} />);
        const count = () => container.querySelector(".tool-series-count")?.textContent;
        expect(count()).toBe("2");
        setNode(repeatRun([rstep("a"), rstep("b"), rstep("c")]));
        expect(count()).toBe("3");
        expect(container.querySelector("button")!.getAttribute("aria-label")).toContain("3 calls");
    });

    it("shows a failed call on the line, and marks which step failed in the list", () => {
        const steps = [rstep("a"), rstep("b", { status: "failed" }), rstep("c")];
        const { container } = render(() => <HiddenRunBlock node={repeatRun(steps)} onToggle={() => {}} />);
        expect(container.querySelector(".tool-series")?.classList.contains("tool-series--failed")).toBe(true);
        expect(container.querySelector(".tool-series-failed")?.textContent).toBe("1 failed");
        // The status glyph takes the error colour; the tool's emoji icon cannot.
        const status = container.querySelector(".tool-series-status")!;
        expect(status.textContent).toBe("✗");
        expect(status.classList.contains("tool-series-status--failed")).toBe(true);
        // The count already says the group failed; the line does not say it twice.
        expect(container.querySelector(".tool-series-latest")).toBeNull();
        expect(container.querySelector("button")!.getAttribute("aria-label")).toContain("1 failed");
        fireEvent.focus(container.querySelector("button")!);
        const items = [...document.querySelectorAll(".tool-series-step")].map((li) => ({
            state: li.querySelector(".tool-series-step-state")?.textContent,
            failed: li.classList.contains("tool-series-step--failed"),
        }));
        expect(items).toEqual([
            { state: "done", failed: false },
            { state: "failed", failed: true },
            { state: "done", failed: false },
        ]);
        // The calls read the same, so the list says their state rather than repeating the header.
        expect([...document.querySelectorAll(".tool-series-step-label")].map((el) => el.textContent)).toEqual(["", "", ""]);
    });

    it("shows no status glyph on a done group, and one for each state that is not done", () => {
        const done = render(() => <HiddenRunBlock node={repeatRun()} onToggle={() => {}} />);
        expect(done.container.querySelector(".tool-series-status")).toBeNull();
        cleanup();
        const cases: [Partial<ToolSeriesStep>, string, string][] = [
            [{ status: "running" }, "▸", "tool-series-status--running"],
            [{ status: "denied" }, "⊘", "tool-series-status--denied"],
            [{ status: "canceled" }, "⏹", "tool-series-status--canceled"],
        ];
        for (const [over, glyph, cls] of cases) {
            const { container } = render(() => (
                <HiddenRunBlock node={repeatRun([rstep("a", over), rstep("b")])} onToggle={() => {}} />
            ));
            const status = container.querySelector(".tool-series-status")!;
            expect(status.textContent).toBe(glyph);
            expect(status.classList.contains(cls)).toBe(true);
            cleanup();
        }
    });

    it("says the group is running while any call runs, and still shows a failure", () => {
        const steps = [rstep("a"), rstep("b", { status: "running" }), rstep("c", { status: "failed" })];
        const { container } = render(() => <HiddenRunBlock node={repeatRun(steps)} onToggle={() => {}} />);
        const latest = container.querySelector(".tool-series-latest")!;
        expect(latest.textContent).toBe("running…");
        expect(latest.classList.contains("tool-series-latest--running")).toBe(true);
        expect(container.querySelector(".tool-series-failed")?.textContent).toBe("1 failed");
    });

    it("reads a refused call as denied, not done", () => {
        const steps = [rstep("a", { status: "denied" }), rstep("b", { status: "denied" })];
        const { container } = render(() => <HiddenRunBlock node={repeatRun(steps)} onToggle={() => {}} />);
        const latest = container.querySelector(".tool-series-latest")!;
        expect(latest.textContent).toBe("denied");
        expect(latest.classList.contains("tool-series-latest--denied")).toBe(true);
        const label = container.querySelector("button")!.getAttribute("aria-label")!;
        expect(label).toContain("denied");
        expect(label).not.toContain("done");
    });

    it("reads an interrupted call as stopped, and a mixed group by what did not complete", () => {
        const stopped = render(() => (
            <HiddenRunBlock node={repeatRun([rstep("a", { status: "canceled" }), rstep("b")])} onToggle={() => {}} />
        ));
        expect(stopped.container.querySelector(".tool-series-latest")?.textContent).toBe("stopped");
        cleanup();
        const mixed = render(() => (
            <HiddenRunBlock node={repeatRun([rstep("a"), rstep("b", { status: "denied" })])} onToggle={() => {}} />
        ));
        expect(mixed.container.querySelector(".tool-series-latest")?.textContent).toBe("denied");
        expect(mixed.container.querySelector(".tool-series-latest")?.classList.contains("tool-series-latest--success")).toBe(false);
    });

    it("opens on a click and reports its state to assistive tech", () => {
        const onToggle = vi.fn();
        const { container } = render(() => <HiddenRunBlock node={repeatRun([rstep("a"), rstep("b")], { open: true })} onToggle={onToggle} />);
        const button = container.querySelector("button")!;
        expect(button.getAttribute("aria-expanded")).toBe("true");
        fireEvent.click(button);
        expect(onToggle).toHaveBeenCalledTimes(1);
    });
});
