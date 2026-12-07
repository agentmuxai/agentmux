// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * ToolBlock — panel-mode render tests.
 *
 * Post-SPEC_TOOL_HOVER_CONSOLIDATION_2026_05_28: hover is no longer a
 * trigger for expansion. Tests assert the two surviving render modes
 * (`--flow` when pinned or auto-expanded, `--hidden` otherwise) and the
 * negative case that `mouseenter` does not flip the panel open. The
 * older hover-anchor overlay variants (`--overlay-above/below`) were
 * removed alongside the hover trigger.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ToolLogChunk, ToolNode } from "../../../agent-model/types";
import { ToolBlock } from "./ToolBlock";
import { BODY_LINGER_MS } from "./body-mount";
import { AgentDormancyProvider } from "../agent-dormancy";
import { ToolResultLoaderProvider } from "../tool-result-loader";

afterEach(() => {
    cleanup();
});

const baseTool: ToolNode = {
    type: "tool",
    id: "tc-1",
    tool: "Bash",
    params: { command: "ls" },
    status: "success",
    collapsed: true,
    summary: "Bash ls",
};

describe("ToolBlock — panel mode", () => {
    it("collapsed (default success) → panel has `--hidden` class", () => {
        const { container } = render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} />);
        const panel = container.querySelector(".agent-tool-panel");
        expect(panel).not.toBeNull();
        expect(panel!.classList.contains("agent-tool-panel--hidden")).toBe(true);
        expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(false);
    });

    it("pinned → panel is in-flow (`--flow`)", () => {
        const { container } = render(() => <ToolBlock node={baseTool} pinned={true} onTogglePin={() => {}} />);
        const panel = container.querySelector(".agent-tool-panel");
        expect(panel).not.toBeNull();
        expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(true);
        expect(panel!.classList.contains("agent-tool-panel--hidden")).toBe(false);
    });

    it("running (auto-expanded) → panel is in-flow (`--flow`)", () => {
        const running: ToolNode = { ...baseTool, status: "running" };
        const { container } = render(() => <ToolBlock node={running} pinned={false} onTogglePin={() => {}} />);
        const panel = container.querySelector(".agent-tool-panel");
        expect(panel).not.toBeNull();
        expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(true);
    });

    it("pending_approval (auto-expanded) → panel is in-flow", () => {
        const pending: ToolNode = { ...baseTool, status: "pending_approval" };
        const { container } = render(() => <ToolBlock node={pending} pinned={false} onTogglePin={() => {}} />);
        const panel = container.querySelector(".agent-tool-panel");
        expect(panel).not.toBeNull();
        expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(true);
    });

    it("heldOpen (completed, held after live completion) → panel is in-flow", () => {
        // The scroll-driven post-completion hold: a completed tool held open
        // renders expanded until its row scrolls off the top.
        const { container } = render(() => (
            <ToolBlock node={baseTool} pinned={false} heldOpen={true} onTogglePin={() => {}} />
        ));
        const panel = container.querySelector(".agent-tool-panel");
        expect(panel).not.toBeNull();
        expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(true);
        expect(panel!.classList.contains("agent-tool-panel--hidden")).toBe(false);
    });

    it("heldOpen + failed → panel is in-flow, same as a held-open success", () => {
        // A `failed` tool is an agent-caused error, not a user dismissal — it
        // should hold open exactly like `success` until scrolled off, per
        // ANALYSIS_TOOL_BLOCK_SCROLL_DRIVEN_COLLAPSE_2026_06_16.md's own
        // recommendation. Previously this rendered `--hidden` immediately.
        const failed: ToolNode = { ...baseTool, status: "failed" };
        const { container } = render(() => (
            <ToolBlock node={failed} pinned={false} heldOpen={true} onTogglePin={() => {}} />
        ));
        const panel = container.querySelector(".agent-tool-panel");
        expect(panel).not.toBeNull();
        expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(true);
        expect(panel!.classList.contains("agent-tool-panel--hidden")).toBe(false);
    });

    it.each(["denied", "canceled"] as const)(
        "heldOpen + %s → panel stays hidden (user-dismissed, collapses immediately)",
        (status) => {
            const node: ToolNode = { ...baseTool, status };
            const { container } = render(() => (
                <ToolBlock node={node} pinned={false} heldOpen={true} onTogglePin={() => {}} />
            ));
            const panel = container.querySelector(".agent-tool-panel");
            expect(panel).not.toBeNull();
            expect(panel!.classList.contains("agent-tool-panel--hidden")).toBe(true);
            expect(panel!.classList.contains("agent-tool-panel--flow")).toBe(false);
        }
    );

    it("calls onHoldOpen once when a running tool completes (active→inactive)", () => {
        const onHoldOpen = vi.fn();
        const [node, setNode] = createSignal<ToolNode>({ ...baseTool, status: "running" });
        render(() => <ToolBlock node={node()} pinned={false} onTogglePin={() => {}} onHoldOpen={onHoldOpen} />);
        expect(onHoldOpen).not.toHaveBeenCalled(); // still running
        setNode({ ...baseTool, status: "success" }); // completes live
        expect(onHoldOpen).toHaveBeenCalledTimes(1);
    });

    it("does NOT call onHoldOpen for an already-completed tool on mount (loaded history)", () => {
        const onHoldOpen = vi.fn();
        render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} onHoldOpen={onHoldOpen} />);
        expect(onHoldOpen).not.toHaveBeenCalled();
    });

    // A Read is a few ms: its call and result can land in one stream flush, so
    // the row is first drawn already finished and never shows a transition.
    describe("a tool that finishes before its row is first drawn", () => {
        it("is held open when its call was stamped moments ago (a live completion)", () => {
            const onHoldOpen = vi.fn();
            render(() => (
                <ToolBlock
                    node={{ ...baseTool, timestamp: Date.now() - 40 }}
                    pinned={false}
                    onTogglePin={() => {}}
                    onHoldOpen={onHoldOpen}
                />
            ));
            expect(onHoldOpen).toHaveBeenCalledTimes(1);
        });

        it("is not held when it was stamped long ago, or not at all (loaded history)", () => {
            const onHoldOpen = vi.fn();
            render(() => (
                <ToolBlock
                    node={{ ...baseTool, timestamp: Date.now() - 60_000 }}
                    pinned={false}
                    onTogglePin={() => {}}
                    onHoldOpen={onHoldOpen}
                />
            ));
            render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} onHoldOpen={onHoldOpen} />);
            expect(onHoldOpen).not.toHaveBeenCalled();
        });

        it("is not held when the user denied or canceled it", () => {
            const onHoldOpen = vi.fn();
            for (const status of ["denied", "canceled"] as const) {
                render(() => (
                    <ToolBlock
                        node={{ ...baseTool, status, timestamp: Date.now() }}
                        pinned={false}
                        onTogglePin={() => {}}
                        onHoldOpen={onHoldOpen}
                    />
                ));
            }
            expect(onHoldOpen).not.toHaveBeenCalled();
        });

        it("holds a node that arrives in a reused slot, finished and fresh", () => {
            const onHoldOpen = vi.fn();
            const [node, setNode] = createSignal<ToolNode>({ ...baseTool, id: "old", timestamp: Date.now() - 60_000 });
            render(() => <ToolBlock node={node()} pinned={false} onTogglePin={() => {}} onHoldOpen={onHoldOpen} />);
            expect(onHoldOpen).not.toHaveBeenCalled();
            setNode({ ...baseTool, id: "new", timestamp: Date.now() - 10 });
            expect(onHoldOpen).toHaveBeenCalledTimes(1);
        });
    });

    describe("a Read's line range", () => {
        const read = (over: Partial<ToolNode>): ToolNode => ({
            ...baseTool,
            tool: "Read",
            toolName: "Read",
            params: { file_path: "src/a.ts" },
            ...over,
        });

        it("shows in the header while the read runs, from offset and limit", () => {
            const { container } = render(() => (
                <ToolBlock
                    node={read({ status: "running", params: { file_path: "src/a.ts", offset: 120, limit: 60 } })}
                    pinned={false}
                    onTogglePin={() => {}}
                />
            ));
            expect(container.querySelector(".agent-tool-range")?.textContent).toBe("120:179");
            // Before the path, in one text run: Read 120:179 src/a.ts.
            expect(container.querySelector(".agent-tool-name")?.textContent).toBe("📖 Read 120:179 src/a.ts");
        });

        it("shows the actual range, and the file's length, once the result is in", () => {
            const { container } = render(() => (
                <ToolBlock
                    node={read({
                        params: { file_path: "src/a.ts", offset: 120, limit: 500 },
                        result: {
                            content: "   120\tx",
                            range: { startLine: 120, numLines: 24, totalLines: 143 },
                        } as unknown as ToolNode["result"],
                    })}
                    pinned={true}
                    onTogglePin={() => {}}
                />
            ));
            expect(container.querySelector(".agent-tool-range")?.textContent).toBe("120:143");
            expect(container.querySelector(".agent-tool-read-range")?.textContent).toBe("lines 120–143 of 143");
        });

        it("has no chip for a whole-file read with no result yet, or for another tool", () => {
            const { container } = render(() => (
                <ToolBlock node={read({ status: "running" })} pinned={false} onTogglePin={() => {}} />
            ));
            expect(container.querySelector(".agent-tool-range")).toBeNull();
            const other = render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} />);
            expect(other.container.querySelector(".agent-tool-range")).toBeNull();
        });
    });

    // ── Hover is not a trigger ────────────────────────────────────────
    // Asserts the core invariant of SPEC_TOOL_HOVER_CONSOLIDATION_2026_05_28:
    // hovering a completed tool row produces zero visible state change.
    // No expansion, no overlay class, no inline max-height.
    it("mouseenter on a completed tool does NOT expand the panel", () => {
        vi.useFakeTimers();
        try {
            const { container } = render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} />);
            const root = container.querySelector(".agent-tool-block") as HTMLElement;
            fireEvent.mouseEnter(root);
            // Wait well past the old 150ms hover-enter delay so we
            // catch a regression where the hover timer creeps back in.
            vi.advanceTimersByTime(1000);
            const panel = container.querySelector(".agent-tool-panel") as HTMLElement;
            expect(panel.classList.contains("agent-tool-panel--hidden")).toBe(true);
            expect(panel.classList.contains("agent-tool-panel--flow")).toBe(false);
            expect(panel.style.maxHeight).toBe("");
        } finally {
            vi.useRealTimers();
        }
    });

    it("mouseenter on a running tool keeps the panel in flow (no change)", () => {
        // Auto-expand keeps the panel open for running tools regardless
        // of hover state. Verifying the in-flow render survives the
        // mouseenter event guards against an over-zealous hover-trigger
        // removal that would also drop the auto-expand path.
        const running: ToolNode = { ...baseTool, status: "running" };
        const { container } = render(() => <ToolBlock node={running} pinned={false} onTogglePin={() => {}} />);
        const root = container.querySelector(".agent-tool-block") as HTMLElement;
        fireEvent.mouseEnter(root);
        const panel = container.querySelector(".agent-tool-panel") as HTMLElement;
        expect(panel.classList.contains("agent-tool-panel--flow")).toBe(true);
    });

    it("pinned panel has no inline `max-height`", () => {
        const { container } = render(() => <ToolBlock node={baseTool} pinned={true} onTogglePin={() => {}} />);
        const panel = container.querySelector(".agent-tool-panel") as HTMLElement;
        expect(panel.style.maxHeight).toBe("");
    });

    // ── Command tooltip — narrower than the removed hover-to-peek system:
    // static text only (the bare command), no expansion. The whole overlay —
    // command line and time/estimate lines — shows regardless of expand
    // state. See ToolBlock.tsx's header comment and
    // SPEC_AGENT_PANE_HOVER_CLOSE_FOCUS_REFINEMENTS_2026_09_23.md §1.
    describe("command tooltip", () => {
        // The peek overlay is Portal-rendered at document.body (PeekOverlay.tsx
        // — escapes each virtualized row's own CSS stacking context, see that
        // file's doc comment), so it lives in `document.body`, not `container`.
        // A real 50ms enter-delay gates its DOM presence (the same enter delay
        // as every hover-to-peek surface), so these
        // tests use fake timers and advance past it. Fires on `.agent-tool-summary`
        // (the tool call's whole line, not the narrower name span), and not on
        // its expanded output:
        // SPEC_AGENT_PANE_TOOL_PEEK_ON_LINE_AND_MD_OPEN_IN_EDITOR_2026_10_11.md §1.
        const hoverToolName = (container: HTMLElement) => {
            const row = container.querySelector(".agent-tool-summary") as HTMLElement;
            fireEvent.mouseEnter(row);
            vi.advanceTimersByTime(100);
        };

        it("expanded: hovering the output shows no peek, so it can be read and selected", () => {
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={baseTool} pinned={true} onTogglePin={() => {}} />);
                fireEvent.mouseEnter(container.querySelector(".agent-tool-block")!);
                fireEvent.mouseEnter(container.querySelector(".agent-tool-panel")!);
                vi.advanceTimersByTime(100);
                expect(document.body.querySelector(".agent-node-peek-overlay")).toBeNull();
                // The line itself still peeks, expanded or not.
                hoverToolName(container);
                expect(document.body.querySelector(".agent-node-peek-overlay")).not.toBeNull();
                // Moving down into the output closes it.
                fireEvent.mouseLeave(container.querySelector(".agent-tool-summary")!);
                vi.advanceTimersByTime(500);
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")).toBeNull();
            } finally {
                vi.useRealTimers();
            }
        });

        it("collapsed: hovering the name shows the bare command, not the decorated summary", () => {
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} />);
                expect(container.querySelector(".agent-tool-name-peek-anchor")).not.toBeNull();
                hoverToolName(container);
                const tip = document.body.querySelector(".agent-node-peek-tooltip-body");
                expect(tip).not.toBeNull();
                expect(tip!.textContent).toBe("Bash ls"); // tool name + bare params.command, not the decorated summary
                // The name is its own span (bold, same colour) in front of the argument.
                expect(tip!.querySelector(".agent-node-peek-tooltip-tool")?.textContent).toBe("Bash");
            } finally {
                vi.useRealTimers();
            }
        });

        // REPORT_THEME_MENU_RUNTIME_PANEL_TOOL_PREVIEW_TWEAKS_2026_10_07.md §4:
        // a file path is ellipsized from the left. jsdom can't measure the cut,
        // so this pins the markup the CSS relies on.
        it("lays out a Read path to be cut from the left, keeping the full path text", () => {
            const path = "/c/Users/me/projects/agentmux/frontend/app/view/agent/a.ts";
            const read: ToolNode = {
                ...baseTool,
                id: "tc-r",
                tool: "Read",
                toolName: "Read",
                params: { file_path: path },
                summary: `Read ${path}`,
            };
            const { container } = render(() => <ToolBlock node={read} pinned={false} onTogglePin={() => {}} />);
            expect(container.querySelector(".agent-tool-name")!.classList.contains("agent-tool-name--cut-start")).toBe(
                true
            );
            const detail = container.querySelector(".agent-tool-detail--cut-start")!;
            expect(detail.querySelector("bdi")!.textContent).toBe(path);
            cleanup();

            const grep: ToolNode = {
                ...baseTool,
                id: "tc-g2",
                tool: "Grep",
                toolName: "Grep",
                params: { pattern: "x" },
                summary: "Grep x",
            };
            const other = render(() => <ToolBlock node={grep} pinned={false} onTogglePin={() => {}} />);
            expect(other.container.querySelector(".agent-tool-name--cut-start")).toBeNull();
            expect(other.container.querySelector(".agent-tool-detail--cut-start")).toBeNull();
        });

        // A Bash command is cut from the left too, keeping its shell colours.
        it("lays out a Bash command to be cut from the left, colours and full text intact", () => {
            const cmd = "cd /c/Users/me/projects/agentmux && npm run build -- --mode production | tail -20";
            const bash: ToolNode = { ...baseTool, id: "tc-b", params: { command: cmd }, summary: `Bash ${cmd}` };
            const { container } = render(() => <ToolBlock node={bash} pinned={false} onTogglePin={() => {}} />);
            expect(container.querySelector(".agent-tool-name")!.classList.contains("agent-tool-name--cut-start")).toBe(
                true
            );
            const detail = container.querySelector(".agent-tool-detail--cut-start")!;
            expect(detail.classList.contains("agent-shell-inline")).toBe(true);
            expect(detail.querySelector("bdi .sh-program")?.textContent).toBe("cd");
            expect(detail.textContent).toBe(cmd);
        });

        // SPEC_AGENT_PANE_BASH_HIGHLIGHTING_2026_10_04.md §3.7: a Bash command is
        // shell-coloured in the row and the popover, with its text unchanged.
        it("colours a Bash command in the row and the popover; other tools stay plain", () => {
            vi.useFakeTimers();
            try {
                const cmd = "git status | head -5";
                const bash: ToolNode = { ...baseTool, params: { command: cmd }, summary: `Bash ${cmd}` };
                const { container } = render(() => <ToolBlock node={bash} pinned={false} onTogglePin={() => {}} />);
                const detail = container.querySelector(".agent-tool-detail")!;
                expect(detail.classList.contains("agent-shell-inline")).toBe(true);
                expect(detail.querySelector(".sh-program")?.textContent).toBe("git");
                expect(detail.textContent).toBe(cmd);
                hoverToolName(container);
                const tip = document.body.querySelector(".agent-node-peek-tooltip-body")!;
                expect(tip.querySelector(".agent-shell-command .sh-program")?.textContent).toBe("git");
                expect(tip.textContent).toBe(`Bash ${cmd}`);

                cleanup();
                const grep: ToolNode = {
                    ...baseTool,
                    id: "tc-g",
                    tool: "Grep",
                    params: { pattern: "a | b" },
                    summary: "Grep a | b",
                };
                const other = render(() => <ToolBlock node={grep} pinned={false} onTogglePin={() => {}} />);
                expect(other.container.querySelector(".agent-tool-detail .sh-program")).toBeNull();
                expect(other.container.querySelector(".agent-shell-inline")).toBeNull();
            } finally {
                vi.useRealTimers();
            }
        });

        // SPEC_PEEK_PANEL_META_ROW_AND_MONO_COMMAND_2026_09_27.md §4.2: the popover is
        // Portal-rendered outside the row, so it carries the row's own data-tool to
        // take the same per-tool colour.
        it("the popover's command carries the row's data-tool, for the row's colour", () => {
            vi.useFakeTimers();
            try {
                const write: ToolNode = {
                    ...baseTool,
                    id: "tc-w",
                    tool: "Write",
                    params: { file_path: "/a/b.ts" },
                    summary: "Write b.ts",
                };
                for (const node of [baseTool, write]) {
                    cleanup();
                    const { container } = render(() => <ToolBlock node={node} pinned={false} onTogglePin={() => {}} />);
                    hoverToolName(container);
                    const row = container.querySelector(".agent-tool-block") as HTMLElement;
                    const tip = document.body.querySelector(".agent-node-peek-tooltip-body") as HTMLElement;
                    expect(tip).not.toBeNull();
                    expect(tip.dataset.tool).toBe(row.dataset.tool);
                    expect(tip.dataset.tool).toBe(node.tool.toLowerCase());
                }
            } finally {
                vi.useRealTimers();
            }
        });

        // SPEC_TRANSCRIPT_NODE_HOVER_PEEK_2026_08_03.md §2.3 — the peek
        // overlay gains time + estimated-token lines above the bare command.
        it("shows exact time + time-ago + an estimated token count when the node has a timestamp", () => {
            const timed: ToolNode = { ...baseTool, timestamp: Date.now() - 65_000 };
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={timed} pinned={false} onTogglePin={() => {}} />);
                hoverToolName(container);
                const metaLines = document.body.querySelectorAll(".agent-node-peek-tooltip-meta");
                // One line: time and tokens side by side (PeekMetaRow).
                expect(metaLines.length).toBe(1);
                expect(metaLines[0].querySelector(".agent-node-peek-tooltip-time")?.textContent).toMatch(
                    /\d{1,2}:\d{2}:\d{2} (?:AM|PM) · 1m ago/
                );
                expect(metaLines[0].querySelector(".agent-node-peek-tooltip-tokens")?.textContent).toMatch(
                    /~\d+ tok \(est\.\)/
                );
            } finally {
                vi.useRealTimers();
            }
        });

        it("shows no time line when the node has no timestamp", () => {
            const untimed: ToolNode = { ...baseTool, timestamp: undefined };
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={untimed} pinned={false} onTogglePin={() => {}} />);
                hoverToolName(container);
                const metaLines = document.body.querySelectorAll(".agent-node-peek-tooltip-meta");
                // Still one line: the token estimate (params always give SOME text).
                expect(metaLines.length).toBe(1);
                expect(metaLines[0].querySelector(".agent-node-peek-tooltip-tokens")?.textContent).toMatch(
                    /~\d+ tok \(est\.\)/
                );
                expect(metaLines[0].querySelector(".agent-node-peek-tooltip-time")).toBeNull();
            } finally {
                vi.useRealTimers();
            }
        });

        // SPEC_AGENT_PANE_HOVER_CLOSE_FOCUS_REFINEMENTS_2026_09_23.md §1: the
        // command line used to be suppressed while expanded (#2972 kept that
        // gate as "redundant with the panel body"), but the panel doesn't
        // reliably show the full call and the header stays truncated — hover
        // now shows the same full overlay in both states.
        it("expanded (pinned): hovering shows the full command line alongside time/estimate", () => {
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={baseTool} pinned={true} onTogglePin={() => {}} />);
                hoverToolName(container);
                expect(document.body.querySelector(".agent-node-peek-overlay")).not.toBeNull();
                const tip = document.body.querySelector(".agent-node-peek-tooltip-body");
                expect(tip).not.toBeNull();
                expect(tip!.textContent).toBe("Bash ls");
                // baseTool has no timestamp, so just the token estimate line.
                const metaLines = document.body.querySelectorAll(".agent-node-peek-tooltip-meta");
                expect(metaLines.length).toBe(1);
                expect(metaLines[0].querySelector(".agent-node-peek-tooltip-tokens")?.textContent).toMatch(
                    /~\d+ tok \(est\.\)/
                );
                expect(metaLines[0].querySelector(".agent-node-peek-tooltip-time")).toBeNull();
            } finally {
                vi.useRealTimers();
            }
        });

        it("expanded (pinned): a long command renders in full, untruncated, in the wrapping body", () => {
            const longPath = "/very/long/" + "segment".repeat(60) + "/file.txt";
            const longTool: ToolNode = { ...baseTool, params: { command: `cat ${longPath}` } };
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={longTool} pinned={true} onTogglePin={() => {}} />);
                hoverToolName(container);
                const tip = document.body.querySelector(".agent-node-peek-tooltip-body");
                expect(tip).not.toBeNull();
                expect(tip!.textContent).toBe(`Bash cat ${longPath}`);
            } finally {
                vi.useRealTimers();
            }
        });

        // reagent P2 on PR #2392: this used to assert NO tooltip at all for a
        // tool with no extractable command text — but the time/estimate
        // lines don't depend on cmdText(), and every tool call has at least
        // SOME estimable content (its params, even `{}`), so the fix is that
        // a peek now DOES show here — just without a body line.
        it("a tool kind with no extractable detail (e.g. an untyped tool) still shows a peek with time/estimate, but no body line", () => {
            const opaque: ToolNode = { ...baseTool, tool: "Other", params: {}, timestamp: Date.now() };
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={opaque} pinned={false} onTogglePin={() => {}} />);
                hoverToolName(container);
                expect(document.body.querySelector(".agent-node-peek-overlay")).not.toBeNull();
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")).toBeNull();
                const metaLines = document.body.querySelectorAll(".agent-node-peek-tooltip-meta");
                expect(metaLines.length).toBe(1); // one row: time + estimate, both independent of cmdText()
            } finally {
                vi.useRealTimers();
            }
        });

        it("a tool with no cmdText but SOME estimable content still shows the overlay", () => {
            // estimateTokenCount(JSON.stringify({}) + "") = ceil(2/4) = 1 > 0,
            // so an "Other" tool with empty params still has an estimate —
            // documenting that "truly nothing to show" is essentially
            // unreachable via real data, not asserting a null overlay here.
            const trulyEmpty: ToolNode = { ...baseTool, tool: "Other", params: {}, timestamp: undefined };
            vi.useFakeTimers();
            try {
                const { container } = render(() => (
                    <ToolBlock node={trulyEmpty} pinned={false} onTogglePin={() => {}} />
                ));
                hoverToolName(container);
                expect(document.body.querySelector(".agent-node-peek-overlay")).not.toBeNull();
            } finally {
                vi.useRealTimers();
            }
        });

        // ToolBlock instances are reused across status transitions via
        // index-based virtualization (no remount) -- this asserts the
        // command line tracks a live status/pin change
        // on an ALREADY-MOUNTED instance, not just correct on first render.
        // (Historically this asserted the command line's SUPPRESSION while
        // expanded; that gate is gone — see the spec note on the test below.)
        //
        // Behavior change from SPEC_TRANSCRIPT_NODE_HOVER_PEEK_ALL_KINDS_2026_08_25:
        // the peek anchor used to be a narrow inner span, separate from the
        // outer row's own mouseenter/mouseleave (which drives `userHolding` —
        // "keep an already-expanded panel open while the mouse is still over
        // it"). Since `mouseenter` doesn't bubble, hovering only the inner
        // span never touched `userHolding`, so a running->success transition
        // with a stationary cursor collapsed the panel and the peek could
        // show. Now that peek fires from anywhere in the row (the whole
        // point of "always fires"), the SAME hover also engages
        // `userHolding` while the panel is auto-expanded — so it now stays
        // held open (correctly: the user is visibly still reading it).
        //
        // SPEC_AGENT_PANE_HOVER_CLOSE_FOCUS_REFINEMENTS_2026_09_23.md §1: the
        // command line shows while running (panel auto-expanded), while held
        // open after completion, and after a fresh hover — every state.
        it("shows a running tool's command line throughout completion when the cursor never moves, and on a fresh hover", () => {
            const [node, setNode] = createSignal<ToolNode>({ ...baseTool, status: "running" });
            vi.useFakeTimers();
            try {
                const { container } = render(() => <ToolBlock node={node()} pinned={false} onTogglePin={() => {}} />);
                const row = container.querySelector(".agent-tool-block") as HTMLElement;
                const line = container.querySelector(".agent-tool-summary") as HTMLElement;
                // Cursor arrives on the line while still running (panel auto-expanded):
                // it enters the block (userHolding) and the line (the peek).
                fireEvent.mouseEnter(row);
                fireEvent.mouseEnter(line);
                vi.advanceTimersByTime(100);
                expect(document.body.querySelector(".agent-node-peek-overlay")).not.toBeNull();
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")?.textContent).toBe("Bash ls");
                setNode({ ...baseTool, status: "success" }); // completes; cursor never moves
                // Held open by userHolding (engaged at the mouseenter above,
                // since the panel WAS auto-expanded at that moment).
                const panel = container.querySelector(".agent-tool-panel") as HTMLElement;
                expect(panel.classList.contains("agent-tool-panel--flow")).toBe(true);
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")?.textContent).toBe("Bash ls");

                // A genuine fresh hover (leave, then re-enter) after the row
                // has actually collapsed shows it too.
                fireEvent.mouseLeave(line);
                fireEvent.mouseLeave(row);
                fireEvent.mouseEnter(row);
                fireEvent.mouseEnter(line);
                vi.advanceTimersByTime(100);
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")?.textContent).toBe("Bash ls");
            } finally {
                vi.useRealTimers();
            }
        });

        it("keeps the command line the instant an already-hovered tool gets pinned open, with no mouseleave", () => {
            const [pinned, setPinned] = createSignal(false);
            vi.useFakeTimers();
            try {
                const { container } = render(() => (
                    <ToolBlock node={baseTool} pinned={pinned()} onTogglePin={() => {}} />
                ));
                hoverToolName(container);
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")).not.toBeNull();
                setPinned(true); // user clicks elsewhere to pin the panel open; cursor stays put
                expect(document.body.querySelector(".agent-node-peek-overlay")).not.toBeNull();
                expect(document.body.querySelector(".agent-node-peek-tooltip-body")?.textContent).toBe("Bash ls");
            } finally {
                vi.useRealTimers();
            }
        });
    });

    // ── Result-pill one-shot fade-in (reagent P2 on PR #1975) ────────────
    // The fade-in must be a one-shot class added by a `ref` callback at
    // genuine mount time, NOT a persistent CSS `animation:` on the
    // selector — the pill's `display` also toggles via an unrelated
    // `@container` width breakpoint (_responsive.scss), and a persistent
    // animation would replay on every resize across that breakpoint even
    // for an already-completed, unrelated tool call.
    describe("result-pill one-shot fade-in", () => {
        const withResult: ToolNode = {
            ...baseTool,
            result: { exitCode: 0 } as any,
        };

        it("adds the one-shot class on mount and removes it after animationend", async () => {
            const { container } = render(() => <ToolBlock node={withResult} pinned={false} onTogglePin={() => {}} />);
            const pill = container.querySelector(".agent-tool-result-pill") as HTMLElement;
            expect(pill).not.toBeNull();

            // The class is added a microtask after mount — deferred past
            // Solid's own dynamic `class={...}` effect, which sets
            // `className` wholesale and would otherwise clobber a
            // classList mutation made synchronously in the ref (see
            // `fadeInOnMount`'s doc comment in ToolBlock.tsx).
            await Promise.resolve();
            expect(pill.classList.contains("agent-tool-fade-in-once")).toBe(true);

            pill.dispatchEvent(new Event("animationend"));
            expect(pill.classList.contains("agent-tool-fade-in-once")).toBe(false);
        });

        it("does not re-add the class on an unrelated re-render (only a genuine remount)", async () => {
            // Regression guard for the actual bug: re-rendering with the
            // SAME resultPill (simulating a resize-driven display toggle,
            // not a real remount) must not re-add the one-shot class,
            // since the ref callback only fires on genuine DOM insertion.
            const [node, setNode] = createSignal<ToolNode>(withResult);
            const { container } = render(() => <ToolBlock node={node()} pinned={false} onTogglePin={() => {}} />);
            const pill = container.querySelector(".agent-tool-result-pill") as HTMLElement;
            await Promise.resolve();
            pill.dispatchEvent(new Event("animationend"));
            expect(pill.classList.contains("agent-tool-fade-in-once")).toBe(false);

            // Same status/result, just a new object reference (mirrors an
            // unrelated parent re-render) — the pill is NOT unmounted by
            // Solid (same <Show> branch stays true), so the ref never
            // re-fires and the class must stay off.
            setNode({ ...withResult });
            await Promise.resolve();
            expect(pill.classList.contains("agent-tool-fade-in-once")).toBe(false);
        });
    });
});

