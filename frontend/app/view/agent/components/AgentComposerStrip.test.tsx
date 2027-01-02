// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Coverage for the Tier 3 predictive-countdown addition
 * (docs/specs/SPEC_COMPACTION_DETECTION_AND_HANDLING_2026_07_31.md §7) —
 * explicit "~Nk to auto-compact" text, surfaced inline once the fill level
 * reaches the mid band, escalating visually at the critical band. Not a
 * full component smoke test — AgentComposerStrip's other zones (controls,
 * turn/session stats, Shell toggle) are exercised elsewhere; this file is
 * scoped to the countdown behavior this change actually adds.
 */

import { cleanup, render, screen } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AgentComposerStrip } from "./AgentComposerStrip";
import { HELD_ACCOUNT_MS } from "./composer-first-draw";
import type { ContextCompactedNode } from "../../../agent-model/types";

// AgentRuntimeDropup (rendered via showControls()) imports this — same mock
// AgentRuntimeDropup.test.tsx uses; only exercised by the reagent P1
// regression test below, which opens that dropdown.
vi.mock("../runtime-apply", () => ({
    applyRuntimeChange: vi.fn().mockResolvedValue(undefined),
}));

afterEach(() => {
    cleanup();
});

const baseProps = {
    logOpen: false,
    onToggleLog: () => {},
    // The countdown is Claude-only (compactionThreshold() hard-codes
    // Claude Code's own auto-compact buffer) — most tests below want it
    // enabled; the provider-gating test overrides this explicitly.
    providerId: "claude",
};

// SPEC_COMPOSER_STRIP_DROP_CENTER_STATS_2026_08_31.md: the centered stats
// zone (token/elapsed readout) duplicated AgentWorkingRow's "Worked" row
// and was removed. Guards against the props/content being silently
// reintroduced later.
describe("AgentComposerStrip — no centered stats zone content (SPEC_COMPOSER_STRIP_DROP_CENTER_STATS_2026_08_31.md)", () => {
    it("never renders .agent-composer-strip-stats while loading", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} loading={true} />
        ));
        expect(container.querySelector(".agent-composer-strip-stats")).toBeNull();
    });

    it("never renders .agent-composer-strip-stats while idle", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} loading={false} />
        ));
        expect(container.querySelector(".agent-composer-strip-stats")).toBeNull();
    });
});

describe("AgentComposerStrip — the context reading and where it comes from", () => {
    it("a provider with no context reading still gets the session popover once a turn reported totals", () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                providerId="codex"
                contextTokens={null}
                sessionTotals={{ input_tokens: 90_000, output_tokens: 3_000 }}
            />
        ));
        expect(screen.getByRole("button", { name: "session" })).toBeTruthy();
    });

    it("no reading and no totals on another provider: no slot", () => {
        render(() => <AgentComposerStrip {...baseProps} providerId="codex" contextTokens={null} />);
        expect(screen.queryByRole("button", { name: "session" })).toBeNull();
    });

    it("uses the short context hover note", () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={300_000}
                contextWindow={1_000_000}
                contextNote="Window reported by the CLI for claude-sonnet-5-5."
            />
        ));
        const reading = screen.getByRole("button", { name: "300k / 1.0m" });
        expect(reading.getAttribute("title")).toBe("Context size, click for details");
    });

    it("uses the same short hover note when the window is unknown", () => {
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={300_000} contextWindow={undefined} contextNote="Window not known for some-model." />
        ));
        const reading = screen.getByRole("button", { name: "300k ctx" });
        expect(reading.getAttribute("title")).toBe("Context size, click for details");
    });
});

describe("AgentComposerStrip — the CLI's own auto-compact point", () => {
    it("counts down to the threshold the CLI reports, and says so", () => {
        // CLAUDE_CODE_AUTO_COMPACT_WINDOW=300000: the CLI compacts at 267k, not 967k.
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={210_000}
                contextWindow={1_000_000}
                autoCompact={{ kind: "at", tokens: 267_000, source: "reported" }}
            />
        ));
        expect(screen.getByText(/~57k to auto-compact/)).toBeInTheDocument();
        const reading = screen.getByRole("button", { name: "210k / 1.0m" });
        expect(reading.getAttribute("title")).toMatch(/^Context size, click for details/);
        expect(reading.className).toMatch(/agent-composer-strip-ctx--high/);
    });

    it("shows no countdown when auto-compaction is off, and explains it in the panel", async () => {
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={900_000} contextWindow={1_000_000} autoCompact={{ kind: "off" }} />
        ));
        expect(screen.queryByText(/to auto-compact/)).toBeNull();
        const reading = screen.getByRole("button", { name: "900k / 1.0m" });
        expect(reading.getAttribute("title")).toBe("Context size, click for details");
        expect(reading.className).toMatch(/agent-composer-strip-ctx--critical/);
        await userEvent.click(reading);
        expect(await screen.findByText(/Auto-compaction is off for this session/)).toBeInTheDocument();
    });
});

