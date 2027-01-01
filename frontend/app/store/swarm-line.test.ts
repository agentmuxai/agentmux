// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { META_AWAITING_BROWSER, META_AWAITING_CONFIRM } from "./agent-status";
import { describe, expect, it } from "vitest";
import {
    FALLBACK_TOOLTIP,
    formatLineAge,
    FRESH_STATUS_MS,
    heuristicTitle,
    isAwaitingUser,
    lastPromptToStore,
    isMutedLine,
    lineAt,
    readPaneSummary,
    LAST_PROMPT_MAX_CHARS,
    LIVE_PHRASE_STALE_MS,
    META_AWAITING_USER,
    META_LAST_PROMPT,
    META_LIVE_PHRASE,
    META_LIVE_PHRASE_AT,
    META_LIVE_PHRASE_SRC,
    META_RESTORED,
    META_RESTORED_FROM_PROMPT,
    resolveSwarmLine,
    RESTORED_TOOLTIP,
    STATUS_NEEDS_YOU,
    STATUS_NO_ACTIVITY,
    STATUS_SUMMARIZING,
    STATUS_THINKING,
    STATUS_WAITING,
    STATUS_WAITING_BROWSER,
    STATUS_WORKING,
    swarmLineTooltip,
    type SwarmLineInput,
} from "./swarm-line";

const base: SwarmLineInput = { meta: {}, status: "idle", currentTool: null, contextTokens: null };
const line = (over: Partial<SwarmLineInput>) => resolveSwarmLine({ ...base, ...over });

describe("heuristicTitle", () => {
    it.each([
        ["Please fix the login redirect on the settings page", "Fix the login redirect on the settings page"],
        ["can you please review PR 4230", "Review PR 4230"],
        ["ok so could you look at why the swarm row says none yet", "Look at why the swarm row says none…"],
        ["Hey, let's add a retry to the mDNS watchdog", "Add a retry to the mDNS watchdog"],
        ["I need you to write the spec for UDP discovery", "Write the spec for UDP discovery"],
        ["Run the full vitest suite and tell me what fails. Then fix it.", "Run the full vitest suite and tell me…"],
        ["merge on approval", "Merge on approval"],
        ["Refactor the pane tab registry\nand move the tests along with it", "Refactor the pane tab registry"],
    ])("turns %j into %j", (message, expected) => {
        expect(heuristicTitle(message)).toBe(expected);
    });

    it("cuts a long request to eight words with an ellipsis", () => {
        expect(heuristicTitle("Investigate why the agent pane header flickers when the window is resized quickly")).toBe(
            "Investigate why the agent pane header flickers when…"
        );
    });

    it.each([
        "u there",
        "U there?",
        "continue",
        "Continue.",
        "ok",
        "yes",
        "thanks!",
        "hi",
        "how's it going?",
        "use your recommendations",
        "",
        "   ",
        "please",
        "ok so",
        "can you",
    ])("finds no goal in the nudge %j", (message) => {
        expect(heuristicTitle(message)).toBeNull();
    });

    it("never turns an agent-to-agent or broadcast message into a goal", () => {
        expect(heuristicTitle("[JEKT:FROM=github-consumer TO=agentx TIER=coord] PR merged")).toBeNull();
        expect(heuristicTitle("[BROADCAST:FROM=user VIA=swarm TO=agentx] do your part")).toBeNull();
    });

    it("never turns text about the absence of a title into one", () => {
        expect(heuristicTitle("none yet")).toBeNull();
        expect(heuristicTitle("no title yet")).toBeNull();
    });

    it("leaves null and undefined alone", () => {
        expect(heuristicTitle(null)).toBeNull();
        expect(heuristicTitle(undefined)).toBeNull();
    });
});

