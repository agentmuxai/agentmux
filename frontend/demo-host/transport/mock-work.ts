// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A demo agent's answer: a run of pretend work, as the transcript lines a real agent writes, each with the wait
 * before it. Nothing is run, nothing leaves the page and no model is called. The person's words are never put into a
 * line; a few of them only tilt which job and steps are picked.
 */

import { Bag, between, expand, type Grammar, pick, type Rng, seeded } from "./grammar";
import { CODE_JOBS, DOC_JOBS, type Scenario } from "./scenarios";
import { fromAgent } from "./seed";

export type Obj = Record<string, unknown>;

/** One moment of a turn: wait `after` ms, then write `lines`. `card` is a follow-up filed on the board then. */
export type Step = { after: number; lines: Obj[]; card?: string };

export type Beat = "plan" | "think" | "look" | "search" | "read" | "change" | "test" | "trip" | "build" | "team" | "board" | "summary";

/** The order steps make sense in. A turn holds each kind at most once, so no kind follows itself. */
const ORDER: readonly Beat[] = ["plan", "think", "look", "search", "read", "change", "test", "trip", "build", "team", "board", "summary"];
export const SHELL_BEATS: readonly Beat[] = ["look", "test", "trip", "build"];
export const PROSE_BEATS: readonly Beat[] = ["think", "plan", "summary"];

export const MIN_TURN_MS = 6_000;
export const MAX_TURN_MS = 20_000;

export type Who = {
    slug: string;
    /** Someone on the same window tab who can send a note, if there is one. */
    teammate: string | null;
    /** Whether a follow-up can be filed: only the Web crew has the board. */
    board: boolean;
    /** The folder its file paths start with. */
    root: string;
    /** Unique per turn; tool calls are numbered under it. */
    turn: string;
    now: number;
};

export type Work = { steps: Step[]; beats: Beat[]; job: Scenario; durationMs: number };

const GRAMMAR: Grammar = {
    onit: ["On it.", "Happy to.", "Sure.", "Good one.", "Right.", "Starting now.", "Will do.", "Leave it with me.", "All right.", "Yes."],
    look: ["Taking on", "Starting on", "Looking into", "Picking up", "Having a go at", "Turning to", "Digging into", "Getting to", "Opening up", "Working on"],
    aside: [
        "Easy enough.",
        "I have seen worse.",
        "Famous last words: it looks simple.",
        "One place to change, which I always enjoy.",
        "I'll keep it small.",
        "No heroics needed.",
        "The tests will have opinions.",
        "Let's not break the header.",
        "This should be quick, in pretend minutes.",
        "Someone left a clue in the file names.",
    ],
};

const JOKE_OPENERS = [
    "It's a demo, so enjoy some very confident pretend work on {job}.",
    "Demo time: what follows is mock work on {job}, done with great care.",
    "No model behind me, just props. Watch me look busy with {job}.",
    "Demo rules: nothing runs and everything works out. #look# {job}.",
    "Nothing here is real, including my deadline for {job}. #onit#",
    "It's a stage set, but I'll do {job} with a straight face.",
];
const PLAIN_OPENERS = [
    "#onit# #look# {job}.",
    "#onit# Let me see about {job}.",
    "#onit# First a look around, then {job}.",
    "#look# {job}. #aside#",
];
const JOKE_CLOSERS = [
    "{done}, in a universe that lasts until you refresh.",
    "{done}. The commits are imaginary, the satisfaction is not.",
    "{done}. No servers were bothered.",
    "{done}, and nothing left this page.",
    "{done}. Please don't deploy my pretend code.",
    "{done}. Ten out of ten imaginary reviewers approve.",
];
const PLAIN_CLOSERS = ["{done}.", "{done}. That's the lot.", "{done}. Over to you.", "{done}. Shout if you want it different."];
const JOKE_LOOKS = ["That was my pretend look at {job}: very thorough, entirely fictional.", "That's {job}, inspected by a prop. Nothing was touched."];
const PLAIN_LOOKS = ["That's where {job} stands. Nothing changed yet.", "I've had a look at {job}. Say the word and I'll change it."];
const NOTES = [
    "Shout when {job} is ready and I'll look it over.",
    "I was in {helper} this morning, so pull before you edit.",
    "The pretend launch is Friday. {job} would be nice before it.",
    "If {job} needs a second pair of eyes, mine are free.",
];

