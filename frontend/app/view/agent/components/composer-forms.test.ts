// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import {
    ACCOUNT_BUDGETS,
    COMPACT_ORDER,
    accountInitial,
    chooseCompactKeys,
    chooseForms,
    chooseMiddleBudget,
    foldJumpWidth,
    middleTruncate,
    shortContextText,
} from "./composer-forms";
import { computeComposerRows, rowsCost } from "./composer-row-layout";

// The strip at about 420 px: the runtime trigger, the account, the context reading with Compact, and Shell.
const FULL = { runtime: 168, auth: 152, ctx: 256, hostShell: 72 };
const COMPACT = { auth: 32, ctx: 112, hostShell: 32 };

/** A stand-in for the strip's row layout: lines of `width` filled in order, `gap` between slots. */
const rowsAt =
    (width: number, gap = 8) =>
    (widths: Record<string, number>): number => {
        const shown = Object.values(widths).filter((w) => w > 0);
        const total = shown.reduce((sum, w) => sum + w, 0) + Math.max(0, shown.length - 1) * gap;
        return Math.max(1, Math.ceil(total / width));
    };

describe("chooseCompactKeys", () => {
    it("keeps every slot full when they fit one row", () => {
        expect(chooseCompactKeys(COMPACT_ORDER, FULL, COMPACT, rowsAt(900)).size).toBe(0);
    });

    it("collapses in order, only as far as it takes to reach the fewest rows", () => {
        // 648 + 3 gaps = 672. Auth alone saves 120.
        expect([...chooseCompactKeys(COMPACT_ORDER, FULL, COMPACT, rowsAt(560))]).toEqual(["auth"]);
        // Auth and ctx: 672 - 120 - 144 = 408.
        expect([...chooseCompactKeys(COMPACT_ORDER, FULL, COMPACT, rowsAt(420))]).toEqual(["auth", "ctx"]);
        // And Shell: 408 - 40 = 368.
        expect([...chooseCompactKeys(COMPACT_ORDER, FULL, COMPACT, rowsAt(370))]).toEqual(["auth", "ctx", "hostShell"]);
    });

    it("when one row is out of reach, stops at the fewest rows the compact forms give and keeps the other full forms", () => {
        // All compact: 368, two rows of 300. Full: three. The account alone gets it to two.
        expect([...chooseCompactKeys(COMPACT_ORDER, FULL, COMPACT, rowsAt(300))]).toEqual(["auth"]);
    });

    it("keeps every compact form when the rows only come down with all of them", () => {
        expect([...chooseCompactKeys(COMPACT_ORDER, FULL, COMPACT, rowsAt(200))]).toEqual(["auth", "ctx", "hostShell"]);
    });

    it("collapses as few slots as it takes, not the first ones in the order", () => {
        // 654 + 4 gaps = 686 in 600 px: the view chip alone (126) is enough; the account (72) and context (48) are not.
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, view: 150 };
        const compact = { auth: 32, ctx: 112, hostShell: 32, view: 24 };
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, rowsAt(600))]).toEqual(["view"]);
    });

    it("of equal numbers of slots takes the earlier in the order", () => {
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, view: 150 };
        const compact = { auth: 32, ctx: 112, hostShell: 32, view: 24 };
        // 686 in 640: the account (72) or the context reading (48) or the chip (126) alone each do it.
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, rowsAt(640))]).toEqual(["auth"]);
    });

    it("counts the anchor row's own wrap: Shell goes compact when that brings the runtime trigger and Shell inside the strip", () => {
        // The real layout, not a stand-in: the runtime trigger and Shell stay in one anchor row that CSS wraps when it is
        // wider than the strip. At 320 px that row is 280 + 8 + 64 = 352 with Shell full and 312 with it compact.
        const full = { runtime: 280, auth: 80, ctx: 100, hostShell: 64 };
        const compact = { auth: 24, ctx: 40, hostShell: 24 };
        const cost = (widths: Record<string, number>) => {
            const slots = Object.entries(widths).map(([key, width]) => ({ key, width }));
            const rows = computeComposerRows(slots, "hostShell", 320, 8, "runtime", [{ leftKey: "auth", rightKey: "ctx" }]);
            return rowsCost(rows, widths, 8, 320);
        };
        expect(cost({ ...full, hostShell: 24 })).toBeLessThan(cost(full));
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, cost)]).toEqual(["hostShell"]);
    });

    it("never touches a slot with no compact form", () => {
        const chosen = chooseCompactKeys(["auth", "ctx", "hostShell", "runtime"], FULL, COMPACT, rowsAt(100));
        expect(chosen.has("runtime")).toBe(false);
    });

    it("leaves out a slot the strip already hides (0 wide), and a form that is no smaller", () => {
        const hidden = chooseCompactKeys(COMPACT_ORDER, { ...FULL, auth: 0 }, COMPACT, rowsAt(300));
        expect(hidden.has("auth")).toBe(false);
        const same = chooseCompactKeys(COMPACT_ORDER, FULL, { ...COMPACT, ctx: 256 }, rowsAt(300));
        expect(same.has("ctx")).toBe(false);
    });

    it("puts the account first, Shell after the context reading, and the jump just before the view eye", () => {
        expect(COMPACT_ORDER.indexOf("auth")).toBeLessThan(COMPACT_ORDER.indexOf("ctx"));
        expect(COMPACT_ORDER.indexOf("ctx")).toBeLessThan(COMPACT_ORDER.indexOf("hostShell"));
        expect(COMPACT_ORDER.indexOf("hostShell")).toBeLessThan(COMPACT_ORDER.indexOf("jump"));
        expect(COMPACT_ORDER.indexOf("jump")).toBeLessThan(COMPACT_ORDER.indexOf("view"));
    });

    it("drops the jump before the view eye, and only the jump, when the arrow alone saves the row", () => {
        // 608 + 5 gaps = 648. The arrow (80, down to nothing) is the only collapse that reaches one row of 620.
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, jump: 80, view: 24 };
        const compact = { auth: 96, ctx: 150, hostShell: 64, jump: 0, view: 24 };
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, rowsAt(620))]).toEqual(["jump"]);
    });
});