describe("lastPromptToStore", () => {
    it("keeps a message with a goal, capped", () => {
        expect(lastPromptToStore("  Fix the login redirect  ")).toBe("Fix the login redirect");
        expect(lastPromptToStore("fix the thing ".repeat(100))!.length).toBe(LAST_PROMPT_MAX_CHARS);
    });

    it("keeps nothing for a nudge, so it never overwrites a real goal", () => {
        expect(lastPromptToStore("u there")).toBeNull();
        expect(lastPromptToStore("[JEKT:FROM=x] hello there friend")).toBeNull();
    });
});

describe("resolveSwarmLine", () => {
    it("prefers the generated title over every other title and status", () => {
        const meta = {
            "term:ambient_summary": "Fix the login race",
            [META_RESTORED]: "Old goal",
            [META_LAST_PROMPT]: "Please review something else entirely",
        };
        expect(line({ meta, status: "running", currentTool: "Bash" })).toEqual({
            text: "Fix the login race",
            source: "generated",
        });
    });

    it("falls back to the CLI's own title as generated, as before", () => {
        expect(line({ meta: { "term:osc_title": "Refactor the router" } })).toEqual({
            text: "Refactor the router",
            source: "generated",
        });
    });

    it("never shows a placeholder as a title, whichever rung it is on", () => {
        const meta = {
            "term:ambient_summary": "(none yet)",
            [META_RESTORED]: "No goal established yet",
            [META_LAST_PROMPT]: "u there",
        };
        expect(line({ meta })).toEqual({ text: STATUS_NO_ACTIVITY, source: "status" });
    });

    it("says it is waiting for you ahead of every title, as the pane's working row does", () => {
        const waiting = { [META_AWAITING_USER]: true, [META_RESTORED]: "Old goal", [META_LAST_PROMPT]: "Fix the login race" };
        expect(line({ meta: waiting, status: "running" })).toEqual({ text: STATUS_WAITING, source: "status" });
        expect(line({ meta: { ...waiting, "term:ambient_summary": "Fix the login race" }, status: "running" })).toEqual({
            text: STATUS_WAITING,
            source: "status",
        });
        // And it is only the true flag: a cleared one falls through the ladder.
        expect(line({ meta: { ...waiting, [META_AWAITING_USER]: false }, status: "running" }).source).toBe("restored");
    });

    it("says where the answer is given while only a Browser request of an idle agent waits", () => {
        const browser = { [META_AWAITING_BROWSER]: true, [META_LAST_PROMPT]: "Book the flight" };
        expect(line({ meta: browser, status: "idle" })).toEqual({ text: STATUS_WAITING_BROWSER, source: "status" });
        expect(isAwaitingUser(browser, "idle")).toBe(true);
        // A message started another turn: the row says what it is doing until that turn ends.
        expect(line({ meta: browser, status: "running" }).text).not.toBe(STATUS_WAITING_BROWSER);
        expect(isAwaitingUser(browser, "running")).toBe(false);
        // A message to confirm waits too: that one is answered in the agent's own pane.
        expect(line({ meta: { ...browser, [META_AWAITING_CONFIRM]: true }, status: "idle" }).text).toBe(STATUS_WAITING);
        // Only the true flag.
        expect(isAwaitingUser({ [META_AWAITING_BROWSER]: null }, "idle")).toBe(false);
    });

    it("says it is waiting for you for a sensitive message awaiting confirmation, idle or not", () => {
        const confirm = { [META_AWAITING_CONFIRM]: true };
        expect(line({ meta: confirm, status: "idle" })).toEqual({ text: STATUS_WAITING, source: "status" });
        expect(line({ meta: confirm, status: "running" })).toEqual({ text: STATUS_WAITING, source: "status" });
    });

    it("ignores a waiting flag once the agent has no turn in flight", () => {
        // A flag left behind by a crash, or by a question answered while the pane
        // was not mounted, must not outrank the other lines for an idle agent
        // (ReAgent P1 on #4234).
        const stale = { [META_AWAITING_USER]: true, [META_RESTORED]: "Set up CI for the docs site" };
        expect(line({ meta: stale, status: "idle" })).toEqual({ text: "Set up CI for the docs site", source: "restored" });
        expect(line({ meta: { [META_AWAITING_USER]: true }, status: "idle" }).text).toBe(STATUS_NO_ACTIVITY);
        expect(line({ meta: { ...stale, "term:ambient_summary": "Fix the login race" }, status: "idle" }).source).toBe("generated");
    });

    // The status chip's "question" state uses the same check, so it gets the
    // same guard against a stale flag.
    it("isAwaitingUser: the flag, only while a turn is in flight", () => {
        expect(isAwaitingUser({ [META_AWAITING_USER]: true }, "running")).toBe(true);
        expect(isAwaitingUser({ [META_AWAITING_USER]: true }, "idle")).toBe(false);
        expect(isAwaitingUser({ [META_AWAITING_USER]: false }, "running")).toBe(false);
        expect(isAwaitingUser(undefined, "running")).toBe(false);
    });

    // SPEC_SWARM_SUPERVISOR_2026_10_16.md §3.8: a pause is the one Supervisor
    // state that asks something of the user, so it leads like a question.
    it("leads with the Supervisor's reason when it stopped an idle agent for you", () => {
        const paused = {
            "supervisor:mode": "drive",
            "supervisor:state": { mode: "drive", status: "paused", reason: "It needs the staging password.", history: [] },
            "term:ambient_summary": "Deploy the docs site",
        };
        expect(line({ meta: paused, status: "idle" })).toEqual({
            text: `${STATUS_NEEDS_YOU}: It needs the staging password.`,
            source: "status",
        });
        expect(isAwaitingUser(paused, "idle")).toBe(true);
        // A turn in flight means the pause is over.
        expect(line({ meta: paused, status: "running" }).source).toBe("generated");
        // Turned off: the stored state no longer speaks.
        expect(line({ meta: { ...paused, "supervisor:mode": undefined }, status: "idle" }).source).toBe("generated");
        // Any other state is not a pause.
        const continued = { ...paused, "supervisor:state": { ...paused["supervisor:state"], status: "continued" } };
        expect(line({ meta: continued, status: "idle" }).source).toBe("generated");
    });

    it("never turns a Supervisor continuation into a goal", () => {
        expect(heuristicTitle("[SUPERVISOR:MODE=drive N=1 OF=15]\nKeep going without waiting.")).toBeNull();
    });

    it("uses the restored title next, then the heuristic one", () => {
        const both = { [META_RESTORED]: "Set up CI for the docs site", [META_LAST_PROMPT]: "Please fix the login redirect" };
        expect(line({ meta: both })).toEqual({ text: "Set up CI for the docs site", source: "restored" });
        expect(line({ meta: { [META_LAST_PROMPT]: "Please fix the login redirect" } })).toEqual({
            text: "Fix the login redirect",
            source: "heuristic",
        });
    });

    it("ranks a prompt-derived restored line after a newer heuristic message, while keeping it muted when alone", () => {
        const withNewMessage = {
            [META_RESTORED]: "Fix the login redirect",
            [META_RESTORED_FROM_PROMPT]: true,
            [META_LAST_PROMPT]: "Update the docs",
        };
        expect(line({ meta: withNewMessage })).toEqual({ text: "Update the docs", source: "heuristic" });

        const alone = {
            [META_RESTORED]: "Fix the login redirect",
            [META_RESTORED_FROM_PROMPT]: true,
        };
        const resolved = line({ meta: alone });
        expect(resolved).toEqual({ text: "Fix the login redirect", source: "restored" });
        expect(isMutedLine(resolved)).toBe(true);

        // A real older restored title still outranks a newer heuristic message.
        const realTitle = {
            [META_RESTORED]: "Set up CI for the docs site",
            [META_LAST_PROMPT]: "Update the docs",
        };
        expect(line({ meta: realTitle })).toEqual({ text: "Set up CI for the docs site", source: "restored" });
    });

    it("describes what a running agent is doing when nothing else is known", () => {
        expect(line({ status: "running", currentTool: "Bash" })).toEqual({ text: STATUS_WORKING, source: "status" });
        expect(line({ status: "running" })).toEqual({ text: STATUS_THINKING, source: "status" });
    });

    it("tells an idle agent with history from one that has done nothing", () => {
        expect(line({ contextTokens: 52_000 })).toEqual({ text: STATUS_SUMMARIZING, source: "status" });
        expect(line({ contextTokens: 0 })).toEqual({ text: STATUS_NO_ACTIVITY, source: "status" });
        expect(line({ contextTokens: null })).toEqual({ text: STATUS_NO_ACTIVITY, source: "status" });
        // A transcript is history too: providers with no context reading
        // (codex, gemini, …) and panes that haven't mirrored one yet.
        expect(line({ meta: { "session:line_count": 40 } })).toEqual({ text: STATUS_SUMMARIZING, source: "status" });
    });

    it("names the failure the last turn ended on, not completed work, until the agent works again", () => {
        const meta = { "session:line_count": 40, "agent:last_failure": { code: "killed", title: "Agent process was killed" } };
        expect(line({ meta })).toEqual({ text: "Agent process was killed", source: "status" });
        expect(line({ meta, status: "running" }).text).toBe(STATUS_THINKING);
        expect(line({ meta: { ...meta, "agent:last_failure": null } }).text).toBe(STATUS_SUMMARIZING);
        expect(line({ meta: { "session:line_count": 0 } })).toEqual({ text: STATUS_NO_ACTIVITY, source: "status" });
    });

    it("names a saved route that can't be used as that, not as a route that refused", () => {
        const failure = { code: "route_refused", title: "The model route refused the request", detail: "model route can't be used: its saved route can't be read." };
        expect(line({ meta: { "agent:last_failure": failure } }).text).toBe("This agent's saved model can't be used");
        const refused = { ...failure, detail: "bedrock refused the request" };
        expect(line({ meta: { "agent:last_failure": refused } }).text).toBe("The model route refused the request");
    });

    it("is never empty, whatever the meta holds", () => {
        const junk = [undefined, {}, { "term:ambient_summary": "" }, { "term:ambient_summary": 5 }, { [META_RESTORED]: null }, { [META_LAST_PROMPT]: 7 }];
        for (const meta of junk) {
            for (const status of ["idle", "running"] as const) {
                expect(line({ meta: meta as any, status }).text.length).toBeGreaterThan(0);
            }
        }
    });
});