export type Dealer = {
    rng: Rng;
    code: Bag<Scenario>;
    docs: Bag<Scenario>;
    jokeOpeners: Bag<string>;
    plainOpeners: Bag<string>;
    jokeClosers: Bag<string>;
    plainClosers: Bag<string>;
    jokeLooks: Bag<string>;
    plainLooks: Bag<string>;
    notes: Bag<string>;
};

export function createDealer(seed: number): Dealer {
    const rng = seeded(seed);
    return {
        rng,
        code: new Bag(CODE_JOBS, rng),
        docs: new Bag(DOC_JOBS, rng),
        jokeOpeners: new Bag(JOKE_OPENERS, rng),
        plainOpeners: new Bag(PLAIN_OPENERS, rng),
        jokeClosers: new Bag(JOKE_CLOSERS, rng),
        plainClosers: new Bag(PLAIN_CLOSERS, rng),
        jokeLooks: new Bag(JOKE_LOOKS, rng),
        plainLooks: new Bag(PLAIN_LOOKS, rng),
        notes: new Bag(NOTES, rng),
    };
}

export type Tilt = { careful: boolean; testing: boolean; docs: boolean; shipping: boolean; greeting: boolean; doing: boolean };

export function tiltOf(message: string): Tilt {
    return {
        careful: /\b(delete|deletes|destroy|wipe|drop (the )?(table|database)|rm -rf|passwords?|secrets?|credentials?)\b/i.test(message),
        testing: /\b(tests?|bugs?|fix|broken|fails?|failing|errors?|crash(es)?)\b/i.test(message),
        docs: /\b(docs?|readme|documentation|changelog|release notes)\b/i.test(message),
        shipping: /\b(deploy|ship|publish)\b|\brelease\b(?! notes)/i.test(message),
        greeting: /^\s*(hi|hello|hey|yo|howdy|good (morning|afternoon|evening))\b/i.test(message),
        doing: /\b(add|update|fix|write|make|change|build|create|implement|improve)\b/i.test(message),
    };
}

/** The steps of one turn: three to six kinds, at least one shell command and one piece of prose. */
function chooseBeats(rng: Rng, tilt: Tilt, job: Scenario, who: Who): Beat[] {
    if (tilt.careful) return ["think", "look", "search"];
    const allowed = ORDER.filter((beat) => {
        if (beat === "team") return who.teammate !== null;
        if (beat === "board") return who.board;
        if (job.docs) return beat !== "test" && beat !== "trip" && beat !== "build";
        return true;
    });
    const chosen = new Set<Beat>();
    const testing = tilt.testing && !job.docs;
    // A writing job's one shell command is a look around.
    chosen.add(job.docs ? "look" : testing ? "trip" : pick(rng, SHELL_BEATS));
    // Asked to do something, the agent changes something.
    if (chosen.has("trip") || tilt.doing) chosen.add("change");
    chosen.add(pick(rng, PROSE_BEATS));
    const size = between(rng, 3, 6);
    while (chosen.size < size) {
        const rest = allowed.filter(
            (beat) => !chosen.has(beat) && !(beat === "test" && chosen.has("trip")) && !(beat === "trip" && chosen.has("test"))
        );
        if (rest.length === 0) break;
        const next = pick(rng, rest);
        // A failing test is only fixed after a change, so the two come together or not at all.
        if (next === "trip" && !chosen.has("change") && chosen.size + 2 > 6) continue;
        chosen.add(next);
        if (next === "trip") chosen.add("change");
    }
    return ORDER.filter((beat) => chosen.has(beat));
}

/** Writes a turn's steps, remembering what was last written so paragraphs don't run together. */
class Pen {
    readonly steps: Step[] = [];
    private afterText = false;
    private tools = 0;

    constructor(
        private readonly rng: Rng,
        private readonly who: Who
    ) {}