describe("AgentComposerStrip — Tier 3 predictive countdown", () => {
    it("renders no countdown text when the window is unknown", () => {
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={10_000} contextWindow={undefined} />
        ));
        expect(screen.queryByText(/to auto-compact/)).toBeNull();
    });

    it("renders no countdown text in the low band", () => {
        // compactionThreshold(200_000) = 167_000; 10_000 / 167_000 ≈ 6% — low band.
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={10_000} contextWindow={200_000} />
        ));
        expect(screen.queryByText(/to auto-compact/)).toBeNull();
    });

    it("renders explicit countdown text once the mid band is reached", () => {
        // threshold = 167_000; 50% of that ≈ 83_500 — mid band.
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={90_000} contextWindow={200_000} />
        ));
        expect(screen.getByText(/~77k to auto-compact/)).toBeInTheDocument();
    });

    it("does not apply the critical escalation class in the mid band", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={90_000} contextWindow={200_000} />
        ));
        expect(container.querySelector(".agent-composer-strip-ctx-countdown--critical")).toBeNull();
    });

    it("applies the critical escalation class once the critical band is crossed", () => {
        // threshold = 167_000; 90% of that ≈ 150_300 — critical band.
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={155_000} contextWindow={200_000} />
        ));
        expect(screen.getByText(/to auto-compact/)).toBeInTheDocument();
        expect(container.querySelector(".agent-composer-strip-ctx-countdown--critical")).not.toBeNull();
    });

    it("clamps the countdown at zero once past the threshold, never going negative", () => {
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={200_000} contextWindow={200_000} />
        ));
        expect(screen.getByText(/~0 to auto-compact/)).toBeInTheDocument();
    });

    it("the tooltip states this predicts auto-compaction only, not a manual /compact", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={90_000} contextWindow={200_000} />
        ));
        const countdownEl = container.querySelector(".agent-composer-strip-ctx-countdown");
        expect(countdownEl?.getAttribute("data-hover-tip")).toMatch(/manual \/compact can happen at any fill level/);
    });

    // Regression for Codex P2 on PR #2729: compactionThreshold() hard-codes
    // Claude Code's own ~33K auto-compact buffer. A non-Claude provider
    // that happens to report Claude-shaped message_start usage (e.g. a
    // muxcode-catalog entry) must not get an invented countdown against a
    // threshold that was never verified for it.
    it("suppresses the countdown for a non-Claude provider even in the critical band", () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                providerId="codex"
                contextTokens={155_000}
                contextWindow={200_000}
            />
        ));
        expect(screen.queryByText(/to auto-compact/)).toBeNull();
    });
});

describe("AgentComposerStrip — zone-assignment identity stability (reagent P1 on PR #2808)", () => {
    it("keeps the Mode/Model/Effort dropdown open when an unrelated slot's own state changes (e.g. the ctx slot appearing)", async () => {
        // Before this fix, <For> iterated the FRESH {key,side,render}
        // objects `slots()` allocates on every recompute — any unrelated
        // prop change (contextTokens here) gave every slot a brand-new
        // object identity, so <For> destroyed and recreated ALL of them,
        // including AgentRuntimeDropup (which owns its own `open` signal).
        // That silently closed this exact dropdown. `<For>` now iterates
        // stable string keys (see `slotByKey`'s doc comment in
        // AgentComposerStrip.tsx) — this test would fail against the old
        // behavior (aria-expanded resets to "false" after setContextTokens).
        const [contextTokens, setContextTokens] = createSignal<number | null>(null);
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                blockId="block-1"
                blockAtom={() => undefined}
                contextTokens={contextTokens()}
                contextWindow={200_000}
            />
        ));

        await userEvent.click(screen.getByRole("button", { name: /Runtime settings/i }));
        expect(screen.getByRole("button", { name: /Runtime settings/i }).getAttribute("aria-expanded")).toBe("true");

        setContextTokens(40_000);
        // Proves the update actually reached the DOM (the ctx slot is gated
        // on contextTokens) before trusting the assertion below —
        // otherwise a no-op re-render would make this test pass for the
        // wrong reason regardless of whether the underlying bug is fixed.
        await screen.findByText(/40k/i);

        // Deliberately RE-QUERIES rather than reusing the button reference
        // from before setContextTokens: if the fix regresses and the trigger
        // gets destroyed/recreated, the OLD (now-detached) node would still
        // report its last "aria-expanded=true" forever, making a reused
        // reference pass for the wrong reason regardless of the real bug.
        expect(screen.getByRole("button", { name: /Runtime settings/i }).getAttribute("aria-expanded")).toBe("true");
    });

    it("still updates ctx text live in place when contextTokens changes, despite the untrack() around the one-time render() call", async () => {
        // The untrack() fix above deliberately stops the OUTER slot lookup
        // from re-invoking render() on unrelated changes — this test guards
        // the other direction: it must NOT also break live reactivity
        // WITHIN a slot's own already-rendered JSX (ctx text needs to keep
        // updating every turn without the whole slot remounting).
        const [contextTokens, setContextTokens] = createSignal(90_000);
        render(() => (
            <AgentComposerStrip {...baseProps} contextTokens={contextTokens()} contextWindow={200_000} />
        ));

        expect(screen.getByText(/90k/i)).toBeInTheDocument();

        setContextTokens(120_000);
        await screen.findByText(/120k/i);

        expect(screen.queryByText(/90k/i)).not.toBeInTheDocument();
    });

    it("updates the open details panel when context and compaction signals change", async () => {
        const [contextTokens, setContextTokens] = createSignal(90_000);
        const [lastCompaction, setLastCompaction] = createSignal<ContextCompactedNode | null>(null);
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={contextTokens()}
                contextWindow={200_000}
                lastCompaction={lastCompaction()}
                blockId="block-1"
                blockAtom={() => undefined}
            />
        ));

        await userEvent.click(screen.getByRole("button", { name: /90k \/ 200k/i }));
        expect(screen.getByText(/90,000/)).toBeInTheDocument();

        setContextTokens(120_000);
        setLastCompaction({
            type: "context_compacted",
            id: "latest",
            tokensBefore: 120_000,
            tokensAfter: 8_000,
            contextAfter: 8_000,
            timestamp: Date.now(),
            source: "real",
            trigger: "auto",
        });

        const panel = await screen.findByRole("dialog", { name: /session stats/i });
        expect(panel).toHaveTextContent("120,000");
        expect(panel).toHaveTextContent("Last compaction");
        expect(panel).toHaveTextContent("8,000");
        expect(panel).not.toHaveTextContent("90,000 of");
    });
});