describe("swarmLineTooltip", () => {
    it("labels every fallback and leaves the agent's own title alone", () => {
        expect(swarmLineTooltip({ text: "x", source: "generated" })).toBeUndefined();
        expect(swarmLineTooltip({ text: "x", source: "restored" })).toBe(RESTORED_TOOLTIP);
        expect(swarmLineTooltip({ text: "x", source: "heuristic" })).toBe(FALLBACK_TOOLTIP);
        expect(swarmLineTooltip({ text: "x", source: "status" })).toBe(FALLBACK_TOOLTIP);
    });
});

describe("the line the agent set itself", () => {
    const NOW = 1_800_000_000_000;
    const minutes = (n: number) => n * 60_000;
    const own = (ageMin: number, extra: Record<string, unknown> = {}) => ({
        [META_LIVE_PHRASE]: "Fixing the stale-site restore loop",
        [META_LIVE_PHRASE_AT]: NOW - minutes(ageMin),
        "term:ambient_summary": "Implement card tags and filter chips",
        [META_LAST_PROMPT]: "Please review something else entirely",
        ...extra,
    });

    it("comes before the generated title, the last prompt and every status", () => {
        expect(line({ meta: own(2), status: "running", currentTool: "Bash", now: NOW })).toEqual({
            text: "Fixing the stale-site restore loop",
            source: "declared",
            setAt: NOW - minutes(2),
            ageMs: minutes(2),
            stale: false,
        });
    });

    it("goes stale with the row's clock, not only when the tree was built", () => {
        const fresh = line({ meta: own(2), now: NOW });
        expect(fresh.stale).toBe(false);
        const later = NOW + LIVE_PHRASE_STALE_MS;
        expect(isMutedLine(fresh, later)).toBe(true);
        expect(isMutedLine(fresh, NOW)).toBe(false);
        expect(lineAt(fresh, later)).toMatchObject({ stale: true, ageMs: minutes(2) + LIVE_PHRASE_STALE_MS });
        expect(swarmLineTooltip(fresh, later)).toBe("Set by the agent 32m ago");
    });

    it("shows a blocked or waiting line in the first person, which a generated title would be refused for", () => {
        for (const text of ["Blocked: I cannot reach the API", "Waiting: I need more info on the account"]) {
            expect(line({ meta: own(2, { [META_LIVE_PHRASE]: text }), now: NOW })).toMatchObject({ text, source: "declared" });
        }
    });

    it("says the agent is waiting on you ahead of its own line, as it does ahead of every title", () => {
        const meta = own(2, { [META_AWAITING_USER]: true });
        expect(line({ meta, status: "running", now: NOW }).source).toBe("status");
    });

    it("is stale once it is older than the limit, and keeps its text and age", () => {
        const fresh = line({ meta: own(LIVE_PHRASE_STALE_MS / 60_000 - 1), now: NOW });
        const old = line({ meta: own(LIVE_PHRASE_STALE_MS / 60_000 + 1), now: NOW });
        expect(fresh.stale).toBe(false);
        expect(old).toMatchObject({ text: "Fixing the stale-site restore loop", source: "declared", stale: true });
        expect(old.ageMs).toBe(LIVE_PHRASE_STALE_MS + minutes(1));
    });

    it("is the task's title, from the claim, until the agent says it better", () => {
        const task = line({ meta: own(1, { [META_LIVE_PHRASE]: "#20816 Build: the Swarm phrase", [META_LIVE_PHRASE_SRC]: "task" }), now: NOW });
        expect(task).toMatchObject({ text: "#20816 Build: the Swarm phrase", source: "task", stale: false });
    });

    it("is ignored when it is empty or cleared", () => {
        for (const text of ["", "   "]) {
            const got = line({ meta: own(1, { [META_LIVE_PHRASE]: text }), now: NOW });
            expect(got).toEqual({ text: "Implement card tags and filter chips", source: "generated" });
        }
    });

    it("has no age when it carries no time, and then counts as stale", () => {
        const got = line({ meta: { [META_LIVE_PHRASE]: "Reviewing PR 6190" }, now: NOW });
        expect(got).toMatchObject({ text: "Reviewing PR 6190", source: "declared", stale: true });
        expect(got.ageMs).toBeUndefined();
    });

    it("never goes backwards when the clock of the writer is ahead", () => {
        const got = line({ meta: own(-5), now: NOW });
        expect(got.ageMs).toBe(0);
        expect(got.stale).toBe(false);
    });
});

