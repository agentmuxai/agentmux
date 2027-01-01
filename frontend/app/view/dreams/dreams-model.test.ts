// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import english from "@/app/i18n/locales/en.json";
import {
    allDropped,
    appendPage,
    costOf,
    decisionsFor,
    DREAMS_PAGE,
    dreamableAgents,
    filesTouched,
    modeOf,
    shownMode,
    opDecisionsFor,
    problemsOf,
    hasOpenDream,
    mergeFresh,
    find,
    HOLD_REASONS,
    listOf,
    nextCursor,
    OPS,
    reviewFirstOf,
    withReviewFirst,
    sizeChange,
    skippedWhy,
    STATES,
    TRIGGERS,
    usdText,
} from "./dreams-model";

const dream = (id: string, at: number) => ({ id, created_at_ms: at }) as never;

describe("the names a dream's record is shown under", () => {
    it("has a dictionary string for every state, trigger, hold reason and operation", () => {
        for (const row of [...STATES, ...TRIGGERS, ...HOLD_REASONS, ...OPS]) {
            expect(Object.keys(english), row.labelKey).toContain(row.labelKey);
        }
    });

    it("names the states and triggers srv records", () => {
        expect(STATES.map((s) => s.id)).toEqual([
            "queued",
            "running",
            "checking",
            "ready",
            "applied",
            "partly_applied",
            "refused",
            "rejected",
            "reverted",
            "held",
            "failed",
        ]);
        expect(TRIGGERS.map((s) => s.id)).toEqual(["compaction", "idle", "built_up", "nightly", "person", "lessons"]);
        expect(OPS.map((s) => s.id)).toEqual(["add", "merge", "rewrite", "remove"]);
    });

    it("does not make up a name for one it does not know", () => {
        expect(find(STATES, "dozing")).toBeUndefined();
        expect(find(HOLD_REASONS, "something new")).toBeUndefined();
    });
});

describe("a dream's cost", () => {
    const base = { input_tokens: 0, output_tokens: 0, cost_known: false, cost_usd: 0 };
    it("is nothing before any tokens were spent", () => {
        expect(costOf(base)).toEqual({ kind: "none" });
    });
    it("is the plan's quota when the price is not known, dollars when it is", () => {
        expect(costOf({ ...base, input_tokens: 4000, output_tokens: 300 })).toEqual({ kind: "quota" });
        expect(costOf({ ...base, input_tokens: 4000, cost_known: true, cost_usd: 0.0123 })).toEqual({ kind: "usd", usd: 0.0123 });
    });
    it("reads to the tenth of a cent under a cent", () => {
        expect(usdText(0.0043)).toBe("$0.0043");
        expect(usdText(0.126)).toBe("$0.13");
    });
});

describe("what a dream's operations hold", () => {
    it("reads a JSON list of names, and an empty list for anything else", () => {
        expect(listOf('["unsupported","risky"]')).toEqual(["unsupported", "risky"]);
        expect(listOf("[]")).toEqual([]);
        expect(listOf("not json")).toEqual([]);
        expect(listOf('{"a":1}')).toEqual([]);
        expect(listOf('["a",3,"",null]')).toEqual(["a"]);
    });
    it("counts the change in size and the files once each", () => {
        expect(sizeChange({ base_text: "abcdef", new_text: "abc" })).toBe(-3);
        expect(sizeChange({ base_text: "", new_text: "abc" })).toBe(3);
        expect(filesTouched([{ filename: "b.md" }, { filename: "a.md" }, { filename: "b.md" }])).toEqual(["b.md", "a.md"]);
    });
});

describe("paging the list", () => {
    it("continues after the last dream of a full page, and stops after a short one", () => {
        const full = Array.from({ length: DREAMS_PAGE }, (_, i) => dream(`d${i}`, 100 - i));
        expect(nextCursor(full)).toEqual({ before_ms: 100 - (DREAMS_PAGE - 1), before_id: `d${DREAMS_PAGE - 1}` });
        expect(nextCursor(full.slice(0, 3))).toBeUndefined();
        expect(nextCursor([])).toBeUndefined();
    });
    it("does not list a dream twice when two pages overlap", () => {
        const merged = appendPage([dream("a", 3), dream("b", 2)], [dream("b", 2), dream("c", 1)]);
        expect(merged.map((d) => d.id)).toEqual(["a", "b", "c"]);
    });
});

