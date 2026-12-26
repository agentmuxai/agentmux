// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Move in summary panel: domains, agents, memory passes and cost, the three next actions, Vault requests
 *  (fill/dismiss/defer) and the ongoing-mode toggle. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/view/vault/vault-entry-form", () => ({
    VaultEntryForm: (props: { target: { request?: { id: string } }; onClose: (id?: string) => void }) => (
        <div data-testid="vault-form">
            <span>{props.target.request?.id}</span>
            <button onClick={() => props.onClose("entry-1")}>Save entry</button>
        </div>
    ),
}));

import { MoveInSummary, summarizeMemory, type SummaryMemoryJob, type SummaryProps } from "./move-in-environment";

function props(over: Partial<SummaryProps> = {}): SummaryProps {
    return {
        domains: [{ id: "d-1", name: "Site", sessions: 3, isPrivate: false, isSkipped: false }],
        agents: [
            { proposedId: "a-1", definitionId: "def-1", name: "Webby", domainName: "Site", sessions: 2, tabId: "tab-1" },
        ],
        memory: { ran: 1, refused: 1, held: 0, waiting: 1, costUsd: 0.42 },
        board: { slug: "move-in", name: "Move in", tasks: 2 },
        vaultRequests: [
            {
                id: "move-in:p1:s1",
                kind: "api-key",
                label: "STRIPE_API_KEY",
                why: "withheld at line 4",
                tool: "claude_code",
                sessionId: "s1",
                line: 4,
                status: "pending",
            },
        ],
        ongoing: null,
        ongoingStores: [{ id: "claude_code", label: "Claude Code", found: true, enabled: false }],
        onStartAgent: vi.fn(),
        onOpenBoard: vi.fn(),
        onOngoing: vi.fn(),
        onVaultAction: vi.fn(),
        onVaultFilled: vi.fn(),
        ...over,
    };
}

afterEach(cleanup);

describe("summarizeMemory", () => {
    const job = (state: string, extra: Partial<SummaryMemoryJob> = {}): SummaryMemoryJob => ({
        dreamId: "d-1",
        state,
        costUsd: null,
        ...extra,
    });

    it("counts partly_applied (the raw state spelling) as ran", () => {
        expect(summarizeMemory([job("partly_applied")])).toEqual({ ran: 1, refused: 0, held: 0, waiting: 0, costUsd: null });
    });

    it("keeps ran and waiting disjoint: ready waits and has not run", () => {
        const summary = summarizeMemory([
            job("applied"),
            job("partly_applied"),
            job("rejected"),
            job("ready"),
            job("queued"),
            job("running"),
            job("checking"),
        ]);
        expect(summary.ran).toBe(3);
        expect(summary.waiting).toBe(4);
        expect(summary.ran + summary.waiting).toBe(7);
    });

    it("counts refused states and checks, a held pass as held, ignores jobs without a dream, and sums cost", () => {
        const summary = summarizeMemory([
            job("held", { costUsd: 0.1 }),
            job("failed"),
            job("refused"),
            job("applied", { checks: { refused: 2 }, costUsd: 0.2 }),
            job("applied", { dreamId: null, costUsd: 5 }),
        ]);
        expect(summary.refused).toBe(3);
        expect(summary.held).toBe(1);
        expect(summary.ran).toBe(1);
        expect(summary.costUsd).toBeCloseTo(5.3);
    });
});