describe("formatLineAge", () => {
    it.each([
        [0, "just now"],
        [59_000, "just now"],
        [60_000, "1m ago"],
        [59 * 60_000, "59m ago"],
        [60 * 60_000, "1h ago"],
        [5 * 3_600_000 + 1_000, "5h ago"],
        [24 * 3_600_000, "1d ago"],
        [3 * 24 * 3_600_000, "3d ago"],
    ])("writes %i ms as %j", (ms, expected) => {
        expect(formatLineAge(ms)).toBe(expected);
    });
});

describe("how a Swarm row shows the line", () => {
    it("mutes everything but the agent's own fresh account of its work", () => {
        expect(isMutedLine({ text: "x", source: "generated" })).toBe(false);
        expect(isMutedLine({ text: "x", source: "declared", ageMs: 1, stale: false })).toBe(false);
        expect(isMutedLine({ text: "x", source: "task", ageMs: 1, stale: false })).toBe(false);
        expect(isMutedLine({ text: "x", source: "declared", ageMs: 1, stale: true })).toBe(true);
        expect(isMutedLine({ text: "x", source: "task", ageMs: 1, stale: true })).toBe(true);
        for (const source of ["restored", "heuristic", "status"] as const) {
            expect(isMutedLine({ text: "x", source })).toBe(true);
        }
    });

    it("names the age of a stale line in its tooltip and says where a task's line came from", () => {
        expect(swarmLineTooltip({ text: "x", source: "declared", ageMs: 2 * 3_600_000, stale: true })).toBe("Set by the agent 2h ago");
        expect(swarmLineTooltip({ text: "x", source: "declared", ageMs: 1000, stale: false })).toBeUndefined();
        expect(swarmLineTooltip({ text: "x", source: "task", ageMs: 1000, stale: false })).toBe("The task it claimed; the agent has not said more yet");
        expect(swarmLineTooltip({ text: "x", source: "task", ageMs: 3 * 3_600_000, stale: true })).toBe("The task it claimed 3h ago");
        expect(swarmLineTooltip({ text: "x", source: "declared", stale: true })).toBe("Set by the agent, a while ago");
    });
});