describe("AgentComposerStrip — interactive elements flush against the row edge", () => {
    // b must FOLLOW a in document order.
    const precedes = (a: Element, b: Element) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;

    // A button takes the outer end of whichever side its item is on. The item is moved between sides, not redrawn,
    // so the stylesheet orders it.
    it("orders the buttons to the outer end of their side", () => {
        const styles = readFileSync(join(__dirname, "../styles/_composer-strip.scss"), "utf8").replace(/\r\n/g, "\n");
        for (const [side, order] of [["left", "-1"], ["right", "1"]]) {
            const rule = new RegExp(
                `\\.agent-composer-strip-row-${side}\\s+\\.agent-composer-strip-slot-measure\\s+> :is\\([^)]*compact-btn, \\.agent-composer-strip-log-btn\\) \\{\\s+order: ${order};`,
            );
            expect(styles).toMatch(rule);
        }
    });

    it("orders a passive slot INSIDE an interactive one on the left side (auth inward of the runtime trigger)", () => {
        // auth is the strip's one remaining passive slot: the ctx slot went
        // interactive when its reading became the session-stats trigger
        // (SPEC_AGENT_SHELL_DRAWER_INFO_PANEL_2026_09_19.md §3.1), so this
        // property is now exercised on the left, where auth is pinned (Rev 9,
        // SPEC_COMPOSER_STRIP_AUTH_COMPACT_SIDE_STABILITY_2026_09_16.md)
        // alongside the interactive runtime trigger.
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} blockId="block-1" blockAtom={() => undefined} authStatus="authenticated" />
        ));
        const auth = container.querySelector(".agent-composer-strip-auth")!;
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(auth.closest(".agent-composer-strip-row-left")).not.toBeNull();
        expect(precedes(trigger, auth)).toBe(true);
    });

    it("still offers the session trigger when there is history but no context reading yet", () => {
        // ReAgent P1 on #3436: Archive/Export live behind this trigger. A
        // pane that has history but has not reported context usage — the
        // interrupted / resume-failed states — must not lose access to them.
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                blockId="block-1"
                blockAtom={() => ({ meta: { "session:line_count": 4200 } }) as never}
                contextTokens={null}
            />
        ));
        const trigger = container.querySelector(".agent-session-stats-trigger")!;
        expect(trigger).not.toBeNull();
        expect(trigger).toHaveTextContent("session");
    });

    it("renders no session trigger for a pane with neither a reading nor history", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} blockId="block-1" blockAtom={() => ({ meta: {} }) as never} contextTokens={null} />
        ));
        expect(container.querySelector(".agent-session-stats-trigger")).toBeNull();
    });

    it("keeps Shell the outermost element of the right edge, outside an interactive ctx slot", () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                authStatus="authenticated"
                agentMode="host"
                onCompact={() => {}}
                contextTokens={40_000}
                contextWindow={200_000}
            />
        ));
        const shell = screen.getByRole("button", { name: /Shell/i });
        const compact = screen.getByRole("button", { name: "Compact" });
        expect(precedes(compact, shell)).toBe(true);
    });

    it("keeps Shell on the right when it is all there is", () => {
        // No controls, no auth, no context: hostShell alone.
        render(() => <AgentComposerStrip logOpen={false} onToggleLog={() => {}} agentMode="host" />);
        const shell = screen.getByRole("button", { name: /Shell/i });
        expect(shell.closest(".agent-composer-strip-row-right")).not.toBeNull();
    });

});

/**
 * The sign-in chip names the account: its email, shortened to 22 characters
 * (composer-forms' middleTruncate), full address in the tooltip. The green dot
 * stays; without a recorded email it says the account is there and its email unknown.
 */