describe("foldJumpWidth", () => {
    it("adds the arrow onto Shell and drops the jump slot", () => {
        expect(foldJumpWidth({ hostShell: 72, runtime: 168 }, 80)).toEqual({ hostShell: 152, runtime: 168, jump: 0 });
    });

    it("adds nothing once the arrow has left", () => {
        expect(foldJumpWidth({ hostShell: 72, jump: 0 }, 0)).toEqual({ hostShell: 72, jump: 0 });
    });

    it("leaves widths alone when the arrow was not measured", () => {
        const widths = { hostShell: 72 };
        expect(foldJumpWidth(widths, 0)).toBe(widths);
    });

    it("does not add the arrow onto a Shell the strip is not drawing", () => {
        expect(foldJumpWidth({ hostShell: 0, jump: 80 }, 80, 6)).toEqual({ hostShell: 0, jump: 0 });
    });

    it("adds the row's gap with the arrow, as the strip spaces it from Shell's other children", () => {
        expect(foldJumpWidth({ hostShell: 72, runtime: 168 }, 80, 6)).toEqual({ hostShell: 158, runtime: 168, jump: 0 });
    });

    it("adds no gap once the arrow has left", () => {
        expect(foldJumpWidth({ hostShell: 72, jump: 0 }, 0, 6)).toEqual({ hostShell: 72, jump: 0 });
    });

    describe("in the form choice", () => {
        // Full: 168 + 104 + 160 + 72 + 80 + 24 = 608, and 5 gaps of 8 make 648. Folding the arrow into Shell
        // (80 + a 6 px gap) makes it 168 + 104 + 160 + 158 + 24 = 614 and, with 4 gaps, 646.
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, jump: 80, view: 24 };
        const compact = { jump: 0, view: 24 };
        const chosenAt = (width: number, gap: number) =>
            [...chooseCompactKeys(COMPACT_ORDER, full, compact, (w) => rowsAt(width)(foldJumpWidth(w, w.jump ?? 0, gap)))];

        it("sheds the arrow just under the true row, which only the gap shows", () => {
            expect(chosenAt(645, 6)).toEqual(["jump"]);
            expect(chosenAt(645, 0)).toEqual([]);
        });

        it("keeps the arrow when the row really fits, and sheds it at every width below that edge down to the one it saves", () => {
            expect(chosenAt(646, 6)).toEqual([]);
            for (let width = 645; width >= 600; width -= 5) expect(chosenAt(width, 6)).toEqual(["jump"]);
        });
    });
});