    /** Prose arrives a few words at a time. */
    say(text: string): void {
        const words = (this.afterText ? `\n\n${text}` : text).split(" ");
        let first = true;
        while (words.length > 0) {
            const piece = words.splice(0, between(this.rng, 2, 5)).join(" ");
            const content = words.length > 0 ? `${piece} ` : piece;
            const after = first ? between(this.rng, 300, 700) : between(this.rng, 50, 110);
            this.steps.push({ after, lines: [{ type: "text", content }] });
            first = false;
        }
        this.afterText = true;
    }

    /** A tool call that shows as running, then its result. */
    tool(tool: string, params: Obj, result: Obj, options: { failed?: boolean; card?: string; took?: number } = {}): void {
        const id = `${this.who.turn}-t${++this.tools}`;
        const took = options.took ?? between(this.rng, 500, 2_000);
        this.steps.push({ after: between(this.rng, 300, 800), lines: [{ type: "tool_call", tool, id, params }] });
        this.steps.push({
            after: took,
            lines: [{ type: "tool_result", tool, id, status: options.failed ? "failed" : "success", duration: Math.round(took / 100) / 10, result }],
            ...(options.card ? { card: options.card } : {}),
        });
        this.afterText = false;
    }

    shell(command: string, stdout: string, failed = false): void {
        this.tool("Bash", { command }, { stdout, exitCode: failed ? 1 : 0 }, { failed });
    }

    note(from: string, body: string): void {
        this.steps.push({ after: between(this.rng, 500, 900), lines: [fromAgent(from, this.who.slug, body, new Date(this.who.now).toISOString())] });
        this.afterText = false;
    }
}

const folderOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : ".");
const fileOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const branchOf = (job: Scenario) => `${job.docs ? "docs" : "feature"}/${job.slug}`;
const passing = (job: Scenario) => `✓ ${job.slug} (${job.tests} tests)\n\nTests  ${job.tests} passed (${job.tests})\n`;
const failing = (job: Scenario) =>
    `✗ ${job.slug} > ${job.trip}\n\nTests  1 failed | ${job.tests - 1} passed (${job.tests})\n`;

type Turn = { rng: Rng; pen: Pen; job: Scenario; who: Who; beats: Beat[] };

function lookAround({ rng, pen, job }: Turn): void {
    const hash = () => Math.floor(rng() * 0xfffffff).toString(16).padStart(7, "0");
    const which = between(rng, 0, 2);
    if (which === 0) return pen.shell("git status", `On branch ${branchOf(job)}\nnothing to commit, working tree clean\n`);
    if (which === 1) {
        return pen.shell("git log --oneline -3", `${hash()} Show the cart total in the header\n${hash()} Tidy the product card\n${hash()} Fix a typo in the footer\n`);
    }
    pen.shell(`ls ${folderOf(job.src)}`, `${fileOf(job.src)}\n${fileOf(job.helper)}\n`);
}

function searchFor({ rng, pen, job, who }: Turn): void {
    const line = between(rng, 8, 40);
    const found = job.before.split("\n").find((text) => text.includes(job.search)) ?? job.before;
    const also = job.docs ? "" : `\ntests/${job.slug}.test.ts:${between(rng, 3, 20)}: // covers ${job.search}`;
    pen.tool("Grep", { pattern: job.search, path: who.root }, { content: `${job.src}:${line}: ${found}${also}` });
}

function readFile({ rng, pen, job, who }: Turn): void {
    const start = between(rng, 8, 40);
    const content = job.before
        .split("\n")
        .map((text, at) => `${start + at}\t${text}`)
        .join("\n");
    pen.tool("Read", { file_path: `${who.root}/${job.src}` }, { content });
}

function change({ rng, pen, job, who }: Turn): void {
    pen.tool("Edit", { file_path: `${who.root}/${job.src}`, old_string: job.before, new_string: job.after }, {});
    if (job.docs || rng() > 0.35) return;
    const content = [
        'import { expect, test } from "vitest";',
        "",
        `// ${job.tests} cases for ${job.job}.`,
        `test.each(cases)("${job.slug}: %s", (name, input, want) => {`,
        "    expect(run(input)).toEqual(want);",
        "});",
        "",
    ].join("\n");
    pen.tool("Write", { file_path: `${who.root}/tests/${job.slug}.test.ts`, content }, { bytesWritten: content.length });
}

