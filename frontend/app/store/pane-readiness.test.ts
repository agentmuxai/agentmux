// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for PaneReadiness (SPEC_PANE_LOADING_CONSOLIDATION_2026_09_20.md phase 1).
 *
 * The headline property this exists to guarantee: ONE moment at which a pane is
 * allowed to appear, instead of several components each deciding independently.
 * So the assertions are mostly about ordering and about the failure modes a single
 * authority introduces — a stuck gate must not hide the pane forever, and a late
 * gate must not re-hide a pane already on screen.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPaneReadiness } from "./pane-readiness";

/** Runs `fn` inside a root so onCleanup/signals behave as in a component. */
function inRoot<T>(fn: () => T): { value: T; dispose: () => void } {
    let value!: T;
    const dispose = createRoot((d) => {
        value = fn();
        return d;
    });
    return { value, dispose };
}

describe("createPaneReadiness", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("reveals immediately when no gate is ever registered", async () => {
        const { value: r, dispose } = inRoot(() => createPaneReadiness());
        expect(r.phase()).toBe("assembling");
        await Promise.resolve(); // the queueMicrotask escape hatch
        expect(r.phase()).toBe("revealing");
        dispose();
    });

    it("stays assembling until every gate completes, then reveals once", async () => {
        const { value: r, dispose } = inRoot(() => createPaneReadiness());
        const history = r.gate("history");
        const auth = r.gate("auth");
        await Promise.resolve();

        expect(r.phase()).toBe("assembling");
        expect(r.pendingGates().sort()).toEqual(["auth", "history"]);

        history();
        expect(r.phase()).toBe("assembling"); // auth still outstanding
        expect(r.pendingGates()).toEqual(["auth"]);

        auth();
        expect(r.phase()).toBe("revealing");
        expect(r.pendingGates()).toEqual([]);
        dispose();
    });

    it("moves to live only when the cover reports its fade finished", () => {
        const { value: r, dispose } = inRoot(() => createPaneReadiness());
        const done = r.gate("only");
        done();
        expect(r.phase()).toBe("revealing");
        expect(r.isLoading()).toBe(true); // still covered during the fade

        r.revealComplete();
        expect(r.phase()).toBe("live");
        expect(r.isLoading()).toBe(false);
        dispose();
    });

    it("is idempotent — completing the same gate twice does not release another", () => {
        const { value: r, dispose } = inRoot(() => createPaneReadiness());
        const a = r.gate("a");
        r.gate("b");
        a();
        a();
        a();
        expect(r.phase()).toBe("assembling");
        expect(r.pendingGates()).toEqual(["b"]);
        dispose();
    });

    /**
     * THE behaviour-preservation test, and the one that matters most.
     *
     * The code this replaces waited indefinitely for its conditions. A slow
     * persisted-session pane (large transcript replay, auth settling, subagent
     * backfill) is the legitimate slow case AND the one the cover exists for, so
     * force-revealing it after N seconds would expose exactly the half-assembled
     * pane this consolidation eliminates. Exercises the DEFAULT — no override —
     * because that is what every real call site uses. (reagent P1 on #3462.)
     */
    it("by default never force-reveals, however long a gate takes", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ label: "block:slow" }));
        const history = r.gate("history");
        r.gate("auth");

        vi.advanceTimersByTime(10 * 60 * 1000); // ten minutes
        expect(r.phase()).toBe("assembling"); // still covered, as before
        expect(r.pendingGates().sort()).toEqual(["auth", "history"]);

        history();
        expect(r.phase()).toBe("assembling"); // auth still outstanding
        errSpy.mockRestore();
        dispose();
    });

    it("warns loudly about stuck gates without revealing them away", () => {
        const onTimeout = vi.fn();
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ warnAfterMs: 5000, label: "block:abc", onTimeout })
        );
        r.gate("history");
        r.gate("never-completes");

        vi.advanceTimersByTime(5001);

        expect(onTimeout).toHaveBeenCalledWith(expect.arrayContaining(["history", "never-completes"]));
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("never-completes"));
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("cover stays up"));
        expect(r.phase()).toBe("assembling"); // warned, NOT revealed
        errSpy.mockRestore();
        dispose();
    });

    it("force-reveals only when a caller explicitly opts in via revealTimeoutMs", () => {
        const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ revealTimeoutMs: 5000, label: "block:bounded" })
        );
        r.gate("never-completes");

        vi.advanceTimersByTime(5001);
        expect(r.phase()).toBe("revealing");
        expect(warnSpy).toHaveBeenCalledWith(expect.stringContaining("Forcing reveal"));
        warnSpy.mockRestore();
        dispose();
    });

    /**
     * A forced reveal is the caller's configured bound doing its job, so it
     * must not surface as a host-log error. On every restart each restored
     * agent pane re-runs its cold launch flow (CLI resolve + auth check)
     * alongside all the others; the CLI resolve alone outlives the 1.5 s
     * agent bound, so the auth gate is routinely still pending when the
     * bound fires — and reports a moment later, once the pane is already
     * revealed and the release is a no-op. Logged at error level, this
     * surfaced every routine restart as ~8 host-log ERRORs (2026-11-08;
     * identical after the 0.60.18 and 0.60.21 upgrades).
     */
    it("logs a forced reveal at warn level, not error", () => {
        const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ revealTimeoutMs: 1500, label: "block:restore" })
        );
        r.gate("auth");

        vi.advanceTimersByTime(1501);
        expect(r.phase()).toBe("revealing");
        // The wording states what is true at reveal time — the gate is
        // still pending — not that it "never reported": it usually does,
        // just too late to matter.
        expect(warnSpy).toHaveBeenCalledWith(expect.stringContaining("gate(s) still pending: auth"));
        expect(errSpy).not.toHaveBeenCalled();
        warnSpy.mockRestore();
        errSpy.mockRestore();
        dispose();
    });

    /**
     * The warn and reveal deadlines are INDEPENDENT. An earlier revision armed a
     * single timer at `Math.min(warnAfterMs, revealTimeoutMs)` and force-revealed
     * whenever it fired, so a caller asking for a 20s hard bound got revealed at
     * the 8s default warn instead — a silent violation of the bound it requested.
     * Only `revealTimeoutMs < warnAfterMs` was covered, which is why it survived.
     * (reagent P1 on #3462, round 2.)
     */
    it("honours a revealTimeoutMs LONGER than warnAfterMs", () => {
        const onTimeout = vi.fn();
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ warnAfterMs: 8000, revealTimeoutMs: 20000, label: "block:slow", onTimeout })
        );
        r.gate("history");

        vi.advanceTimersByTime(8001); // warn deadline only
        expect(onTimeout).toHaveBeenCalledTimes(1);
        expect(r.phase()).toBe("assembling"); // warned, NOT revealed at 8s
        // The genuinely-stuck warn deadline stays at error level.
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("cover stays up"));

        vi.advanceTimersByTime(11000); // still short of 20s
        expect(r.phase()).toBe("assembling");

        vi.advanceTimersByTime(1001); // now past the caller's bound
        expect(r.phase()).toBe("revealing");
        expect(warnSpy).toHaveBeenCalledWith(expect.stringContaining("Forcing reveal"));
        errSpy.mockRestore();
        warnSpy.mockRestore();
        dispose();
    });

    it("warns once, not once per gate registered after the deadline", () => {
        const onTimeout = vi.fn();
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ warnAfterMs: 5000, onTimeout }));
        r.gate("history");
        vi.advanceTimersByTime(5001);
        expect(onTimeout).toHaveBeenCalledTimes(1);

        r.gate("late"); // must not re-arm the deadline
        vi.advanceTimersByTime(60000);
        expect(onTimeout).toHaveBeenCalledTimes(1);
        errSpy.mockRestore();
        dispose();
    });

    it("does not warn once every gate completed in time", () => {
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ warnAfterMs: 5000, onTimeout }));
        const done = r.gate("history");
        done();
        vi.advanceTimersByTime(10000);
        expect(onTimeout).not.toHaveBeenCalled();
        expect(r.phase()).toBe("revealing");
        dispose();
    });

    /**
     * A dependency that shows up after the pane is already visible must not yank
     * the cover back over content the user is reading.
     */
    it("ignores a gate registered after the pane has revealed", () => {
        const { value: r, dispose } = inRoot(() => createPaneReadiness());
        r.gate("first")();
        expect(r.phase()).toBe("revealing");

        const late = r.gate("late-arrival");
        expect(r.phase()).toBe("revealing");
        expect(r.pendingGates()).toEqual([]);
        late(); // must not throw or regress the phase
        expect(r.phase()).toBe("revealing");
        dispose();
    });

    it("clears its timeout on dispose so a closed pane cannot fire it", () => {
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ warnAfterMs: 1000, onTimeout }));
        r.gate("history");
        dispose();
        vi.advanceTimersByTime(5000);
        expect(onTimeout).not.toHaveBeenCalled();
    });
});

// ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30 section 9: a cover holds its
// pane's content until it's gone, and skips the fade nobody would see in a
// hidden tab.
describe("createPaneReadiness content hold", () => {
    it("holds the block's content until the cover goes live, then releases it", async () => {
        const { paneContentSettled, registerPaneMounted, trackPaneContent } = await import("./pane-content-holds");
        const unmount = registerPaneMounted("blk-hold");
        const untrack = trackPaneContent("blk-hold");
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ holdFor: "blk-hold" }));
        const done = r.gate("data");
        expect(paneContentSettled("blk-hold")).toBe(false);
        done();
        expect(r.phase()).toBe("revealing");
        expect(paneContentSettled("blk-hold")).toBe(false);
        r.revealComplete();
        expect(paneContentSettled("blk-hold")).toBe(true);
        dispose();
        unmount();
        untrack();
    });

    it("goes straight to live when hidden, releasing the hold without a fade", async () => {
        const { paneContentSettled, registerPaneMounted, trackPaneContent } = await import("./pane-content-holds");
        const unmount = registerPaneMounted("blk-hidden");
        const untrack = trackPaneContent("blk-hidden");
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ holdFor: "blk-hidden", hidden: () => true }));
        r.gate("data")();
        expect(r.phase()).toBe("live");
        expect(paneContentSettled("blk-hidden")).toBe(true);
        dispose();
        unmount();
        untrack();
    });

    it("releases the hold if the pane is disposed while still assembling", async () => {
        const { paneContentSettled, registerPaneMounted, trackPaneContent } = await import("./pane-content-holds");
        const unmount = registerPaneMounted("blk-gone");
        const untrack = trackPaneContent("blk-gone");
        const { value: r, dispose } = inRoot(() => createPaneReadiness({ holdFor: "blk-gone" }));
        r.gate("never");
        dispose();
        expect(paneContentSettled("blk-gone")).toBe(true);
        unmount();
        untrack();
    });
});