describe("chooseCompactKeys with a row that overflows", () => {
    // The readout beside the context reading is one unit that is never split, so the strip stays one row at every
    // choice; what changes is how far that row overruns the strip (the cost the strip passes as `rowCount`).
    const full = { ctx: 110, stats: 64 };
    const compact = { ctx: 76, stats: 56 };
    const costAt = (width: number) => (widths: Record<string, number>) => {
        const total = (widths.ctx ?? 0) + (widths.stats ?? 0) + 8;
        return 1 + Math.min(1, Math.max(0, total - width) / width) / 2;
    };

    it("collapses what brings the row nearer the strip, though the row count never changes", () => {
        expect([...chooseCompactKeys(["ctx", "stats"], full, compact, costAt(117))].sort()).toEqual(["ctx", "stats"]);
    });

    it("collapses only the readout when that alone brings the row inside", () => {
        expect([...chooseCompactKeys(["ctx", "stats"], full, { ctx: 110, stats: 56 }, costAt(175))]).toEqual(["stats"]);
    });

    it("keeps both full when the row fits", () => {
        expect(chooseCompactKeys(["ctx", "stats"], full, compact, costAt(400)).size).toBe(0);
    });
});

describe("shortContextText", () => {
    it("is the reading without its spaces and its .0", () => {
        expect(shortContextText("392k / 1.0m")).toBe("392k/1m");
        expect(shortContextText("104k / 200k")).toBe("104k/200k");
        expect(shortContextText("93k / 1.5m")).toBe("93k/1.5m");
    });

    it("leaves a reading with no window alone", () => {
        expect(shortContextText("104k ctx")).toBe("104k ctx");
        expect(shortContextText("session")).toBe("session");
    });
});

describe("accountInitial", () => {
    it("is the first letter or digit, upper case", () => {
        expect(accountInitial("poppercor…@gmail.com")).toBe("P");
        expect(accountInitial("…dev")).toBe("D");
        expect(accountInitial("42")).toBe("4");
    });

    it("has a mark when there is no letter", () => {
        expect(accountInitial("…")).toBe("?");
        expect(accountInitial("")).toBe("?");
    });
});


describe("middleTruncate", () => {
    it("leaves a label that fits as it is", () => {
        expect(middleTruncate("ada@mail.dev", 15)).toBe("ada@mail.dev");
    });

    it("keeps the start of the local part and the whole domain when the domain fits", () => {
        expect(middleTruncate("taylor.morgan@mail.dev", 15)).toBe("taylo…@mail.dev");
        expect(middleTruncate("taylor.morgan@mail.dev", 12)).toBe("ta…@mail.dev");
    });

    it("keeps the start of the address when the domain doesn't fit", () => {
        expect(middleTruncate("taylor.morgan@mail.dev", 9)).toBe("taylor.m…");
        expect(middleTruncate("taylor.morgan@mail.dev", 7)).toBe("taylor…");
    });

    it("cuts a long address once, from the whole address: one ellipsis, as many characters as the budget allows", () => {
        const cut = middleTruncate("jonathan.ross@anthropic.com", 9);
        expect(cut).toBe("jonathan…");
        expect(cut.match(/…/g)).toHaveLength(1);
    });

    it("cuts a label with no address to its start", () => {
        expect(middleTruncate("Not logged in", 9)).toBe("Not logg…");
    });

    it("keeps a key account's mark whole at every budget, cutting only the name", () => {
        const long = "Research team shared evaluation key · API";
        expect(middleTruncate(long, 15)).toBe("Research… · API");
        expect(middleTruncate(long, 12)).toBe("Resea… · API");
        expect(middleTruncate("Work key · API", 12)).toBe("Work… · API");
        expect(middleTruncate("Work key · API", 7)).toBe("W · API");
        expect(middleTruncate("Work key · API", 14)).toBe("Work key · API");
        for (const budget of ACCOUNT_BUDGETS) {
            const cut = middleTruncate(long, budget);
            expect(cut.endsWith("API")).toBe(true);
            expect(cut.length).toBeLessThanOrEqual(budget);
        }
    });

    it("never returns more than the budget", () => {
        for (const budget of ACCOUNT_BUDGETS) {
            expect(middleTruncate("someone.long.name@example.org", budget).length).toBeLessThanOrEqual(budget);
        }
    });
});