describe("readPaneSummary", () => {
    const now = 1_000_000_000_000;
    const title = "Compare AWS Bedrock and OpenRouter pricing";
    const status = "Fixing the Windows resize bug";
    const meta = (over: Record<string, unknown>) => ({ "term:ambient_summary": title, ...over });
    const said = (agoMs: number, src = "agent") => ({
        [META_LIVE_PHRASE]: status,
        [META_LIVE_PHRASE_AT]: now - agoMs,
        [META_LIVE_PHRASE_SRC]: src,
    });

    it("shows the generated title when the agent has said nothing", () => {
        expect(readPaneSummary(meta({}), now)).toBe(title);
    });

    it("a fresh status line wins over an older title", () => {
        expect(readPaneSummary(meta({ ...said(5 * 60_000), "term:ambient_summary_at": now - 4 * 3_600_000 }), now)).toBe(status);
    });

    it("wins over a title with no stamp, whose age is unknown", () => {
        expect(readPaneSummary(meta(said(5 * 60_000)), now)).toBe(status);
    });

    it("a title judged after the status line was set wins again", () => {
        expect(readPaneSummary(meta({ ...said(30 * 60_000), "term:ambient_summary_at": now - 60_000 }), now)).toBe(title);
    });

    it("a status line older than an hour does not", () => {
        expect(readPaneSummary(meta(said(FRESH_STATUS_MS + 1)), now)).toBe(title);
    });

    it("the task title srv wrote at a claim is not the agent's word", () => {
        expect(readPaneSummary(meta(said(60_000, "task")), now)).toBe(title);
    });

    // 2026-12-20: a jekt-driven agent kept the title "Cut release 0.60.72" for eight days, because only
    // a human message re-judges a title, while its own status line (hours old) named the real work.
    it("a title last judged over a day ago is dropped, and the agent's own older line shows instead", () => {
        const old = { "term:ambient_summary_at": now - 8 * 24 * 3_600_000 };
        expect(readPaneSummary(meta({ ...old, ...said(8 * 3_600_000) }), now)).toBe(status);
    });

    it("a stale title with no status line from the agent shows nothing rather than the old goal", () => {
        expect(readPaneSummary(meta({ "term:ambient_summary_at": now - 8 * 24 * 3_600_000 }), now)).toBeNull();
    });

    it("an agent line older than a day does not stand in for a missing title", () => {
        const old = { "term:ambient_summary_at": now - 8 * 24 * 3_600_000 };
        expect(readPaneSummary(meta({ ...old, ...said(25 * 3_600_000) }), now)).toBeNull();
    });

    it("a title just under a day old is still shown, and a compaction's zero stamp does not hide it", () => {
        expect(readPaneSummary(meta({ "term:ambient_summary_at": now - 23 * 3_600_000 }), now)).toBe(title);
        expect(readPaneSummary(meta({ "term:ambient_summary_at": 0 }), now)).toBe(title);
    });

    it("with no title at all, a fresh status line is the line", () => {
        expect(readPaneSummary(said(60_000), now)).toBe(status);
        expect(readPaneSummary({}, now)).toBeNull();
    });
});