describe("AgentComposerStrip — sign-in chip shows the account email", () => {
    const chip = (container: HTMLElement) => container.querySelector(".agent-composer-strip-auth")!;

    it("shows the shortened email, with the full address in the tooltip, when signed in", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} authStatus="authenticated" authEmail="jonathan.ross@anthropic.com" />
        ));
        expect(chip(container)).toHaveTextContent("jonat…ss@anthropic.com");
        expect(chip(container)).not.toHaveTextContent("Logged in");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Signed in as jonathan.ross@anthropic.com");
        expect(chip(container).querySelector(".agent-composer-strip-auth-dot")).not.toBeNull();
        expect(chip(container).classList.contains("agent-composer-strip-auth--ok")).toBe(true);
    });

    it("an email that fits is shown whole", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} authStatus="authenticated" authEmail="alice@example.com" />
        ));
        expect(chip(container)).toHaveTextContent("alice@example.com");
    });

    it("says the email is unknown when none is recorded and the provider is not known", () => {
        const { container } = render(() => <AgentComposerStrip {...{ ...baseProps, providerId: undefined }} authStatus="authenticated" />);
        expect(chip(container)).toHaveTextContent("Account (email unknown)");
        expect(chip(container)).not.toHaveTextContent("Logged in");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Signed in to this agent's provider");
    });

    const key = { source: "cloud_key" as const, email: "sa@proj-a.iam.example.com", project: "proj-a" };

    it("shows the key's address for a run on a Google Cloud key, not the linked account's", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} providerId="agy" authStatus="authenticated" authEmail="linked@example.com" runIdentity={key} />
        ));
        expect(chip(container)).not.toHaveTextContent("linked@");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Signed in as sa@proj-a.iam.example.com (Google Cloud key, project proj-a)");
    });

    it("never stands a linked account's address in for a run whose address is unknown", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                providerId="agy"
                authStatus="authenticated"
                authEmail="linked@example.com"
                runIdentity={{ source: "cloud_sign_in", project: "proj-a" }}
            />
        ));
        expect(chip(container)).toHaveTextContent("Antigravity account (email unknown)");
        expect(chip(container).getAttribute("data-hover-tip")).toBe(
            "Runs on a Google Cloud sign-in, project proj-a. AgentMux could not read which address it is for."
        );
    });

    it("says 'Muse account (email unknown)' and why, for a provider whose address AgentMux reads but did not get", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} providerId="muse" authStatus="authenticated" />);
        expect(chip(container)).toHaveTextContent("Muse account (email unknown)");
        expect(chip(container)).not.toHaveTextContent("Logged in");
        expect(chip(container).getAttribute("data-hover-tip")).toContain("has not told AgentMux which address");
        expect(chip(container).querySelector(".agent-composer-strip-auth-dot")).not.toBeNull();
    });

    it("shows the address, not the unknown form, once a Muse account has one", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} providerId="muse" authStatus="authenticated" authEmail="me@example.com" />);
        expect(chip(container)).toHaveTextContent("me@example.com");
        expect(chip(container)).not.toHaveTextContent("email unknown");
    });

    it("shows an API key account by its name and the API mark, whole when it fits", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} authStatus="authenticated" authEmail="Work key · API" />);
        expect(chip(container)).toHaveTextContent("Work key · API");
        expect(chip(container)).not.toHaveTextContent("Logged in");
    });

    it("names the key and its mark for a switch waiting on the turn", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} authStatus="authenticated" authEmail="a@x.com" canSwitchAccount={true} onSwitchAccount={() => {}} pendingAccountLabel="Work key · API" />
        ));
        expect(chip(container)).toHaveTextContent("a@x.com → Work key · API");
    });

    it("never shows an email while signed out", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} authStatus="unauthenticated" authEmail="alice@example.com" />
        ));
        expect(chip(container)).toHaveTextContent("Not logged in");
        expect(chip(container)).not.toHaveTextContent("@");
    });
});

