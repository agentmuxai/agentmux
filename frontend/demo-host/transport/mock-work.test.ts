// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { Bag, expand, seeded } from "./grammar";
import { bootWork, createDealer, MAX_TURN_MS, MIN_TURN_MS, PROSE_BEATS, reply, SHELL_BEATS, tiltOf, type Who, type Work } from "./mock-work";
import { CODE_JOBS, DOC_JOBS } from "./scenarios";

const who = (patch: Partial<Who> = {}): Who => ({
    slug: "web-frontend",
    teammate: "totals-service",
    board: true,
    root: "/acme-web",
    turn: "t1",
    now: 1_800_000_000_000,
    ...patch,
});

type Line = { type: string; content?: string; id?: string; tool?: string; status?: string; params?: Record<string, unknown>; result?: { stdout?: string; exitCode?: number } };
const linesOf = (work: Work) => work.steps.flatMap((step) => step.lines) as unknown as Line[];
const textOf = (work: Work) => linesOf(work).filter((l) => l.type === "text").map((l) => l.content).join("");
const toolsOf = (work: Work) => linesOf(work).filter((l) => l.type === "tool_call");

/** Everything a turn must hold, whatever was dealt. */
function check(work: Work, label: string): void {
    const { beats, steps } = work;
    expect(beats.length, label).toBeGreaterThanOrEqual(3);
    expect(beats.length, label).toBeLessThanOrEqual(6);
    expect(new Set(beats).size, `${label}: a kind twice`).toBe(beats.length);
    expect(beats.some((b) => SHELL_BEATS.includes(b) || b === "search"), label).toBe(true);
    expect(beats.includes("test") && beats.includes("trip"), label).toBe(false);
    if (beats.includes("trip")) expect(beats, label).toContain("change");

    const lines = linesOf(work);
    expect(lines.at(-1)?.type, label).toBe("result");
    expect(lines.filter((l) => l.type === "result"), label).toHaveLength(1);
    // The statuses the pane knows how to draw.
    for (const line of lines) if (line.type === "tool_result") expect(["success", "failed"], label).toContain(line.status);
    // Every call is followed by its own result before anything else.
    lines.forEach((line, at) => {
        if (line.type !== "tool_call") return;
        expect(lines[at + 1], label).toMatchObject({ type: "tool_result", id: line.id });
    });
    const ids = toolsOf(work).map((l) => l.id);
    expect(new Set(ids).size, label).toBe(ids.length);

    const whole = JSON.stringify(lines);
    expect(whole, label).not.toMatch(/#\w+#|\{(job|done|helper)\}|undefined|NaN|\[object/);
    const total = steps.reduce((sum, step) => sum + step.after, 0);
    expect(total, label).toBeGreaterThanOrEqual(MIN_TURN_MS);
    expect(total, label).toBeLessThanOrEqual(MAX_TURN_MS);
    expect(Math.abs(total - work.durationMs), label).toBeLessThanOrEqual(1);
}

describe("the pretend jobs", () => {
    const jobs = [...CODE_JOBS, ...DOC_JOBS];

    it("are two dozen, each with its own name", () => {
        expect(jobs).toHaveLength(24);
        expect(new Set(jobs.map((j) => j.slug)).size).toBe(jobs.length);
        expect(new Set(jobs.map((j) => j.job)).size).toBe(jobs.length);
    });

    it("search for something that is in the file they change, and change it", () => {
        for (const job of jobs) {
            expect(job.before, job.slug).toContain(job.search);
            expect(job.after, job.slug).not.toBe(job.before);
            expect(job.helperAfter, job.slug).not.toBe(job.helperBefore);
            expect(job.tests, job.slug).toBeGreaterThanOrEqual(3);
        }
    });
});

describe("the words", () => {
    it("deals every card once before any comes back, and never twice in a row", () => {
        const bag = new Bag(["a", "b", "c", "d"], seeded(3));
        const drawn = Array.from({ length: 400 }, () => bag.draw());
        for (let at = 0; at < drawn.length; at += 4) expect(new Set(drawn.slice(at, at + 4)).size).toBe(4);
        expect(drawn.some((card, at) => at > 0 && card === drawn[at - 1])).toBe(false);
    });

    it("fills rules inside rules, and says so about a blank it cannot fill", () => {
        const grammar = { hello: ["#word# {name}"], word: ["Hi"] };
        expect(expand(seeded(1), grammar, "#hello#!", { name: "you" })).toBe("Hi you!");
        expect(() => expand(seeded(1), grammar, "#nothing#")).toThrow("no rule");
        expect(() => expand(seeded(1), grammar, "{nothing}")).toThrow("no value");
    });
});

describe("an answer", () => {
    const messages = ["hello", "can you add dark mode?", "fix the failing test", "update the readme", "delete the database", "deploy it", ""];

    it("is well formed and follows the mix rules over a thousand seeds", () => {
        for (let seed = 0; seed < 1_000; seed++) {
            const message = messages[seed % messages.length];
            const patch = seed % 3 === 0 ? { teammate: null, board: false } : {};
            check(reply(createDealer(seed), message, who(patch)), `seed ${seed} "${message}"`);
        }
    });

    it("stays well formed across many turns of one page", () => {
        const dealer = createDealer(7);
        for (let turn = 0; turn < 300; turn++) check(reply(dealer, "carry on", who({ turn: `t${turn}` })), `turn ${turn}`);
    });

    it("has a prose step in every turn that was not dealt a shell command alone", () => {
        for (let seed = 0; seed < 300; seed++) {
            const work = reply(createDealer(seed), "carry on", who());
            expect(work.beats.some((b) => PROSE_BEATS.includes(b)), `seed ${seed}`).toBe(true);
        }
    });

    it("is the same for the same seed, and different otherwise", () => {
        const say = (seed: number) => JSON.stringify(reply(createDealer(seed), "hello", who()).steps);
        expect(say(11)).toBe(say(11));
        expect(new Set(Array.from({ length: 50 }, (_, seed) => say(seed))).size).toBe(50);
    });

    it("gives the job a message names, and does it when asked to", () => {
        const asked: [string, string][] = [
            ["can you add dark mode?", "theme"],
            ["add a discount code field", "discounts"],
            ["the search is slow to type in", "search"],
            ["export orders to CSV", "export"],
            ["make the menu work with a keyboard", "menu"],
            ["write up the refunds rules", "refunds"],
            ["a 404 page please", "not-found"],
        ];
        for (let seed = 0; seed < 50; seed++) {
            for (const [message, slug] of asked) expect(reply(createDealer(seed), message, who()).job.slug, message).toBe(slug);
            expect(reply(createDealer(seed), "please update it", who()).beats).toContain("change");
        }
        for (const job of [...CODE_JOBS, ...DOC_JOBS]) expect(job.asks.test(job.job), job.slug).toBe(true);
    });

    it("works through every code job before repeating one", () => {
        const dealer = createDealer(5);
        const seen: string[] = [];
        while (seen.length < CODE_JOBS.length) {
            const { job } = reply(dealer, "carry on", who());
            if (!job.docs) seen.push(job.slug);
        }
        expect(new Set(seen).size).toBe(CODE_JOBS.length);
    });

    it("never repeats the person's words back into a line", () => {
        for (let seed = 0; seed < 200; seed++) {
            const work = reply(createDealer(seed), "please ZQXJ fix `rm` ZQXJ", who());
            expect(JSON.stringify(work.steps)).not.toContain("ZQXJ");
        }
    });

    it("keeps numbers and names in agreement", () => {
        for (let seed = 0; seed < 500; seed++) {
            const work = reply(createDealer(seed), "carry on", who());
            for (const line of linesOf(work)) {
                if (line.type === "tool_result" && line.result?.stdout?.includes("Tests")) {
                    expect(line.result.stdout).toContain(`(${work.job.tests})`);
                }
                if (line.type === "tool_call" && (line.tool === "Edit" || line.tool === "Read")) {
                    expect([`/acme-web/${work.job.src}`, `/acme-web/${work.job.helper}`]).toContain(line.params?.file_path);
                }
            }
        }
    });

    it("fails a test once and then passes it, when something trips", () => {
        const work = reply(createDealer(2), "there is a bug, fix it", who());
        const runs = linesOf(work).filter((l) => l.type === "tool_result" && l.result?.stdout?.includes("Tests"));
        expect(runs.map((r) => r.status)).toEqual(["failed", "success"]);
        expect(runs.map((r) => r.result?.exitCode)).toEqual([1, 0]);
    });

    it("tilts to tests, to writing, and to leaving things alone", () => {
        for (let seed = 0; seed < 100; seed++) {
            expect(reply(createDealer(seed), "the tests are broken", who()).beats).toContain("trip");
            expect(reply(createDealer(seed), "update the docs", who()).job.docs).toBe(true);
            const careful = reply(createDealer(seed), "delete all the passwords", who());
            expect(toolsOf(careful).map((l) => l.tool)).not.toContain("Edit");
            expect(toolsOf(careful).map((l) => l.tool)).not.toContain("Write");
            expect(textOf(careful)).toContain("nothing to harm");
        }
        expect(tiltOf("write the release notes")).toMatchObject({ docs: true, shipping: false });
        expect(tiltOf("ship it")).toMatchObject({ shipping: true });
        expect(tiltOf("this shipment is late")).toMatchObject({ shipping: false, greeting: false });
    });

    it("asks a question back now and then, not every time", () => {
        const asked = Array.from({ length: 1_000 }, (_, seed) => textOf(reply(createDealer(seed), "carry on", who()))).filter((t) => t.includes("Want me to")).length;
        expect(asked).toBeGreaterThan(40);
        expect(asked).toBeLessThan(220);
    });

    it("files a card only where there is a board, and a note only where there is a teammate", () => {
        for (let seed = 0; seed < 300; seed++) {
            const alone = reply(createDealer(seed), "carry on", who({ board: false, teammate: null }));
            expect(alone.beats).not.toContain("board");
            expect(alone.beats).not.toContain("team");
            expect(alone.steps.some((s) => s.card)).toBe(false);
        }
        const filed = Array.from({ length: 100 }, (_, seed) => reply(createDealer(seed), "carry on", who())).find((w) => w.beats.includes("board"))!;
        expect(filed.steps.find((s) => s.card)?.card).toBe(filed.job.next);
    });
});

describe("the job under way when the page opens", () => {
    it("takes about a minute and ends its turn", () => {
        const steps = bootWork(who({ slug: "totals-service" }));
        const total = steps.reduce((sum, step) => sum + step.after, 0);
        expect(total).toBeGreaterThan(50_000);
        expect(total).toBeLessThan(70_000);
        expect(steps.at(-1)?.lines[0]).toMatchObject({ type: "result" });
    });
});