describe("what the person can decide about a dream", () => {
    it("is apply or reject for a ready personal dream, revert for an applied one", () => {
        expect(decisionsFor({ state: "ready", memory_kind: "personal" })).toEqual(["apply", "reject"]);
        expect(decisionsFor({ state: "applied", memory_kind: "personal" })).toEqual(["revert"]);
        // An apply that stopped part way: the mark, or an operation noted as applied.
        const stopped = { state: "ready", memory_kind: "personal" };
        expect(decisionsFor({ ...stopped, hold_reason: "applying" })).toEqual(["apply", "revert"]);
        expect(decisionsFor(stopped, [{ applied_version_id: "" }, { applied_version_id: "v1" }])).toEqual(["apply", "revert"]);
        expect(decisionsFor(stopped, [{ applied_version_id: "" }])).toEqual(["apply", "reject"]);
    });

    it("is the same for a Global Memory dream: apply or reject when ready, revert once applied", () => {
        expect(decisionsFor({ state: "ready", memory_kind: "global" })).toEqual(["apply", "reject"]);
        expect(decisionsFor({ state: "applied", memory_kind: "global" })).toEqual(["revert"]);
        expect(decisionsFor({ state: "held", memory_kind: "global" })).toEqual([]);
    });

    it("is nothing while a dream is queued, running, held, failed, rejected or reverted", () => {
        for (const state of ["queued", "running", "held", "failed", "rejected", "reverted"]) {
            expect(decisionsFor({ state, memory_kind: "personal" }), state).toEqual([]);
        }
    });

    it("has a dictionary string for each decision", () => {
        for (const key of ["apply", "reject", "revert"]) expect(Object.keys(english)).toContain("memory.dreams.decision." + key);
    });
});

describe("which agents a dream can be asked for, and why a pass was skipped", () => {
    it("leaves out the templates", () => {
        expect(dreamableAgents([{ is_seeded: 0, id: "a" }, { is_seeded: 1, id: "t" }, { is_seeded: 0, id: "b" }]).map((a) => a.id)).toEqual(["a", "b"]);
    });
    it("reads the why of a skipped pass and nothing else", () => {
        expect(skippedWhy("skipped: the account is at its usage limit")).toBe("the account is at its usage limit");
        expect(skippedWhy("typing")).toBeNull();
        expect(skippedWhy("")).toBeNull();
    });
});

describe("keeping the list current while a dream waits for its pass", () => {
    const d = (id: string, state: string, hold_reason = "") => ({ id, state, hold_reason }) as never;
    it("is open while a dream is queued or running, and not otherwise", () => {
        expect(hasOpenDream([d("a", "ready"), d("b", "queued")])).toBe(true);
        expect(hasOpenDream([d("a", "running")])).toBe(true);
        expect(hasOpenDream([d("a", "ready"), d("b", "held"), d("c", "applied"), d("e", "failed")])).toBe(false);
        expect(hasOpenDream([])).toBe(false);
    });
    it("takes the new record of a dream that changed and keeps the object of one that did not", () => {
        const [a, b] = [d("a", "queued"), d("b", "ready")];
        const merged = mergeFresh([a, b], [d("a", "ready"), d("b", "ready")]);
        expect(merged.map((x: { state: string }) => x.state)).toEqual(["ready", "ready"]);
        expect(merged[1]).toBe(b);
        expect(mergeFresh([a], [d("a", "held", "skipped: x")])[0].state).toBe("held");
    });
    it("puts a dream the list lacks at the top and keeps the older pages", () => {
        const older = d("old", "applied");
        const merged = mergeFresh([d("a", "queued"), older], [d("n", "queued"), d("a", "queued")]);
        expect(merged.map((x: { id: string }) => x.id)).toEqual(["n", "a", "old"]);
        expect(merged[2]).toBe(older);
    });
});