// The chip is a "switch account" link when signed in and another account of the
// same provider exists. A switch restarts the agent, so srv holds one asked for
// during a turn or a compaction until it ends, and the chip says where it is going.
// SPEC_COMPOSER_ACCOUNT_SWITCH_AND_JEKT_HEIGHT_CAP_2026_09_26.md Part A.
describe("AgentComposerStrip — sign-in chip switches account", () => {
    const chip = (container: HTMLElement) => container.querySelector(".agent-composer-strip-auth")!;
    const link = (container: HTMLElement) =>
        container.querySelector<HTMLButtonElement>("button.agent-composer-strip-auth-link");

    it("renders the email as a button that hands the click to onSwitchAccount", async () => {
        const onSwitchAccount = vi.fn();
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                authStatus="authenticated"
                authEmail="alice@example.com"
                canSwitchAccount={true}
                onSwitchAccount={onSwitchAccount}
            />
        ));
        const btn = link(container)!;
        expect(btn).not.toBeNull();
        expect(btn).toHaveTextContent("alice@example.com");
        expect(btn.getAttribute("aria-haspopup")).toBe("menu");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Signed in as alice@example.com. Click to switch account.");
        expect(chip(container).querySelector(".agent-composer-strip-auth-dot")).not.toBeNull();
        expect(chip(container).classList.contains("agent-composer-strip-auth--ok")).toBe(true);

        await userEvent.click(btn);
        expect(onSwitchAccount).toHaveBeenCalledTimes(1);
        expect(onSwitchAccount.mock.calls[0][0]).toBeInstanceOf(MouseEvent);
    });

    it("an account with no recorded email is a link too", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                authStatus="authenticated"
                canSwitchAccount={true}
                onSwitchAccount={() => {}}
            />
        ));
        expect(link(container)).toHaveTextContent("Claude account (email unknown)");
    });

    it("a container agent's chip shows its account and switches it although the sign-in is checked later", async () => {
        const onSwitchAccount = vi.fn();
        const props = { ...baseProps, authStatus: "unknown" as const, authEmail: "alice@example.com", canSwitchAccount: true, onSwitchAccount };
        const { container } = render(() => <AgentComposerStrip {...props} signInCheckedLater={true} />);
        expect(link(container)).toHaveTextContent("alice@example.com");
        // Nothing has confirmed the login, so it is neither green nor "Signed in as".
        expect(chip(container).className).not.toContain("--ok");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Account alice@example.com. Click to switch account.");
        await userEvent.click(link(container)!);
        expect(onSwitchAccount).toHaveBeenCalledTimes(1);
        // A host agent's unchecked sign-in still shows no chip, so the strip doesn't flash a colour.
        const host = render(() => <AgentComposerStrip {...props} />);
        expect(link(host.container)).toBeNull();
    });

    it("a container agent with no account linked yet still gets the chip, to pick one", async () => {
        const onSwitchAccount = vi.fn();
        const props = { ...baseProps, authStatus: "unknown" as const, canSwitchAccount: true, onSwitchAccount };
        const { container } = render(() => <AgentComposerStrip {...props} signInCheckedLater={true} />);
        expect(link(container)).toHaveTextContent("Account");
        expect(chip(container).className).not.toContain("--ok");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("No account linked yet. Click to switch account.");
        await userEvent.click(link(container)!);
        expect(onSwitchAccount).toHaveBeenCalledTimes(1);
    });

    it("stays plain text when there is no other account to switch to", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                authStatus="authenticated"
                authEmail="alice@example.com"
                canSwitchAccount={false}
                onSwitchAccount={() => {}}
            />
        ));
        expect(link(container)).toBeNull();
        expect(chip(container)).toHaveTextContent("alice@example.com");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Signed in as alice@example.com");
    });

    it("stays plain text when it could switch but has no handler", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                authStatus="authenticated"
                authEmail="alice@example.com"
                canSwitchAccount={true}
            />
        ));
        expect(link(container)).toBeNull();
    });

    it("is plain text, with the reason in the tooltip, while a turn is running", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                loading={true}
                authStatus="authenticated"
                authEmail="alice@example.com"
                canSwitchAccount={true}
                onSwitchAccount={() => {}}
            />
        ));
        // srv holds a switch asked for in a turn until the turn ends (agent.account.switch).
        expect(link(container)).not.toBeNull();
        expect(chip(container)).toHaveTextContent("alice@example.com");
        expect(chip(container).getAttribute("data-hover-tip")).toBe(
            "Signed in as alice@example.com. Click to switch account; it takes effect when the current turn ends."
        );
    });

    it("says where a queued switch is going", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                loading={true}
                authStatus="authenticated"
                authEmail="alice@example.com"
                pendingAccountLabel="bob@example.com"
                canSwitchAccount={true}
                onSwitchAccount={() => {}}
            />
        ));
        expect(chip(container)).toHaveTextContent("alice@example.com \u2192 bob@example.com");
        expect(chip(container).getAttribute("data-hover-tip")).toBe(
            "Signed in as alice@example.com. Switching to bob@example.com when this turn ends."
        );
    });

    it("counts down the agent's window to reach a safe point, and a click ends it instead of opening the picker", async () => {
        const onSwitchNow = vi.fn();
        const onSwitchAccount = vi.fn();
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                loading={true}
                authStatus="authenticated"
                authEmail="alice@example.com"
                pendingAccountLabel="bob@example.com"
                prepCountdown="waiting for Agent5 to reach a safe point · 24 s"
                onSwitchNow={onSwitchNow}
                canSwitchAccount={true}
                onSwitchAccount={onSwitchAccount}
            />
        ));
        expect(chip(container)).toHaveTextContent("alice@example.com → bob@example.com · 24 s");
        expect(chip(container).getAttribute("data-hover-tip")).toBe(
            "Signed in as alice@example.com. Switching to bob@example.com: waiting for Agent5 to reach a safe point · 24 s. Click to switch now."
        );
        await userEvent.click(link(container)!);
        expect(onSwitchNow).toHaveBeenCalledTimes(1);
        expect(onSwitchAccount).not.toHaveBeenCalled();
    });

    it("is still a link while a compaction is in progress", () => {
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                compacting={{ startedAt: 1 } as never}
                authStatus="authenticated"
                authEmail="alice@example.com"
                canSwitchAccount={true}
                onSwitchAccount={() => {}}
            />
        ));
        expect(link(container)).not.toBeNull();
    });

    it("stays a link when the turn ends", () => {
        const [loading, setLoading] = createSignal(true);
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                loading={loading()}
                authStatus="authenticated"
                authEmail="alice@example.com"
                canSwitchAccount={true}
                onSwitchAccount={() => {}}
            />
        ));
        expect(link(container)).not.toBeNull();
        setLoading(false);
        expect(link(container)).not.toBeNull();
    });

    it("signed out with a menu: the chip is a link that opens it", () => {
        const onSwitchAccount = vi.fn();
        const { container } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                authStatus="unauthenticated"
                canSwitchAccount={true}
                onSwitchAccount={onSwitchAccount}
            />
        ));
        expect(link(container)).not.toBeNull();
        expect(chip(container)).toHaveTextContent("Not logged in");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Not signed in — click to log in or switch account");
        link(container)!.click();
        expect(onSwitchAccount).toHaveBeenCalledTimes(1);
    });

    it("signed out with no menu is plain text", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} authStatus="unauthenticated" />);
        expect(link(container)).toBeNull();
        expect(chip(container)).toHaveTextContent("Not logged in");
        expect(chip(container).getAttribute("data-hover-tip")).toBe("Not signed in — click Log in to continue");
    });
});

// A Codex pane: the Mode · Model · Effort panel, and Compact once its thread
// exists. Codex reports no context reading, so Compact sits in the slot its
// session totals open, and srv compacts the thread on "/compact".
describe("AgentComposerStrip — a Codex pane gets the runtime panel and Compact", () => {
    const codex = (meta: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                providerId="codex"
                blockId="block-1"
                blockAtom={() => ({ meta }) as never}
                onCompact={() => {}}
                sessionTotals={{ input_tokens: 12_000, output_tokens: 300 }}
                {...extra}
            />
        ));

    it("shows the runtime panel and a Compact that works once the thread has an id", () => {
        codex({ "agent:sessionid": "01a1643d-1929-7ce3-a8da-8538c0ba661e" });
        expect(screen.getByRole("button", { name: /Runtime settings/i })).toBeInTheDocument();
        expect(screen.getByRole("button", { name: "Compact" })).toBeEnabled();
    });

    it("keeps Compact off before the first turn, and while a turn runs", () => {
        codex({});
        expect(screen.getByRole("button", { name: "Compact" })).toBeDisabled();
        cleanup();
        codex({ "agent:sessionid": "t1" }, { loading: true });
        expect(screen.getByRole("button", { name: "Compact" })).toBeDisabled();
    });

    it("offers no Compact in a container, where srv can't compact a Codex thread", () => {
        codex({ "agent:sessionid": "t1" }, { agentMode: "container" });
        expect(screen.queryByRole("button", { name: "Compact" })).toBeNull();
        expect(screen.getByRole("button", { name: /Runtime settings/i })).toBeInTheDocument();
    });

    it("gives neither to a provider without them", () => {
        render(() => (
            <AgentComposerStrip {...baseProps} providerId="gemini" blockId="block-1" blockAtom={() => ({ meta: {} }) as never} onCompact={() => {}} sessionTotals={{ input_tokens: 1, output_tokens: 1 }} />
        ));
        expect(screen.queryByRole("button", { name: /Runtime settings/i })).toBeNull();
        expect(screen.queryByRole("button", { name: "Compact" })).toBeNull();
    });
});

