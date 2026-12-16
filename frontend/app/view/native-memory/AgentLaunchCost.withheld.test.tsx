// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import type { LaunchCost } from "@/types/rpc/LaunchCost";
import { AgentLaunchCost } from "./AgentLaunchCost";

const part = (kind: string, name: string, tokens: number, via = "startup_file") => ({
    kind,
    name,
    tokens_est: tokens,
    size_bytes: tokens * 4,
    lines: 1,
    via,
});

const cost = (withheld?: ReturnType<typeof part>[]): LaunchCost =>
    ({
        agent_id: "a",
        provider: "dsh",
        startup_file: "AGENTS.md",
        delivered_by_file: true,
        parts: [part("operator_config", "Operator Config", 4000)],
        total_tokens_est: 4000,
        ...(withheld ? { withheld } : {}),
    }) as LaunchCost;

afterEach(cleanup);

describe("AgentLaunchCost, a limited agent", () => {
    it("lists the Global Memory entries it was not given, and says why", () => {
        render(() => <AgentLaunchCost cost={cost([part("withheld", "Alpha", 300, "not_marked_for_limited"), part("withheld", "Beta", 90, "not_marked_for_limited")])} window={null} />);
        const box = screen.getByTestId("agent-launch-cost-withheld");
        expect(box.textContent).toContain("2 Global Memory entries are not marked for limited providers");
        expect(Array.from(box.querySelectorAll("li")).map((li) => li.textContent)).toEqual(["Alpha", "Beta"]);
    });

    it("says it in the singular for one entry", () => {
        render(() => <AgentLaunchCost cost={cost([part("withheld", "Alpha", 300, "not_marked_for_limited")])} window={null} />);
        expect(screen.getByTestId("agent-launch-cost-withheld").textContent).toContain("1 Global Memory entry is not marked");
    });

    it("shows nothing for an agent that was given everything, or from an older srv that sends no list", () => {
        render(() => <AgentLaunchCost cost={cost([])} window={null} />);
        expect(screen.queryByTestId("agent-launch-cost-withheld")).toBeNull();
        cleanup();
        render(() => <AgentLaunchCost cost={cost()} window={null} />);
        expect(screen.queryByTestId("agent-launch-cost-withheld")).toBeNull();
    });
});