// SPEC_ASK_USER_QUESTION_HISTORY_STYLING_2026_08_17.md: a resolved
// AskUserQuestion renders as a user message (`.agent-user-message`), not the
// generic collapsed tool row, so it reads as user input once it scrolls
// into history.
describe("ToolBlock — answered AskUserQuestion renders as a user message", () => {
    const answeredQuestion: ToolNode = {
        type: "tool",
        id: "q-1",
        tool: "Other",
        toolName: "AskUserQuestion",
        params: {},
        status: "success",
        collapsed: true,
        summary: "❓ Answered — Yes",
        answerText: "Yes",
    };

    it("renders `.agent-user-message` with the raw answer text, not `.agent-tool-summary`", () => {
        const { container } = render(() => <ToolBlock node={answeredQuestion} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-user-message")).not.toBeNull();
        expect(container.querySelector(".agent-tool-summary")).toBeNull();
        expect(container.querySelector(".agent-user-message-content pre")?.textContent).toBe("Yes");
    });

    it("renders the answer at normal size — no enlarged-text modifier", () => {
        // Reverted per direct user feedback after the larger-text variant
        // shipped: the answer should read at the SAME size as ordinary
        // typed input, not enlarged.
        const { container } = render(() => <ToolBlock node={answeredQuestion} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-user-message--answered-question")).toBeNull();
    });

    it("prints the original question as agent text before the answer", () => {
        const withQuestion: ToolNode = {
            ...answeredQuestion,
            questionText: "Which color do you like?",
        };
        const { container } = render(() => <ToolBlock node={withQuestion} pinned={false} onTogglePin={() => {}} />);
        const markdown = container.querySelector(".agent-markdown-block");
        expect(markdown?.textContent).toContain("Which color do you like?");
        const userMessage = container.querySelector(".agent-user-message");
        expect(userMessage?.textContent).toBe("Yes");
        // Question reads before the answer in document order.
        const position = markdown!.compareDocumentPosition(userMessage!);
        expect(position & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("omits the question block when questionText is absent (answered before that field existed)", () => {
        const { container } = render(() => <ToolBlock node={answeredQuestion} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-markdown-block")).toBeNull();
        expect(container.querySelector(".agent-user-message-content pre")?.textContent).toBe("Yes");
    });

    it("shows the muted timeout note verbatim from node.timeoutNote — no parsing involved", () => {
        const autoAnswered: ToolNode = {
            ...answeredQuestion,
            timeoutNote: "⏱️ Auto-answered (no response in 30s)",
        };
        const { container } = render(() => <ToolBlock node={autoAnswered} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-user-message-timeout-note")?.textContent).toBe(
            "⏱️ Auto-answered (no response in 30s)"
        );
    });

    it("renders the correct note even when answerText contains its own ' — ' (regression: no longer parsed out of summary/answerText)", () => {
        // reagent P1 x2 on PR #2630: both `indexOf` and `lastIndexOf` on a
        // decorated string broke once free-text answer content could itself
        // contain " — " — an em dash the user legally typed. timeoutNote is
        // now a separate field computed from real counts upstream
        // (useAgentQuestions.ts), so this component has no string to
        // misparse regardless of what's in answerText.
        const partlyAutoAnswered: ToolNode = {
            ...answeredQuestion,
            timeoutNote: "⏱️ Partly auto-answered (2/3 — no response in 30s)",
            answerText: "the answer — with its own em dash — right in the middle",
        };
        const { container } = render(() => (
            <ToolBlock node={partlyAutoAnswered} pinned={false} onTogglePin={() => {}} />
        ));
        expect(container.querySelector(".agent-user-message-timeout-note")?.textContent).toBe(
            "⏱️ Partly auto-answered (2/3 — no response in 30s)"
        );
        expect(container.querySelector(".agent-user-message-content pre")?.textContent).toBe(
            "the answer — with its own em dash — right in the middle"
        );
    });

    it("does not show a timeout note for a manually-answered question", () => {
        const { container } = render(() => <ToolBlock node={answeredQuestion} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-user-message-timeout-note")).toBeNull();
    });

    it("falls back to the generic collapsed row when answerText is missing (legacy transcript)", () => {
        const legacy: ToolNode = { ...answeredQuestion, answerText: undefined };
        const { container } = render(() => <ToolBlock node={legacy} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-summary")).not.toBeNull();
        expect(container.querySelector(".agent-user-message")).toBeNull();
    });

    it("does not apply the user-message treatment to a non-question tool, even with matching status", () => {
        const bash: ToolNode = {
            type: "tool",
            id: "b-1",
            tool: "Bash",
            params: { command: "ls" },
            status: "success",
            collapsed: true,
            summary: "Bash ls",
        };
        const { container } = render(() => <ToolBlock node={bash} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-user-message")).toBeNull();
    });
});

// SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.2 — the header row is
// composed from the node's fields at render time, so nothing shows twice and
// the status glyph always matches the node's current status.
describe("ToolBlock — header row", () => {
    const rowText = (container: HTMLElement): string =>
        container.querySelector(".agent-tool-summary")!.textContent ?? "";
    const count = (s: string, sub: string): number => s.split(sub).length - 1;

    const search: ToolNode = {
        type: "tool",
        id: "ws-1",
        tool: "Other",
        toolName: "WebSearch",
        params: { query: "solid docs" },
        status: "success",
        collapsed: true,
        // What the parser used to bake: icon, name, detail AND a status glyph.
        summary: "🌐 WebSearch solid docs ✓",
    };

    it("shows the status glyph once, not again inside the baked summary", () => {
        const { container } = render(() => <ToolBlock node={search} pinned={false} onTogglePin={() => {}} />);
        expect(count(rowText(container), "✓")).toBe(1);
        expect(container.querySelector(".agent-tool-name")!.textContent).toBe("🌐 solid docs");
    });

    it("tracks a status the reducer set without touching the summary", () => {
        // reducer.ts's orphan cancel spreads the node: summary still says ⏳.
        const canceled: ToolNode = { ...search, status: "canceled", summary: "🌐 WebSearch solid docs ⏳" };
        const { container } = render(() => <ToolBlock node={canceled} pinned={false} onTogglePin={() => {}} />);
        expect(rowText(container)).toContain("⏹");
        expect(rowText(container)).not.toContain("⏳");
    });

    it("shows the duration once", () => {
        const timed: ToolNode = { ...search, duration: 1.25, summary: "🌐 WebSearch solid docs (1.3s) ✓" };
        const { container } = render(() => <ToolBlock node={timed} pinned={false} onTogglePin={() => {}} />);
        expect(count(rowText(container), "(1.3s)")).toBe(1);
    });

    it("names an MCP tool `server · Tool`", () => {
        const mcp: ToolNode = { ...search, toolName: "mcp__agentmux__WhoAmI", params: {}, summary: "x" };
        const { container } = render(() => <ToolBlock node={mcp} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-name")!.textContent).toBe("🛠️ agentmux · WhoAmI");
    });

    it("shows a reducer-written note next to the composed header", () => {
        const cleared: ToolNode = { ...search, status: "canceled", statusNote: "cleared via muxspect" };
        const { container } = render(() => <ToolBlock node={cleared} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-status-note")!.textContent).toBe("cleared via muxspect");
    });

    it("a muxspect-cleared AskUserQuestion shows the note once, inside its authored text", () => {
        // reducer.ts's force-cancel writes both, for any tool; the authored
        // summary already carries the note.
        const cleared: ToolNode = {
            ...search,
            toolName: "AskUserQuestion",
            params: {},
            status: "canceled",
            summary: "⏹ Canceled — cleared via muxspect",
            statusNote: "cleared via muxspect",
        };
        const { container } = render(() => <ToolBlock node={cleared} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-status-note")).toBeNull();
        expect(count(rowText(container), "cleared via muxspect")).toBe(1);
    });

    it("keeps an AskUserQuestion's own authored text", () => {
        const waiting: ToolNode = {
            ...search,
            toolName: "AskUserQuestion",
            params: {},
            status: "awaiting_answer",
            summary: "❓ Waiting for your answer",
        };
        const { container } = render(() => <ToolBlock node={waiting} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-name")!.textContent).toBe("❓ Waiting for your answer");
    });

    it("peek tooltip shows a WebSearch query (read by raw tool name)", () => {
        vi.useFakeTimers();
        try {
            const { container } = render(() => <ToolBlock node={search} pinned={false} onTogglePin={() => {}} />);
            fireEvent.mouseEnter(container.querySelector(".agent-tool-summary")!);
            vi.advanceTimersByTime(100);
            const tip = document.body.querySelector(".agent-node-peek-tooltip-body");
            expect(tip?.textContent).toBe("WebSearch solid docs");
        } finally {
            vi.useRealTimers();
        }
    });
});

// SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.1 — a finished WebSearch is
// expanded by default (history too); a header click collapses it through
// onToggleCollapse (collapsedNodes), not the pin.
describe("ToolBlock — content-first (WebSearch)", () => {
    const search: ToolNode = {
        type: "tool",
        id: "ws-1",
        tool: "Other",
        toolName: "WebSearch",
        params: { query: "solid docs" },
        status: "success",
        collapsed: true,
        summary: "🌐 WebSearch solid docs",
        result: {
            content:
                'Web search results for query: "solid docs"\n\nLinks: [{"title":"A","url":"https://a.com"},{"title":"B","url":"https://b.com"}]\n\nSummary.',
        } as any,
    };
    const panel = (c: HTMLElement) => c.querySelector(".agent-tool-panel")!;

    it("is expanded when rendered fresh, without a hold or a pin", () => {
        const { container } = render(() => <ToolBlock node={search} pinned={false} onTogglePin={() => {}} />);
        expect(panel(container).classList.contains("agent-tool-panel--flow")).toBe(true);
    });

    it("is collapsed when the user collapsed it", () => {
        const { container } = render(() => (
            <ToolBlock node={search} pinned={false} userCollapsed={true} onTogglePin={() => {}} />
        ));
        expect(panel(container).classList.contains("agent-tool-panel--hidden")).toBe(true);
    });

    it("a header click toggles the collapse, not the pin", () => {
        const onTogglePin = vi.fn();
        const onToggleCollapse = vi.fn();
        const { container } = render(() => (
            <ToolBlock node={search} pinned={false} onTogglePin={onTogglePin} onToggleCollapse={onToggleCollapse} />
        ));
        fireEvent.click(container.querySelector(".agent-tool-summary")!);
        expect(onToggleCollapse).toHaveBeenCalledTimes(1);
        expect(onTogglePin).not.toHaveBeenCalled();
    });

    it("shows the source count as a pill", () => {
        const { container } = render(() => <ToolBlock node={search} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-result-pill")!.textContent).toBe("2 sources");
    });

    it("a panel-mode tool still pins on click", () => {
        const onTogglePin = vi.fn();
        const onToggleCollapse = vi.fn();
        const { container } = render(() => (
            <ToolBlock node={baseTool} pinned={false} onTogglePin={onTogglePin} onToggleCollapse={onToggleCollapse} />
        ));
        fireEvent.click(container.querySelector(".agent-tool-summary")!);
        expect(onTogglePin).toHaveBeenCalledTimes(1);
        expect(onToggleCollapse).not.toHaveBeenCalled();
    });
});

// SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.5 — Claude Code's Grep
// result is a string, not a `matches` array, so the pill counts its lines.
describe("ToolBlock — Grep pill", () => {
    it("counts the non-empty lines of a string result", () => {
        const grep: ToolNode = {
            type: "tool",
            id: "g-1",
            tool: "Grep",
            toolName: "Grep",
            params: { pattern: "x" },
            status: "success",
            collapsed: true,
            summary: "x",
            result: { content: "a.ts:1:x\nb.ts:2:x\n" } as any,
        };
        const { container } = render(() => <ToolBlock node={grep} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-result-pill")!.textContent).toBe("2 matches");
    });

    it("reads the default files_with_matches header as files, and an empty search as zero", () => {
        const pill = (content: string) => {
            const n: ToolNode = {
                type: "tool",
                id: "g-2",
                tool: "Grep",
                toolName: "Grep",
                params: { pattern: "x" },
                status: "success",
                collapsed: true,
                summary: "x",
                result: { content } as any,
            };
            const { container, unmount } = render(() => <ToolBlock node={n} pinned={false} onTogglePin={() => {}} />);
            const text = container.querySelector(".agent-tool-result-pill")?.textContent;
            unmount();
            return text;
        };
        expect(pill("Found 3 files\n/a.ts\n/b.ts\n/c.ts")).toBe("3 files");
        expect(pill("No files found")).toBe("0 files");
    });
});

// SPEC_AGENT_OPEN_LATENCY_2026_09_27.md F4: a restored history mounts many
// collapsed tool rows; their bodies (shiki-highlighted diffs, previews, Bash
// output) must not be built until a row is first opened.
// SPEC_TOOL_BODY_UNMOUNT_ON_COLLAPSE_2026_10_12.md: once closed, a body
// lingers for BODY_LINGER_MS and then goes; opening again builds it again.
describe("ToolBlock — panel body mounts while open, lingers, then goes", () => {
    afterEach(() => {
        vi.useRealTimers();
    });

    it("a collapsed row never opened has no body", () => {
        const { container } = render(() => <ToolBlock node={baseTool} pinned={false} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-panel")).not.toBeNull();
        expect(container.querySelector(".agent-tool-overlay")).toBeNull();
    });

    it("an open-at-mount row has its body at once", () => {
        const { container } = render(() => <ToolBlock node={baseTool} pinned={true} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-overlay")).not.toBeNull();
    });

    it("opening mounts the body; collapsing keeps it through the linger, then drops it", () => {
        vi.useFakeTimers();
        const [pinned, setPinned] = createSignal(false);
        const { container } = render(() => <ToolBlock node={baseTool} pinned={pinned()} onTogglePin={() => {}} />);
        expect(container.querySelector(".agent-tool-overlay")).toBeNull();
        setPinned(true);
        const body = container.querySelector(".agent-tool-overlay");
        expect(body).not.toBeNull();
        setPinned(false);
        expect(container.querySelector(".agent-tool-panel")!.classList.contains("agent-tool-panel--hidden")).toBe(true);
        // The collapse animates on the real content.
        vi.advanceTimersByTime(BODY_LINGER_MS - 1);
        expect(container.querySelector(".agent-tool-overlay")).toBe(body);
        vi.advanceTimersByTime(1);
        expect(container.querySelector(".agent-tool-overlay")).toBeNull();
        // The panel itself stays (collapsed), so the row keeps its shape.
        expect(container.querySelector(".agent-tool-panel--hidden")).not.toBeNull();
        // Opening again builds a new body.
        setPinned(true);
        const again = container.querySelector(".agent-tool-overlay");
        expect(again).not.toBeNull();
        expect(again).not.toBe(body);
    });

    it("reopening within the linger keeps the same body and cancels the drop", () => {
        vi.useFakeTimers();
        const [pinned, setPinned] = createSignal(true);
        const { container } = render(() => <ToolBlock node={baseTool} pinned={pinned()} onTogglePin={() => {}} />);
        const body = container.querySelector(".agent-tool-overlay");
        setPinned(false);
        vi.advanceTimersByTime(BODY_LINGER_MS / 2);
        setPinned(true);
        vi.advanceTimersByTime(BODY_LINGER_MS * 2);
        expect(container.querySelector(".agent-tool-overlay")).toBe(body);
        // And a later close still drops it after a full linger.
        setPinned(false);
        vi.advanceTimersByTime(BODY_LINGER_MS);
        expect(container.querySelector(".agent-tool-overlay")).toBeNull();
    });
});

describe("an Edit's and a Write's line range in the header", () => {
    const fileTool = (over: Partial<ToolNode>): ToolNode => ({ ...baseTool, id: "tc-f", ...over });

    it("shows an Edit's changed lines before the path once the result is in", () => {
        const { container } = render(() => (
            <ToolBlock
                node={fileTool({
                    tool: "Edit",
                    toolName: "Edit",
                    params: { file_path: "src/a.ts", old_string: "a", new_string: "b" },
                    result: {
                        content: "ok",
                        patch: [{ start: 109, end: 157, added: 18, removed: 5 }],
                    } as unknown as ToolNode["result"],
                })}
                pinned={false}
                onTogglePin={() => {}}
            />
        ));
        expect(container.querySelector(".agent-tool-name")?.textContent).toBe("✏️ Edit 109:157 src/a.ts");
    });

    it("shows a Write's whole file while it runs", () => {
        const { container } = render(() => (
            <ToolBlock
                node={fileTool({
                    tool: "Write",
                    toolName: "Write",
                    status: "running",
                    params: { file_path: "src/a.ts", content: "a\nb\nc\n" },
                })}
                pinned={false}
                onTogglePin={() => {}}
            />
        ));
        expect(container.querySelector(".agent-tool-name")?.textContent).toBe("📝 Write 1:3 src/a.ts");
    });
});

describe("ToolBlock — a dormant pane's tool output waits until the pane is shown", () => {
    it("builds no new output while the pane is dormant, and catches up when it is shown", () => {
        const chunk = (n: number): ToolLogChunk => ({ kind: "stdout", content: `line ${n}\n`, timestamp: n });
        const running: ToolNode = { ...baseTool, status: "running", collapsed: false, log: { open: true, chunks: [chunk(1)] } };
        const [node, setNode] = createSignal<ToolNode>(running);
        const [dormant, setDormant] = createSignal(false);
        const { container } = render(() => (
            <AgentDormancyProvider dormant={dormant}>
                <ToolBlock node={node()} pinned={false} onTogglePin={() => {}} />
            </AgentDormancyProvider>
        ));
        // The panel's body; the row's header (which shows the latest line) keeps updating.
        const body = (): string => container.querySelector(".agent-tool-overlay-log")?.textContent ?? "";
        expect(body()).toContain("line 1");
        setDormant(true);
        setNode({ ...running, log: { open: true, chunks: [chunk(1), chunk(2)] } });
        expect(body()).not.toContain("line 2");
        // Still mounted: the row keeps its content and height while hidden.
        expect(body()).toContain("line 1");
        setDormant(false);
        expect(body()).toContain("line 2");
    });
});

describe("ToolBlock — a dormant pane's row writes nothing to the page until the pane is shown", () => {
    it("keeps the row's classes and the panel's class and inert while dormant, and takes the current ones when shown", () => {
        const running: ToolNode = { ...baseTool, status: "running", collapsed: false };
        const [node, setNode] = createSignal<ToolNode>(running);
        const [dormant, setDormant] = createSignal(false);
        const { container } = render(() => (
            <AgentDormancyProvider dormant={dormant}>
                <ToolBlock node={node()} pinned={false} onTogglePin={() => {}} />
            </AgentDormancyProvider>
        ));
        const row = () => container.querySelector(".agent-tool-block") as HTMLElement;
        const panel = () => container.querySelector(".agent-tool-panel") as HTMLElement;
        expect(row().classList.contains("running")).toBe(true);
        expect((panel() as HTMLElement & { inert: boolean }).inert).toBe(false);
        setDormant(true);
        // The tool finishes in the hidden pane: a closed, successful row.
        setNode({ ...running, status: "success" });
        expect(row().classList.contains("running")).toBe(true);
        expect(row().classList.contains("success")).toBe(false);
        expect((panel() as HTMLElement & { inert: boolean }).inert).toBe(false);
        setDormant(false);
        expect(row().classList.contains("success")).toBe(true);
        expect(row().classList.contains("running")).toBe(false);
        expect(row().classList.contains("collapsed")).toBe(true);
        expect((panel() as HTMLElement & { inert: boolean }).inert).toBe(true);
        expect(panel().classList.contains("agent-tool-panel--hidden")).toBe(true);
    });

    it("hides a collapsed panel with inert alone, with no aria-hidden beside it", () => {
        const done: ToolNode = { ...baseTool, status: "success" };
        const { container } = render(() => <ToolBlock node={done} pinned={false} onTogglePin={() => {}} />);
        const panel = container.querySelector(".agent-tool-panel") as HTMLElement;
        expect((panel as HTMLElement & { inert: boolean }).inert).toBe(true);
        expect(panel.hasAttribute("aria-hidden")).toBe(false);
    });
});

// REPORT_AGENT_PANE_HELD_TOOLS_COLLAPSE_ON_RETURN_RCA_2026_10_17.md: a hidden
// pane's held rows stay open while their text may leave memory; they read it
// back when the pane is shown, not while hidden (which would undo the unload).
describe("ToolBlock — a held row's unloaded result in a hidden pane", () => {
    it("reads the result back only once the pane is shown", () => {
        const load = vi.fn(async () => true);
        const [dormant, setDormant] = createSignal(true);
        const node: ToolNode = { ...baseTool, resultUnloaded: { pill: null, bytes: 4_000, tokens: 1_000 } };
        render(() => (
            <AgentDormancyProvider dormant={dormant}>
                <ToolResultLoaderProvider load={load}>
                    <ToolBlock node={node} pinned={false} heldOpen={true} onTogglePin={() => {}} />
                </ToolResultLoaderProvider>
            </AgentDormancyProvider>
        ));
        expect(load).not.toHaveBeenCalled();
        setDormant(false);
        expect(load).toHaveBeenCalledTimes(1);
    });

    it("keeps the body's height while its text is out, so the rows below don't move", () => {
        const height = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
        Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
            configurable: true,
            get() {
                return (this as HTMLElement).classList.contains("agent-tool-overlay") ? 400 : 0;
            },
        });
        try {
            const loaded: ToolNode = { ...baseTool, result: { exitCode: 0 } as any };
            const [node, setNode] = createSignal<ToolNode>(loaded);
            const { container } = render(() => (
                <AgentDormancyProvider dormant={() => true}>
                    <ToolResultLoaderProvider load={async () => true}>
                        <ToolBlock node={node()} pinned={false} heldOpen={true} onTogglePin={() => {}} />
                    </ToolResultLoaderProvider>
                </AgentDormancyProvider>
            ));
            setNode({ ...baseTool, resultUnloaded: { pill: null, bytes: 4_000, tokens: 1_000 } });
            const placeholder = container.querySelector(".agent-tool-result-unloaded") as HTMLElement;
            expect(placeholder.style.minHeight).toBe("400px");
        } finally {
            if (height) Object.defineProperty(HTMLElement.prototype, "offsetHeight", height);
        }
    });
});