describe("AgentComposerStrip — the View eye (SPEC_AGENT_PANE_VERBOSITY_MODES_2026_10_29.md §4.5)", () => {
    it("is on the strip even while the pane shows everything, as an eye with no text", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} onOpenView={() => {}} viewChip={null} />);
        const eye = container.querySelector<HTMLElement>("[data-agent-view-chip]")!;
        expect(eye).not.toBeNull();
        expect(eye.textContent).toBe("");
        expect(eye.getAttribute("aria-label")).toBe("View");
        expect(eye.getAttribute("title")).toBe("View. What this pane shows: click to change");
        expect(eye.classList.contains("is-changed")).toBe(false);
    });

    it("is not drawn on a strip that has no way to open the popover", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} viewChip={null} />);
        expect(container.querySelector("[data-agent-view-chip]")).toBeNull();
    });

    it("names a view other than Full, is tinted for it, and opens the popover on a click", async () => {
        const onOpenView = vi.fn();
        const { container } = render(() => <AgentComposerStrip {...baseProps} onOpenView={onOpenView} viewChip="Replies · this pane" viewOpen={false} />);
        const eye = container.querySelector<HTMLElement>("[data-agent-view-chip]")!;
        expect(eye.textContent).toBe("");
        expect(eye.getAttribute("aria-label")).toBe("View: Replies · this pane");
        expect(eye.getAttribute("title")).toContain("Replies · this pane");
        expect(eye.classList.contains("is-changed")).toBe(true);
        expect(eye.getAttribute("aria-expanded")).toBe("false");
        await userEvent.click(eye);
        expect(onOpenView).toHaveBeenCalledTimes(1);
    });
});

