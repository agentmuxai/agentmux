// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Unit tests for working row model helpers: CANCELLABLE_LAUNCH_PHASES and leadInText. */

import { describe, expect, it } from "vitest";
import type { TurnLedger, TurnTrigger } from "@/app/store/agent-pane-state/turn-ledger";
import { TRIGGER_LEAD_IN_MS } from "../turn-trigger-text";
import {
    CANCELLABLE_LAUNCH_PHASES,
    leadInText,
    type AgentWorkingRowProps,
} from "./working-row-model";

function makeLedger(opts: {
    active?: boolean;
    startedAtMs?: number;
    trigger?: TurnTrigger | null;
}): TurnLedger {
    return {
        turnId: 1,
        seq: 1,
        origin: null,
        trigger: opts.trigger ?? null,
        absorbed: [],
        startedAtMs: opts.startedAtMs ?? 10_000,
        passes: 1,
        active: opts.active ?? true,
        inputs: 0,
        countedPasses: 0,
        outputTokens: 0,
        costUsd: 0,
        modelCalls: 0,
        toolCalls: 0,
        endedAtMs: null,
        lastPassEndedAtMs: null,
        lastPassOutcome: null,
    } as unknown as TurnLedger;
}

describe("CANCELLABLE_LAUNCH_PHASES", () => {
    it("contains exactly the five expected pre-authUrl / login waiting phases", () => {
        expect(CANCELLABLE_LAUNCH_PHASES).toBeInstanceOf(Set);
        expect(CANCELLABLE_LAUNCH_PHASES.size).toBe(5);
        expect(CANCELLABLE_LAUNCH_PHASES.has("first-login")).toBe(true);
        expect(CANCELLABLE_LAUNCH_PHASES.has("auth-expired")).toBe(true);
        expect(CANCELLABLE_LAUNCH_PHASES.has("waiting-for-login-link")).toBe(true);
        expect(CANCELLABLE_LAUNCH_PHASES.has("opening-login-terminal")).toBe(true);
        expect(CANCELLABLE_LAUNCH_PHASES.has("waiting-for-login-completion")).toBe(true);
    });

    it("does not contain non-cancellable or post-auth phases", () => {
        expect(CANCELLABLE_LAUNCH_PHASES.has("connected")).toBe(false);
        expect(CANCELLABLE_LAUNCH_PHASES.has("not-started")).toBe(false);
        expect(CANCELLABLE_LAUNCH_PHASES.has("auth-url")).toBe(false);
        expect(CANCELLABLE_LAUNCH_PHASES.has("launching")).toBe(false);
        expect(CANCELLABLE_LAUNCH_PHASES.has("failed")).toBe(false);
    });
});

describe("leadInText", () => {
    it("returns null if turnLedger is missing or null", () => {
        expect(leadInText({ loading: true } as AgentWorkingRowProps, 10_000)).toBeNull();
        expect(leadInText({ loading: true, turnLedger: null } as AgentWorkingRowProps, 10_000)).toBeNull();
        expect(leadInText({ loading: true, turnLedger: undefined } as AgentWorkingRowProps, 10_000)).toBeNull();
    });

    it("returns null if turn is not open", () => {
        const trigger: TurnTrigger = { kind: "agent", from: "AgentX", external: true };
        const ledger = makeLedger({ active: false, startedAtMs: 10_000, trigger });
        // ended turn without settling window is not open
        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, 10_500)).toBeNull();
    });

    it("returns null if elapsed time has reached or exceeded TRIGGER_LEAD_IN_MS", () => {
        const startedAtMs = 10_000;
        const trigger: TurnTrigger = { kind: "agent", from: "AgentX", external: true };
        const ledger = makeLedger({ active: true, startedAtMs, trigger });

        // Exactly at lead-in limit
        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + TRIGGER_LEAD_IN_MS)).toBeNull();
        // Past lead-in limit
        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + TRIGGER_LEAD_IN_MS + 1)).toBeNull();
        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + 5_000)).toBeNull();
    });

    it("returns leadInText for external agent trigger within lead-in window", () => {
        const startedAtMs = 10_000;
        const trigger: TurnTrigger = { kind: "agent", from: "AgentX", external: true };
        const ledger = makeLedger({ active: true, startedAtMs, trigger });

        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs)).toBe("↳ jekt from AgentX");
        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + 1_500)).toBe("↳ jekt from AgentX");
        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + TRIGGER_LEAD_IN_MS - 1)).toBe("↳ jekt from AgentX");
    });

    it("handles external agent trigger with null sender", () => {
        const startedAtMs = 10_000;
        const trigger: TurnTrigger = { kind: "agent", from: null, external: true };
        const ledger = makeLedger({ active: true, startedAtMs, trigger });

        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + 100)).toBe("↳ jekt from another agent");
    });

    it("returns leadInText for other external trigger kinds", () => {
        const startedAtMs = 10_000;
        const nowMs = startedAtMs + 500;

        // service
        const tService: TurnTrigger = { kind: "service", from: "github", external: true };
        expect(leadInText({ loading: true, turnLedger: makeLedger({ active: true, startedAtMs, trigger: tService }) } as AgentWorkingRowProps, nowMs)).toBe("↳ github");

        // schedule with name
        const tSchedNamed: TurnTrigger = { kind: "schedule", from: "nightly-sync", external: true };
        expect(leadInText({ loading: true, turnLedger: makeLedger({ active: true, startedAtMs, trigger: tSchedNamed }) } as AgentWorkingRowProps, nowMs)).toBe("↳ nightly-sync");

        // schedule cron fallback
        const tSchedCron: TurnTrigger = { kind: "schedule", from: "cron", external: true };
        expect(leadInText({ loading: true, turnLedger: makeLedger({ active: true, startedAtMs, trigger: tSchedCron }) } as AgentWorkingRowProps, nowMs)).toBe("↳ scheduled run");

        // task
        const tTask: TurnTrigger = { kind: "task", from: "CI Check", external: true };
        expect(leadInText({ loading: true, turnLedger: makeLedger({ active: true, startedAtMs, trigger: tTask }) } as AgentWorkingRowProps, nowMs)).toBe("↳ CI Check");

        // supervisor
        const tSuper: TurnTrigger = { kind: "supervisor", from: null, external: true };
        expect(leadInText({ loading: true, turnLedger: makeLedger({ active: true, startedAtMs, trigger: tSuper }) } as AgentWorkingRowProps, nowMs)).toBe("↳ the Supervisor kept it going");
    });

    it("returns null for non-external triggers even within the time window", () => {
        const startedAtMs = 10_000;
        const trigger: TurnTrigger = { kind: "user", from: null, external: false };
        const ledger = makeLedger({ active: true, startedAtMs, trigger });

        expect(leadInText({ loading: true, turnLedger: ledger } as AgentWorkingRowProps, startedAtMs + 500)).toBeNull();
    });

    it("returns null if trigger is null or unrecognized kind", () => {
        const startedAtMs = 10_000;
        const ledgerNullTrigger = makeLedger({ active: true, startedAtMs, trigger: null });
        expect(leadInText({ loading: true, turnLedger: ledgerNullTrigger } as AgentWorkingRowProps, startedAtMs + 500)).toBeNull();

        const tUnknown: TurnTrigger = { kind: "unknown" as any, from: "xyz", external: true };
        const ledgerUnknown = makeLedger({ active: true, startedAtMs, trigger: tUnknown });
        expect(leadInText({ loading: true, turnLedger: ledgerUnknown } as AgentWorkingRowProps, startedAtMs + 500)).toBeNull();
    });
});