function tripAndFix({ rng, pen, job, who }: Turn): void {
    pen.shell(`npm test -- ${job.slug}`, failing(job), true);
    pen.say(`${job.trip} ${expand(rng, GRAMMAR, pick(rng, ["Fixing it.", "My fault, pretend as it is.", "Caught it.", "One line should do it."]))}`);
    pen.tool("Edit", { file_path: `${who.root}/${job.helper}`, old_string: job.helperBefore, new_string: job.helperAfter }, {});
    pen.shell(`npm test -- ${job.slug}`, passing(job));
}

function build({ rng, pen }: Turn): void {
    if (rng() < 0.5) return pen.shell("npx tsc --noEmit", "");
    pen.shell("npm run build", `✓ built in ${between(rng, 1, 3)}.${between(rng, 0, 9)}s\n`);
}

function plan({ pen, job, beats }: Turn): void {
    const items = [
        beats.includes("search") ? `find where \`${job.search}\` is used` : "",
        beats.includes("read") ? `read \`${job.src}\`` : "",
        beats.includes("change") ? `change \`${job.src}\`` : "",
        beats.includes("test") || beats.includes("trip") ? "run the tests" : "",
        beats.includes("build") ? "check that it builds" : "",
    ].filter(Boolean);
    const list = items.length > 0 ? items : [`look at \`${job.src}\``, "say what I see"];
    pen.say(`Plan:\n\n${list.map((item) => `- ${item}`).join("\n")}`);
}

function summary({ rng, pen, job, beats }: Turn): void {
    const changed = beats.includes("change") || beats.includes("trip");
    if (!changed) return pen.say(`If I changed anything, it would be \`${job.src}\`.`);
    const rows: [string, string][] = [[job.src, job.docs ? "rewritten" : "changed"]];
    if (beats.includes("trip")) rows.push([job.helper, "fixed"]);
    if (beats.includes("test") || beats.includes("trip")) rows.push([`${job.slug} tests`, `${job.tests} pass`]);
    const shape = between(rng, 0, 2);
    if (shape === 0) return pen.say(`| What | State |\n|---|---|\n${rows.map(([what, state]) => `| ${what} | ${state} |`).join("\n")}`);
    if (shape === 1) return pen.say(`The heart of it:\n\n\`\`\`\n${job.after}\n\`\`\``);
    pen.say(rows.map(([what, state]) => `- ${what}: ${state}`).join("\n"));
}

const BEATS: Record<Beat, (turn: Turn) => void> = {
    plan,
    think: ({ rng, pen, job }) => pen.say(`${job.note} ${expand(rng, GRAMMAR, "#aside#")}`),
    look: lookAround,
    search: searchFor,
    read: readFile,
    change,
    test: ({ pen, job }) => pen.shell(`npm test -- ${job.slug}`, passing(job)),
    trip: tripAndFix,
    build,
    team: () => {},
    board: ({ pen, job }) => {
        pen.say("Worth a card, so it isn't forgotten.");
        pen.tool("Tasks", { action: "enqueue", title: job.next }, { content: "Filed on the Acme Web board." }, { card: job.next, took: 600 });
    },
    summary,
};

function opening(dealer: Dealer, tilt: Tilt, joke: boolean, job: Scenario): string {
    if (tilt.careful) return "Careful words. This is a demo with nothing real behind it, so there's nothing to harm.";
    const template = (joke ? dealer.jokeOpeners : dealer.plainOpeners).draw();
    const text = expand(dealer.rng, GRAMMAR, template, { job: job.job });
    return tilt.greeting ? `Hi. ${text}` : text;
}

function closing(dealer: Dealer, tilt: Tilt, joke: boolean, job: Scenario, changed: boolean): string {
    if (tilt.careful) return "Nothing was changed or removed. All still here, all still imaginary.";
    const vars = { done: job.done, job: job.job };
    if (tilt.shipping && changed) return expand(dealer.rng, GRAMMAR, joke ? "{done}. I'd ship it, but this demo ships nothing." : "{done}. Ready for your review.", vars);
    const bag = changed ? (joke ? dealer.jokeClosers : dealer.plainClosers) : joke ? dealer.jokeLooks : dealer.plainLooks;
    const text = expand(dealer.rng, GRAMMAR, bag.draw(), vars);
    // About one answer in eight ends by asking.
    if (dealer.rng() >= 0.125) return text;
    return `${text} Want me to ${job.next.charAt(0).toLowerCase()}${job.next.slice(1)} too?`;
}