describe("AgentComposerStrip — jump to the last message", () => {
    it("sits in the strip and runs the same action, and is absent when there is nothing to jump to", async () => {
        const onJumpPrevious = vi.fn();
        const shown = render(() => (
            <AgentComposerStrip {...baseProps} onOpenView={() => {}} showJumpPrevious={() => true} onJumpPrevious={onJumpPrevious} />
        ));
        const jump = shown.container.querySelector("button.agent-jump-last-message")!;
        const eye = shown.container.querySelector("[data-agent-view-chip]")!;
        expect(jump).not.toBeNull();
        expect(jump.getAttribute("aria-label")).toBe("Jump to your last message");
        expect(jump.compareDocumentPosition(eye) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        await userEvent.click(jump);
        expect(onJumpPrevious).toHaveBeenCalledTimes(1);
        shown.unmount();

        const hidden = render(() => (
            <AgentComposerStrip {...baseProps} onOpenView={() => {}} showJumpPrevious={() => false} onJumpPrevious={onJumpPrevious} />
        ));
        expect(hidden.container.querySelector("button.agent-jump-last-message")).toBeNull();
        expect(hidden.container.querySelector("[data-agent-view-chip]")).not.toBeNull();
    });

    it("stays, disabled, when the marked message is already the oldest", () => {
        const onJumpPrevious = vi.fn();
        const shown = render(() => (
            <AgentComposerStrip
                {...baseProps}
                onOpenView={() => {}}
                showJumpPrevious={() => true}
                jumpAtOldest={() => true}
                onJumpPrevious={onJumpPrevious}
            />
        ));
        const jump = shown.container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        const eye = shown.container.querySelector("[data-agent-view-chip]")!;
        expect(jump.getAttribute("aria-disabled")).toBe("true");
        expect(jump.getAttribute("aria-label")).toBe("No earlier message");
        expect(jump.compareDocumentPosition(eye) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        expect(eye.isConnected).toBe(true);
    });
});

describe("AgentComposerStrip — the context panel explains compactions", () => {
    const NOON = new Date(2026, 11, 5, 12, 5).getTime();
    const real = (over: Record<string, unknown> = {}) =>
        ({
            type: "context_compacted",
            id: "c1",
            tokensBefore: 267_000,
            tokensAfter: 5_000,
            contextAfter: 44_000,
            timestamp: NOON,
            source: "real",
            trigger: "auto",
            ...over,
        }) as never;
    const openDetails = async (extra: Record<string, unknown>) => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={210_000}
                contextWindow={1_000_000}
                autoCompact={{ kind: "at", tokens: 267_000, source: "reported" }}
                {...extra}
            />
        ));
        await userEvent.click(screen.getByRole("button", { name: "210k / 1.0m" }));
        return await screen.findByRole("dialog", { name: /session stats/i });
    };

    it("names the latest compaction: when, why, and the sizes before and after", async () => {
        const panel = await openDetails({ lastCompaction: real() });
        expect(panel).toHaveTextContent("Last compaction:");
        expect(panel).toHaveTextContent("auto-compaction");
        expect(panel).toHaveTextContent("From 267,000 to 44,000 tokens.");
    });

    it("calls a manual compaction a /compact, with no hedging about the CLI", async () => {
        const panel = await openDetails({ lastCompaction: real({ trigger: "manual" }) });
        expect(panel).toHaveTextContent("a /compact. From");
    });

    it("gives the summary's size when the context's own size after it is not known yet", async () => {
        const panel = await openDetails({ lastCompaction: real({ contextAfter: undefined }) });
        expect(panel).toHaveTextContent("The context was 267,000 tokens; the summary that replaced it was 5,000 tokens.");
    });

    it("reads an inferred compaction's sizes as the context before and after, with no trigger known", async () => {
        const panel = await openDetails({ lastCompaction: real({ source: "heuristic", trigger: undefined, contextAfter: undefined, tokensAfter: 41_000 }) });
        expect(panel).toHaveTextContent("found from a drop in the context size");
        expect(panel).toHaveTextContent("From 267,000 to 41,000 tokens");
    });

    it("says nothing about a last compaction when the conversation holds none", async () => {
        const panel = await openDetails({ lastCompaction: null });
        expect(panel).not.toHaveTextContent("No compaction yet");
        expect(panel).not.toHaveTextContent("Last compaction");
    });

    it("says nothing about compactions when the strip is not given the history", async () => {
        const panel = await openDetails({});
        expect(panel).not.toHaveTextContent("compaction yet");
        expect(panel).not.toHaveTextContent("Last compaction");
    });

    it("names the one running now, beside the last one that finished", async () => {
        const panel = await openDetails({ lastCompaction: real(), compacting: { trigger: "manual", startedAt: NOON } });
        expect(panel).toHaveTextContent("Compaction: running now (a /compact), started");
        expect(panel).toHaveTextContent("Last compaction:");
    });

    it("opens with the agent choosing its own moment to compact, at the real hint size", async () => {
        render(() => <AgentComposerStrip {...baseProps} contextTokens={210_000} contextWindow={1_000_000} />);
        await userEvent.click(screen.getByRole("button", { name: "210k / 1.0m" }));
        const panel = await screen.findByRole("dialog", { name: /session stats/i });
        expect(panel).toHaveTextContent(
            "the agent picks its own moment between tasks once the context passes 400,000 tokens"
        );
        expect(panel).toHaveTextContent("If it does not, compaction starts by itself at 967,000 tokens");
        const fallback = Array.from(panel.querySelectorAll(".agent-session-stats-context-line")).find((line) =>
            line.textContent?.includes("If it does not")
        );
        expect(fallback).not.toHaveClass("agent-session-stats-context-line--topic");
    });

    it("leaves the agent's own choice out when the hint would come after the CLI's own point, or the agent gets no hint", async () => {
        // 267k is below the 400k hint size: the CLI compacts first, so the agent never gets to choose.
        const early = await openDetails({});
        expect(early).not.toHaveTextContent("picks its own moment");
        expect(early).toHaveTextContent("Compaction: starts at 267,000 tokens");
        cleanup();
        render(() => <AgentComposerStrip {...baseProps} providerId="gemini" contextTokens={210_000} contextWindow={1_000_000} />);
        await userEvent.click(screen.getByRole("button", { name: "210k / 1.0m" }));
        const other = await screen.findByRole("dialog", { name: /session stats/i });
        expect(other).not.toHaveTextContent("picks its own moment");
    });

    it("keeps the provenance note with the context window", async () => {
        const panel = await openDetails({ lastCompaction: real(), contextNote: "Window reported by the CLI." });
        const text = panel.textContent ?? "";
        expect(text.indexOf("The conversation sent to the model on its latest call.")).toBeLessThan(
            text.indexOf("Window reported by the CLI.")
        );
        expect(text.indexOf("Window reported by the CLI.")).toBeLessThan(text.indexOf("Compaction:"));
    });
});

describe("AgentComposerStrip — the panel with no context reading", () => {
    it("still reports the compaction that just happened", async () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={null}
                sessionTotals={{ input_tokens: 90_000, output_tokens: 3_000 }}
                lastCompaction={
                    { type: "context_compacted", id: "c1", tokensBefore: 267_000, tokensAfter: 5_000, timestamp: Date.now(), source: "real", trigger: "manual" } as never
                }
            />
        ));
        await userEvent.click(screen.getByRole("button", { name: "session" }));
        const panel = await screen.findByRole("dialog", { name: /session stats/i });
        expect(panel).toHaveTextContent("Last compaction:");
        expect(panel).toHaveTextContent("a /compact. The context was");
        expect(panel).toHaveTextContent("the summary that replaced it was 5,000 tokens");
    });

    it("has no context hover when the strip is not given a context reading", () => {
        render(() => <AgentComposerStrip {...baseProps} contextTokens={null} sessionTotals={{ input_tokens: 90_000, output_tokens: 3_000 }} />);
        expect(screen.getByRole("button", { name: "session" })).not.toHaveAttribute("title");
    });

    it("keeps the context note when history is present without a last compaction", async () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={null}
                contextNote="Window served by the local model."
                lastCompaction={null}
                sessionTotals={{ input_tokens: 90_000, output_tokens: 3_000 }}
            />
        ));
        await userEvent.click(screen.getByRole("button", { name: "session" }));
        const panel = await screen.findByRole("dialog", { name: /session stats/i });
        expect(panel).toHaveTextContent("Window served by the local model.");
        expect(panel).not.toHaveTextContent("Last compaction");
    });

    it("keeps the context note when the reading is zero", async () => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={0}
                contextWindow={1_000_000}
                contextNote="Window served by the local model."
                sessionTotals={{ input_tokens: 90_000, output_tokens: 3_000 }}
            />
        ));
        await userEvent.click(screen.getByRole("button", { name: /session|0/ }));
        const panel = await screen.findByRole("dialog", { name: /session stats/i });
        expect(panel).toHaveTextContent("Window served by the local model.");
    });
});