describe("createPaneReadiness tab-turn gate", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("refuses to arm after disposal: releasing a gate on a closed pane arms no warn timer", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        let releaseA!: () => void;
        const { dispose } = inRoot(() => {
            const r = createPaneReadiness({ label: "block:closed", onTimeout });
            releaseA = r.gate("a");
            r.gate("b");
            return r;
        });

        // Pane is closed while assembling
        dispose();

        // Late release arrives after disposal (e.g. async auth callback)
        releaseA();

        // 60s passes: must not arm or log an error
        vi.advanceTimersByTime(60_000);
        expect(errSpy).not.toHaveBeenCalled();
        expect(onTimeout).not.toHaveBeenCalled();

        errSpy.mockRestore();
    });

    it("refuses to arm after disposal: releasing a gate on a closed pane arms no reveal timer", () => {
        const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        let releaseA!: () => void;
        const { dispose } = inRoot(() => {
            const r = createPaneReadiness({ revealTimeoutMs: 1500, label: "block:closed-agent", onTimeout });
            releaseA = r.gate("a");
            r.gate("b");
            return r;
        });

        // Pane is closed while assembling
        dispose();

        // Late release arrives after disposal
        releaseA();

        // 60s passes: must not arm or log a warning or force reveal
        vi.advanceTimersByTime(60_000);
        expect(warnSpy).not.toHaveBeenCalled();
        expect(errSpy).not.toHaveBeenCalled();
        expect(onTimeout).not.toHaveBeenCalled();

        warnSpy.mockRestore();
        errSpy.mockRestore();
    });

    it("honours revealTimeoutMs: only tab-turn pending gives no forced reveal; reveal comes 1.5 s after tab opens", () => {
        const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ revealTimeoutMs: 1500, label: "block:agent-tab", onTimeout })
        );
        const releaseTurn = r.gate("tab-turn");

        // 60s passes while tab-turn is the only gate pending: no forced reveal
        vi.advanceTimersByTime(60_000);
        expect(r.phase()).toBe("assembling");
        expect(warnSpy).not.toHaveBeenCalled();
        expect(onTimeout).not.toHaveBeenCalled();

        // Tab opens, releasing tab-turn, while another gate (e.g. slow history) is pending
        r.gate("slow-history");
        releaseTurn();
        expect(r.phase()).toBe("assembling");
        expect(r.pendingGates()).toEqual(["slow-history"]);

        // 1499ms after tab opened: still assembling, no reveal yet
        vi.advanceTimersByTime(1499);
        expect(r.phase()).toBe("assembling");
        expect(warnSpy).not.toHaveBeenCalled();

        // At 1500ms after tab opened: revealTimeoutMs triggers forced reveal
        vi.advanceTimersByTime(2);
        expect(r.phase()).toBe("revealing");
        expect(warnSpy).toHaveBeenCalledTimes(1);
        expect(warnSpy).toHaveBeenCalledWith(expect.stringContaining("Forcing reveal"));
        expect(onTimeout).toHaveBeenCalledWith(["slow-history"]);

        warnSpy.mockRestore();
        dispose();
    });

    it("never opened for 60 s logs nothing", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ label: "block:hidden", onTimeout })
        );
        const releaseContent = r.gate("content");
        r.gate("tab-turn");

        // Content loads in 50ms, leaving only tab-turn pending
        vi.advanceTimersByTime(50);
        releaseContent();
        expect(r.pendingGates()).toEqual(["tab-turn"]);

        // Tab was never opened: 60s passes without any error logged
        vi.advanceTimersByTime(60_000);
        expect(errSpy).not.toHaveBeenCalled();
        expect(onTimeout).not.toHaveBeenCalled();
        expect(r.phase()).toBe("assembling");

        errSpy.mockRestore();
        dispose();
    });

    it("opened later and ready logs nothing", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ label: "block:hidden", onTimeout })
        );
        const releaseContent = r.gate("content");
        const releaseTurn = r.gate("tab-turn");

        // Content loads in 50ms
        vi.advanceTimersByTime(50);
        releaseContent();

        // 30s pass while unopened
        vi.advanceTimersByTime(30_000);
        expect(errSpy).not.toHaveBeenCalled();

        // User switches to tab 30s later; tab gets its turn and paints
        releaseTurn();
        expect(r.pendingGates()).toEqual([]);
        expect(r.phase()).toBe("revealing");

        // Further time passes; no error ever logged
        vi.advanceTimersByTime(30_000);
        expect(errSpy).not.toHaveBeenCalled();
        expect(onTimeout).not.toHaveBeenCalled();

        errSpy.mockRestore();
        dispose();
    });

    it("opened later and stuck logs once after 8 s", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ label: "block:hidden", onTimeout })
        );
        const releaseTurn = r.gate("tab-turn");

        // Unopened for 30s: logs nothing
        vi.advanceTimersByTime(30_000);
        expect(errSpy).not.toHaveBeenCalled();

        // Tab opens at 30s, releasing tab-turn; a body dependency registers and hangs
        r.gate("hung-body-gate");
        releaseTurn();
        expect(r.pendingGates()).toEqual(["hung-body-gate"]);

        // Clock starts when the tab gets its turn: short of 8s, no error yet
        vi.advanceTimersByTime(7999);
        expect(errSpy).not.toHaveBeenCalled();
        expect(onTimeout).not.toHaveBeenCalled();

        // At 8s after tab opened, logs once naming hung-body-gate
        vi.advanceTimersByTime(2);
        expect(errSpy).toHaveBeenCalledTimes(1);
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("hung-body-gate"));
        expect(onTimeout).toHaveBeenCalledWith(["hung-body-gate"]);

        // Does not log repeatedly
        vi.advanceTimersByTime(20_000);
        expect(errSpy).toHaveBeenCalledTimes(1);

        errSpy.mockRestore();
        dispose();
    });

    it("a pane in a visible tab works as today", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ label: "block:visible", onTimeout })
        );
        const releaseTurn = r.gate("tab-turn");
        r.gate("stuck-content");

        // In a visible tab, tab-turn releases quickly after 2 rAFs (~32ms)
        vi.advanceTimersByTime(32);
        releaseTurn();
        expect(r.pendingGates()).toEqual(["stuck-content"]);

        // 8s after mount, logs once
        vi.advanceTimersByTime(8000 - 32);
        expect(errSpy).toHaveBeenCalledTimes(1);
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("stuck-content"));
        expect(onTimeout).toHaveBeenCalledWith(["stuck-content"]);

        errSpy.mockRestore();
        dispose();
    });

    it("a pane with another gate stuck while hidden logs after 8 s naming both gates", () => {
        const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        const onTimeout = vi.fn();
        const { value: r, dispose } = inRoot(() =>
            createPaneReadiness({ label: "block:hidden", onTimeout })
        );
        r.gate("content");
        r.gate("tab-turn");

        // Both content and tab-turn are pending; because content is not tab-turn,
        // it is genuinely stuck after 8s and logs naming both
        vi.advanceTimersByTime(8001);
        expect(errSpy).toHaveBeenCalledTimes(1);
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("content"));
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("tab-turn"));
        expect(onTimeout).toHaveBeenCalledWith(expect.arrayContaining(["content", "tab-turn"]));

        errSpy.mockRestore();
        dispose();
    });
});