function resultLine(rng: Rng, durationMs: number, written: number): Obj {
    return {
        type: "result",
        subtype: "success",
        duration_ms: durationMs,
        num_turns: 1,
        usage: {
            input_tokens: between(rng, 200, 900),
            cache_creation_input_tokens: between(rng, 400, 2_500),
            cache_read_input_tokens: between(rng, 12_000, 38_000),
            output_tokens: Math.round(written / 4) + between(rng, 150, 600),
        },
    };
}

/** Stretches or squeezes the waits so the whole turn takes a believable time. */
function pace(steps: Step[], targetMs: number): number {
    const total = steps.reduce((sum, step) => sum + step.after, 0);
    for (const step of steps) step.after = Math.max(20, Math.round((step.after * targetMs) / total));
    return steps.reduce((sum, step) => sum + step.after, 0);
}

export function reply(dealer: Dealer, message: string, who: Who): Work {
    const { rng } = dealer;
    const tilt = tiltOf(message);
    // A message that names a job gets it. Otherwise one is dealt: now and then a writing job comes up unasked, never
    // when the person asked about tests.
    const named = tilt.careful ? undefined : [...CODE_JOBS, ...DOC_JOBS].find((each) => each.asks.test(message));
    const writing = tilt.docs || (!tilt.testing && rng() < 0.08);
    const job = named ?? (writing ? dealer.docs : dealer.code).draw();
    const beats = chooseBeats(rng, tilt, job, who);
    const pen = new Pen(rng, who);
    // The joke is told once: at the start or at the end.
    const jokeFirst = tilt.careful || (rng() < 0.5 && !tilt.shipping);
    const changed = beats.includes("change") || beats.includes("trip");
    const turn: Turn = { rng, pen, job, who, beats };
    pen.say(opening(dealer, tilt, jokeFirst, job));
    for (const beat of beats) {
        if (beat !== "team") BEATS[beat](turn);
        else {
            pen.note(who.teammate!, expand(rng, GRAMMAR, dealer.notes.draw(), { job: job.job, helper: job.helper }));
            pen.say("Noted.");
        }
    }
    pen.say(closing(dealer, tilt, !jokeFirst, job, changed));
    const written = pen.steps.reduce((sum, step) => sum + JSON.stringify(step.lines).length, 0);
    const durationMs = pace(pen.steps, between(rng, MIN_TURN_MS + 1_000, MAX_TURN_MS - 3_000));
    pen.steps.push({ after: 200, lines: [resultLine(rng, durationMs + 200, written)] });
    return { steps: pen.steps, beats, job, durationMs: durationMs + 200 };
}

/** The job the Codex agent is in the middle of when the page opens: the endpoint its lead asked for, about a minute. */
export function bootWork(who: Who): Step[] {
    const rng = seeded(1);
    const pen = new Pen(rng, who);
    const file = `${who.root}/src/api/cart.ts`;
    const before = "return { total: subtotal };";
    const after = "const tax = Math.round(subtotal * TAX_RATE);\nreturn { subtotal, tax, total: subtotal + tax };";
    pen.say("\n\nAdding the endpoint now. First the route as it stands.");
    pen.tool("Read", { file_path: file }, { content: `18\t${before}` }, { took: 1_500 });
    pen.say("It only adds up the lines. Tax goes in here, in cents, so nothing is rounded twice.");
    pen.tool("Edit", { file_path: file, old_string: before, new_string: after }, {}, { took: 1_200 });
    pen.tool("Bash", { command: "npm test -- cart-total" }, { stdout: "✓ cart-total (12 tests)\n\nTests  12 passed (12)\n", exitCode: 0 }, { took: 6_000 });
    pen.say("All 12 pass. Checking the types before I put it up.");
    pen.tool("Bash", { command: "npx tsc --noEmit" }, { stdout: "", exitCode: 0 }, { took: 4_000 });
    pen.say("The endpoint's pull request is up for review.");
    const durationMs = pace(pen.steps, 58_000);
    pen.steps.push({ after: 200, lines: [resultLine(rng, durationMs, 1_200)] });
    return pen.steps;
}