describe("chooseMiddleBudget", () => {
    // The account's width at a budget: 8 px a character and a 30 px dot.
    const widthAt = (budget: number) => 30 + budget * 8;

    it("takes the widest budget that keeps the rows", () => {
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, widthAt, (w) => w <= 140)).toBe(12);
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, widthAt, (w) => w <= 200)).toBe(15);
    });

    it("takes none when even the narrowest doesn't fit, so the account shows its letter", () => {
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, widthAt, (w) => w <= 70)).toBeUndefined();
    });

    it("skips a budget that was not measured", () => {
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, (b) => (b === 9 ? 100 : undefined), () => true)).toBe(9);
    });
});


describe("chooseForms: the account never shows a shorter form in a wider strip", () => {
    // A long address (full 192) with the middle forms at 30 + 8 px a character and a 32 px letter, a view chip that
    // spells out (150) or is an eye (24), and the context reading and Shell, as the strip at about 400 to 700 px.
    const full = { runtime: 168, auth: 192, ctx: 160, hostShell: 72, view: 150 };
    const compact = { auth: 32, ctx: 112, hostShell: 32, view: 24 };
    const middle = Object.fromEntries(ACCOUNT_BUDGETS.map((b) => [b, 30 + b * 8]));
    const order = COMPACT_ORDER;
    // How wide the account's form is, from its letter (0) to full: a number that only grows with the form.
    const rank = (compactAuth: boolean, budget: number | undefined): number =>
        !compactAuth ? ACCOUNT_BUDGETS.length + 1 : budget === undefined ? 0 : ACCOUNT_BUDGETS.length - ACCOUNT_BUDGETS.indexOf(budget as 15);

    /** What the strip did before: the fewest collapses first, then the account's widest middle form under them. */
    const before = (width: number) => {
        const rows = rowsAt(width);
        const keys = chooseCompactKeys(order, full, compact, rows);
        if (!keys.has("auth")) return rank(false, undefined);
        const base = { ...full, ...Object.fromEntries([...keys].map((k) => [k, compact[k as keyof typeof compact]])) };
        const target = rows(base);
        const budget = chooseMiddleBudget(ACCOUNT_BUDGETS, (b) => middle[b], (w) => rows({ ...base, auth: w }) <= target);
        return rank(true, budget);
    };
    const after = (width: number) => {
        const { keys, budget } = chooseForms(order, full, compact, rowsAt(width), {
            key: "auth",
            budgets: ACCOUNT_BUDGETS,
            middle,
        });
        return rank(keys.has("auth"), budget);
    };
    const widths = Array.from({ length: 121 }, (_, i) => 330 + i * 4);

    // The rows the strip keeps at a width: the fewest its compact forms give. A strip that gets a row fewer by
    // giving the account its letter is the one trade the account's form does not win (rows first).
    const rowsKept = (width: number) => rowsAt(width)({ ...full, ...compact });
    // Neighbouring widths with the same rows, the account compact at both (the order keeps it full where it stays full):
    // the pairs where its form must not shrink.
    const compactAt = (w: number) => chooseCompactKeys(order, full, compact, rowsAt(w)).has("auth");
    const sameRows = widths.flatMap((w, i) =>
        i > 0 && rowsKept(w) === rowsKept(widths[i - 1]) && compactAt(w) && compactAt(widths[i - 1]) ? [[widths[i - 1], w]] : []
    );

    it("was not monotone before: a wider strip, with the same rows, gave the account a shorter form", () => {
        expect(sameRows.some(([narrow, wide]) => before(wide) < before(narrow))).toBe(true);
    });

    it("is monotone now: at the same rows, the account's form only grows as the strip widens", () => {
        for (const [narrow, wide] of sameRows) {
            expect(after(wide), `${narrow} px to ${wide} px`).toBeGreaterThanOrEqual(after(narrow));
        }
    });

    it("keeps the rows the strip had, and a slot that stays full stays full", () => {
        for (const width of widths) {
            const rows = rowsAt(width);
            const { keys, budget } = chooseForms(order, full, compact, rows, { key: "auth", budgets: ACCOUNT_BUDGETS, middle });
            const old = chooseCompactKeys(order, full, compact, rows);
            const widthsNow = {
                ...full,
                ...Object.fromEntries([...keys].map((k) => [k, compact[k as keyof typeof compact]])),
                ...(keys.has("auth") && budget !== undefined ? { auth: middle[budget] } : {}),
            };
            const rowsOld = rows({ ...full, ...Object.fromEntries([...old].map((k) => [k, compact[k as keyof typeof compact]])) });
            expect(rows(widthsNow), `rows at ${width} px`).toBeLessThanOrEqual(rowsOld);
            if (!old.has("auth")) expect(keys.has("auth")).toBe(false);
        }
    });

    it("is chooseCompactKeys when there is no ranked slot, or it has no middle form measured", () => {
        const rows = rowsAt(420);
        const plain = [...chooseCompactKeys(order, full, compact, rows)];
        expect([...chooseForms(order, full, compact, rows).keys]).toEqual(plain);
        expect([...chooseForms(order, full, compact, rows, { key: "auth", budgets: ACCOUNT_BUDGETS, middle: {} }).keys]).toEqual(plain);
    });
});