describe("MoveInSummary", () => {
    it("says a held pass is held, not refused", () => {
        render(() => <MoveInSummary {...props({ memory: { ran: 0, refused: 0, held: 1, waiting: 1, costUsd: null } })} />);
        expect(screen.getByText("0 memory passes ran · 0 refused · 1 held · 1 waiting")).toBeTruthy();
    });

    it("marks a private domain and a skipped one, so a held pass's row can be matched to it", () => {
        render(() => (
            <MoveInSummary
                {...props({
                    domains: [
                        { id: "d-1", name: "Site", sessions: 3, isPrivate: true, isSkipped: false },
                        { id: "d-2", name: "Garden", sessions: 2, isPrivate: false, isSkipped: true },
                    ],
                })}
            />
        ));
        const row = (name: string) => screen.getByText(name, { selector: ".move-in-summary__strong" }).closest("li")!;
        expect(row("Site").textContent).toContain("Private");
        expect(row("Site").textContent).not.toContain("Skipped");
        expect(row("Garden").textContent).toContain("Skipped");
    });

    it("shows the domains, agents, memory passes and cost, and the three next actions act", () => {
        const p = props();
        render(() => <MoveInSummary {...p} />);
        expect(screen.getAllByText("Site").length).toBeGreaterThan(0);
        expect(screen.getByText("Webby")).toBeTruthy();
        expect(screen.getByText("1 memory passes ran · 1 refused · 1 waiting · cost so far $0.42")).toBeTruthy();
        fireEvent.click(screen.getAllByRole("button", { name: "Start Webby" })[0]);
        expect(p.onStartAgent).toHaveBeenCalledWith(expect.objectContaining({ proposedId: "a-1", definitionId: "def-1" }));
        fireEvent.click(screen.getByRole("button", { name: "Open the Move in board (2 cards)" }));
        expect(p.onOpenBoard).toHaveBeenCalledWith("move-in");
        fireEvent.click(screen.getAllByRole("button", { name: "Keep importing" })[0]);
        expect(p.onOngoing).toHaveBeenCalledWith("start");
    });

    it("hides Start for an agent that is already running and offers the next stopped one", () => {
        const p = props({
            agents: [
                { proposedId: "a-1", definitionId: "def-1", name: "Webby", domainName: "Site", sessions: 2, tabId: "tab-1" },
                { proposedId: "a-2", definitionId: "def-2", name: "Nemo", domainName: "Site", sessions: 1, tabId: "tab-2" },
            ],
            isRunning: (id) => id === "def-1",
        });
        render(() => <MoveInSummary {...p} />);
        expect(screen.queryByRole("button", { name: "Start Webby" })).toBeNull();
        expect(screen.getAllByRole("button", { name: "Start Nemo" }).length).toBeGreaterThan(0);
    });

    it("offers fill, defer and dismiss for a Vault request, and a deferred one can resume", () => {
        const p = props();
        const { unmount } = render(() => <MoveInSummary {...p} />);
        expect(screen.getByText("STRIPE_API_KEY")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Defer" }));
        expect(p.onVaultAction).toHaveBeenCalledWith("move-in:p1:s1", "defer");
        fireEvent.click(screen.getByRole("button", { name: "Fill in Vault" }));
        expect(screen.getByTestId("vault-form").textContent).toContain("move-in:p1:s1");
        fireEvent.click(screen.getByRole("button", { name: "Save entry" }));
        expect(p.onVaultFilled).toHaveBeenCalled();
        unmount();
        const deferred = props({
            vaultRequests: [{ ...props().vaultRequests[0], status: "deferred" }],
        });
        render(() => <MoveInSummary {...deferred} />);
        expect(screen.getByText("deferred")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Resume" }));
        expect(deferred.onVaultAction).toHaveBeenCalledWith("move-in:p1:s1", "resume");
        fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
        expect(deferred.onVaultAction).toHaveBeenCalledWith("move-in:p1:s1", "dismiss");
    });

    it("turns ongoing mode on when off and lets an active period extend, stop or toggle a store", () => {
        const off = props();
        const view = render(() => <MoveInSummary {...off} />);
        expect(screen.getByText(/Off by default/)).toBeTruthy();
        fireEvent.click(screen.getAllByRole("button", { name: "Keep importing" })[0]);
        expect(off.onOngoing).toHaveBeenCalledWith("start");
        view.unmount();
        const on = props({
            ongoing: {
                enabled: true,
                active: true,
                expiresMs: 1_800_000_000_000,
                daysLeft: 12,
                lastImported: 2,
                lastFailed: 0,
                lastError: null,
                lastSuccessMs: 1,
            },
            ongoingStores: [{ id: "claude_code", label: "Claude Code", found: true, enabled: true }],
        });
        render(() => <MoveInSummary {...on} />);
        expect(screen.getByText(/12 days left/)).toBeTruthy();
        expect(screen.getByText("Last check imported 2 sessions (0 failed).")).toBeTruthy();
        fireEvent.click(screen.getAllByRole("button", { name: "Extend 30 days" })[0]);
        expect(on.onOngoing).toHaveBeenCalledWith("extend", { days: 30 });
        fireEvent.click(screen.getByRole("button", { name: "Turn off" }));
        expect(on.onOngoing).toHaveBeenCalledWith("stop");
        fireEvent.click(screen.getByLabelText("Keep importing Claude Code"));
        expect(on.onOngoing).toHaveBeenCalledWith("toggleStore", { tool: "claude_code", enabled: false });
    });

    it("says a store read from the folders the person added is that, and a store with nothing on this computer is not found", () => {
        const view = props({
            ongoing: {
                enabled: true,
                active: true,
                expiresMs: 1_800_000_000_000,
                daysLeft: 12,
                lastImported: 0,
                lastFailed: 0,
                lastError: null,
                lastSuccessMs: 0,
            },
            ongoingStores: [
                { id: "aider", label: "Aider", found: false, repoLevel: true, enabled: true },
                { id: "cursor", label: "Cursor", found: false, repoLevel: false, enabled: false },
            ],
        });
        render(() => <MoveInSummary {...view} />);
        expect(screen.getAllByText("read from folders you add")).toHaveLength(1);
        expect(screen.getAllByText("not found")).toHaveLength(1);
    });
});