describe("what the checks said", () => {
    it("reads the checker's problems from the JSON srv kept, and nothing from anything else", () => {
        const json = JSON.stringify([{ kind: "invented_fact", quote: "a quote that is long", checked: true, note: "not in the notes" }, { kind: 3 }]);
        expect(problemsOf(json)).toEqual([
            { kind: "invented_fact", quote: "a quote that is long", checked: true, note: "not in the notes" },
            { kind: "", quote: "", checked: false, note: "" },
        ]);
        expect(problemsOf("not json")).toEqual([]);
        expect(problemsOf('{"kind":"x"}')).toEqual([]);
        expect(problemsOf("[]")).toEqual([]);
    });

    it("offers undo for an applied operation that stands, and apply anyway for a refused one that was not applied", () => {
        const o = (over: object) => ({ applied_version_id: "", check: "", undone: false, ...over });
        expect(opDecisionsFor("applied", o({ applied_version_id: "v1" }))).toEqual(["undo"]);
        expect(opDecisionsFor("partly_applied", o({ applied_version_id: "v1", check: "approved" }))).toEqual(["undo"]);
        expect(opDecisionsFor("applied", o({ applied_version_id: "v1", undone: true }))).toEqual([]);
        expect(opDecisionsFor("partly_applied", o({ check: "refused" }))).toEqual(["applyAnyway"]);
        expect(opDecisionsFor("refused", o({ check: "refused" }))).toEqual(["applyAnyway"]);
        expect(opDecisionsFor("ready", o({ check: "refused" }))).toEqual([]);
        expect(opDecisionsFor("ready", o({ check: "refused" }), false)).toEqual(["applyAnyway"]);
        expect(opDecisionsFor("refused", o({ check: "approved" }))).toEqual([]);
        expect(opDecisionsFor("held", o({ check: "refused" }))).toEqual([]);
        expect(opDecisionsFor("failed", o({ applied_version_id: "v1" }))).toEqual([]);
    });

    it("lets a partly applied dream be reverted and gives a refused one no whole decision", () => {
        expect(decisionsFor({ state: "partly_applied", memory_kind: "personal" })).toEqual(["revert"]);
        expect(decisionsFor({ state: "refused", memory_kind: "personal" })).toEqual([]);
        expect(decisionsFor({ state: "checking", memory_kind: "personal" })).toEqual([]);
    });

    it("reads a mode setting as one of the three, and anything else as no second check", () => {
        expect(["", "off", "review", "autonomous", "whenever", undefined, 3].map(modeOf)).toEqual(["", "off", "review", "autonomous", "", "", ""]);
    });

    it("shows a mode not chosen as autonomous only where a second model can check, and waiting until srv has said", () => {
        expect(shownMode("", true)).toBe("autonomous");
        expect(shownMode("", false)).toBe("off");
        expect(shownMode("", null)).toBe("off");
        expect(shownMode("off", true)).toBe("off");
        expect(shownMode("review", false)).toBe("review");
        expect(shownMode("autonomous", false)).toBe("autonomous");
    });
});

describe("the agents on review first", () => {
    it("reads only ids from the setting", () => {
        expect(reviewFirstOf(undefined)).toEqual([]);
        expect(reviewFirstOf("a1")).toEqual([]);
        expect(reviewFirstOf([" a1 ", "", 7, null, "global"])).toEqual(["a1", "global"]);
    });

    it("adds an id once and removes it, leaving the others in their order", () => {
        expect(withReviewFirst(["a", "b"], "c", true)).toEqual(["a", "b", "c"]);
        expect(withReviewFirst(["a", "b"], "a", true)).toEqual(["b", "a"]);
        expect(withReviewFirst(["a", "b", "c"], "b", false)).toEqual(["a", "c"]);
        expect(withReviewFirst(["a"], "z", false)).toEqual(["a"]);
    });
});

describe("a pass whose every change was dropped", () => {
    it("is told from one that proposed nothing by srv's own note", () => {
        expect(allDropped(JSON.stringify(["operation 0 dropped: x", "every proposed change was dropped"]))).toBe(true);
        expect(allDropped("[]")).toBe(false);
        expect(allDropped("not json")).toBe(false);
    });
});

describe("reverting a pass that changed nothing", () => {
    it("is not offered", () => {
        const applied = { state: "applied", memory_kind: "personal" };
        expect(decisionsFor(applied, [])).toEqual([]);
        expect(decisionsFor(applied, [{ applied_version_id: "v1" }])).toEqual(["revert"]);
        expect(decisionsFor(applied)).toEqual(["revert"]);
    });
});