describe("AgentComposerStrip — the hover names the agent as the cause of a compaction it scheduled itself", () => {
    const sentAt = Date.now() - 60_000;
    const manual = { type: "context_compacted", id: "c1", tokensBefore: 267_000, tokensAfter: 5_000, contextAfter: 44_000, timestamp: Date.now(), source: "real", trigger: "manual" } as never;
    const openDetails = async (meta: Record<string, unknown>) => {
        render(() => (
            <AgentComposerStrip
                {...baseProps}
                contextTokens={210_000}
                contextWindow={1_000_000}
                lastCompaction={manual}
                blockAtom={(() => ({ meta })) as never}
            />
        ));
        await userEvent.click(screen.getByRole("button", { name: "210k / 1.0m" }));
        return await screen.findByRole("dialog", { name: /session stats/i });
    };

    it("says the agent chose it when srv marked the pane", async () => {
        expect(await openDetails({ "agent:compact_by_agent": { at: sentAt } })).toHaveTextContent("the agent chose to compact (Agents compact)");
    });

    it("calls it a /compact when the pane carries no mark", async () => {
        expect(await openDetails({})).toHaveTextContent("a /compact.");
    });
});

describe("AgentComposerStrip — the account's place in the first frame after a reload", () => {
    const remember = (value: unknown, ageMs = 1000) =>
        sessionStorage.setItem("reload-memory:signin:held-block", JSON.stringify({ at: Date.now() - ageMs, value }));
    const chip = (container: HTMLElement) => container.querySelector(".agent-composer-strip-auth");
    const unseen = (container: HTMLElement) => chip(container)?.closest(".agent-composer-strip-slot-measure--unseen") != null;
    afterEach(() => sessionStorage.clear());

    it("keeps the room, unseen, while the sign-in check has not answered, and shows it when it has", () => {
        remember({ status: "authenticated", email: "alice@example.com" });
        const [status, setStatus] = createSignal<"unknown" | "authenticated">("unknown");
        const [email, setEmail] = createSignal<string | undefined>(undefined);
        const { container } = render(() => <AgentComposerStrip {...baseProps} blockId="held-block" authStatus={status()} authEmail={email()} />);
        expect(chip(container)).toHaveTextContent("alice@example.com");
        expect(unseen(container)).toBe(true);
        // The check has answered and the address is not in yet: the room is still kept, unseen.
        setStatus("authenticated");
        expect(unseen(container)).toBe(true);
        setEmail("alice@example.com");
        expect(chip(container)).toHaveTextContent("alice@example.com");
        expect(unseen(container)).toBe(false);
    });

    it("never shows the remembered address when the check answers otherwise, or another account is signed in", () => {
        remember({ status: "authenticated", email: "alice@example.com" });
        const [status, setStatus] = createSignal<"unknown" | "authenticated" | "unauthenticated">("unknown");
        const [email, setEmail] = createSignal<string | undefined>(undefined);
        const { container } = render(() => <AgentComposerStrip {...baseProps} blockId="held-block" authStatus={status()} authEmail={email()} />);
        setStatus("unauthenticated");
        expect(unseen(container)).toBe(false);
        expect(chip(container)?.textContent).toContain("Not logged in");
        expect(container.textContent).not.toContain("alice@example.com");
        setStatus("authenticated");
        setEmail("bob@example.com");
        expect(chip(container)).toHaveTextContent("bob@example.com");
        expect(container.textContent).not.toContain("alice@example.com");
    });

    it("keeps no room with nothing remembered, or something too old", () => {
        const fresh = render(() => <AgentComposerStrip {...baseProps} blockId="held-block" authStatus="unknown" />);
        expect(chip(fresh.container)).toBeNull();
        cleanup();
        remember({ status: "authenticated", email: null }, 60_000);
        const old = render(() => <AgentComposerStrip {...baseProps} blockId="held-block" authStatus="unknown" />);
        expect(chip(old.container)).toBeNull();
    });

    it("gives the room up when the check never answers", () => {
        vi.useFakeTimers();
        try {
            remember({ status: "authenticated", email: null });
            const { container } = render(() => <AgentComposerStrip {...baseProps} blockId="held-block" authStatus="unknown" />);
            expect(chip(container)).not.toBeNull();
            vi.advanceTimersByTime(HELD_ACCOUNT_MS + 1);
            expect(chip(container)).toBeNull();
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("AgentComposerStrip — the agent's role", () => {
    const blockWith = (meta: Record<string, unknown>) => () => ({ meta }) as unknown as Block;

    it("shows the role the pane's seat names, with its area", () => {
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} blockAtom={blockWith({ "agent:seat": { role: "leader", qualifier: "product" } })} />
        ));
        const tag = container.querySelector(".agent-composer-strip-seat");
        expect(tag?.textContent).toContain("Leader · product");
    });

    it("shows nothing for an agent with no seat", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} blockAtom={blockWith({})} />);
        expect(container.querySelector(".agent-composer-strip-seat")).toBeNull();
    });

    it("follows the seat when it is set or cleared while the pane is open", () => {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({});
        const { container } = render(() => (
            <AgentComposerStrip {...baseProps} blockAtom={() => ({ meta: meta() }) as unknown as Block} />
        ));
        const tag = () => container.querySelector(".agent-composer-strip-seat");
        setMeta({ "agent:seat": { role: "worker" } });
        expect(tag()?.textContent).toContain("Worker");
        setMeta({ "agent:seat": { role: "specialist", qualifier: "releases" } });
        expect(tag()?.textContent).toContain("Specialist · releases");
        setMeta({});
        expect(tag()).toBeNull();
    });
});