describe("chooseForms: the seat never shrinks anything else", () => {
    // The account ("Logged in"), then the seat's tag: "Leader · product", or "Leader".
    const full = { runtime: 168, auth: 152, seat: 200, ctx: 256, hostShell: 72 };
    const compact = { auth: 32, seat: 90, ctx: 112, hostShell: 32 };
    const without = { ...full, seat: 0 };
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: Object.fromEntries(ACCOUNT_BUDGETS.map((b) => [b, 30 + b * 8])) };
    const widths = Array.from({ length: 176 }, (_, i) => 200 + i * 4);

    it("leaves every other slot as it is without a seat, at every width", () => {
        for (const width of widths) {
            const withSeat = chooseForms(COMPACT_ORDER, full, compact, rowsAt(width), ranked);
            const alone = chooseForms(COMPACT_ORDER, without, compact, rowsAt(width), ranked);
            withSeat.keys.delete("seat");
            expect([...withSeat.keys].sort(), `${width} px`).toEqual([...alone.keys].sort());
            expect(withSeat.budget, `${width} px`).toBe(alone.budget);
        }
    });

    it("drops the area only where that saves a row", () => {
        for (const width of widths) {
            const rows = rowsAt(width);
            const { keys, budget } = chooseForms(COMPACT_ORDER, full, compact, rows, ranked);
            const others: Record<string, number> = { ...full };
            for (const k of keys) if (k !== "seat") others[k] = compact[k as keyof typeof compact];
            if (budget !== undefined) others.auth = ranked.middle[budget];
            expect(keys.has("seat"), `${width} px`).toBe(rows({ ...others, seat: compact.seat }) < rows(others));
        }
    });
});

describe("the jump arrow in a strip that needs two rows", () => {
    // Every compact form still makes two rows of 411 px, and collapsing the account alone reaches two.
    const full = { runtime: 230, auth: 160, ctx: 256, hostShell: 150, jump: 80, view: 40 };
    const compact = { auth: 32, ctx: 112, hostShell: 110, jump: 0, view: 40 };
    const keysAt = (width: number, widths: Record<string, number> = full) =>
        chooseForms(COMPACT_ORDER, widths, compact, (w) => rowsAt(width, 6)(foldJumpWidth(w, w.jump ?? 0, 6))).keys;

    it("stays out of the strip", () => {
        expect(keysAt(411).has("jump")).toBe(true);
    });

    it("stays while one row holds the strip", () => {
        expect(keysAt(1000).has("jump")).toBe(false);
    });

    it("is not named when the strip has no arrow to show", () => {
        const { jump: _, ...without } = full;
        expect(keysAt(411, without).has("jump")).toBe(false);
    });
});
