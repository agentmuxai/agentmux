// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import {
    ACCOUNT_BUDGETS,
    ACCOUNT_FULL_BUDGET,
    ACCOUNT_SPARE_BUDGETS,
    ACCOUNT_NAME_BUDGET,
    COMPACT_ORDER,
    LABEL_KEY,
    accountInitial,
    chooseCompactKeys,
    chooseForms,
    chooseFormsAt,
    chooseMiddleBudget,
    foldLabelWidth,
    middleTruncate,
    shortContextText,
    spareBudget,
} from "./composer-forms";
import { bestLines, lineCost } from "./composer-lines";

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
        // 654 + 4 gaps = 686 in 600 px: the readout alone (126) is enough; the account (72) and context (48) are not.
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, stats: 150 };
        const compact = { auth: 32, ctx: 112, hostShell: 32, stats: 24 };
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, rowsAt(600))]).toEqual(["stats"]);
    });

    it("of equal numbers of slots takes the earlier in the order", () => {
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, stats: 150 };
        const compact = { auth: 32, ctx: 112, hostShell: 32, stats: 24 };
        // 686 in 640: the account (72) or the context reading (48) or the readout (126) alone each do it.
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, rowsAt(640))]).toEqual(["auth"]);
    });

    it("counts a slot wider than the strip by how far it overruns, so a shorter form of it is worth taking", () => {
        // The real count, not a stand-in. At 320 px the context reading alone overruns by 80, and short still by 20.
        const full = { runtime: 280, auth: 80, ctx: 400, hostShell: 64 };
        const compact = { ctx: 340 };
        const cost = (widths: Record<string, number>) => lineCost(Object.entries(widths).map(([key, width]) => ({ key, width })), 320, 8);
        expect(cost({ ...full, ctx: 340 })).toBeLessThan(cost(full));
        expect([...chooseCompactKeys(COMPACT_ORDER, full, compact, cost)]).toEqual(["ctx"]);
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

    it("puts the account first, the readout after Shell, and the tag last; the jump arrow has no form to give up", () => {
        expect(COMPACT_ORDER).toEqual(["auth", "ctx", "hostShell", "stats", "label"]);
    });

    describe("the NATIVE / CONTAINER tag", () => {
        // 168 + 104 + 160 + 72 + 80 and 4 gaps of 8 make 616; the tag (44, to 16 when short) is inside those 72.
        const full = { runtime: 168, auth: 104, ctx: 160, hostShell: 72, stats: 80, label: 44 };
        const compact = { auth: 24, ctx: 112, hostShell: 32, stats: 56, label: 16 };
        const at = (width: number) => [...chooseCompactKeys(COMPACT_ORDER, full, compact, rowsAt(width))].sort();

        it("keeps its word while another collapse reaches the row, although the tag alone would", () => {
            // 616 + the tag's slot and gap in this stand-in = 668. The tag alone saves 28; the readout saves 24.
            expect(at(645)).toEqual(["auth"]);
            const shellAndStats = { ...full, auth: 24, ctx: 112 };
            const words = chooseCompactKeys(COMPACT_ORDER, shellAndStats, { ...compact, auth: 24, ctx: 112 }, rowsAt(515));
            expect([...words]).not.toContain("label");
        });

        it("shortens only when every other word has gone and the row still needs it", () => {
            // Everything but the tag short: 168 + 24 + 112 + 32 + 56 + 44 + 5 gaps = 476.
            expect(at(476)).not.toContain("label");
            expect(at(460)).toEqual(["auth", "ctx", "hostShell", "label", "stats"]);
        });
    });
});

describe("foldLabelWidth", () => {
    it("adds the tag and the gap that spaces it onto Shell, and gives it no slot of its own", () => {
        expect(foldLabelWidth({ hostShell: 72, runtime: 168 }, 44, 6)).toEqual({ hostShell: 122, runtime: 168, label: 0 });
    });

    it("leaves widths alone when the tag was not measured", () => {
        const widths = { hostShell: 72 };
        expect(foldLabelWidth(widths, 0)).toBe(widths);
    });

    it("does not add the tag onto a Shell the strip is not drawing", () => {
        expect(foldLabelWidth({ hostShell: 0, label: 44 }, 44, 6)).toEqual({ hostShell: 0, label: 0 });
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
        expect(middleTruncate("taylor.morgan@mail.dev", 12)).toBe("taylor.morg…");
    });

    it("keeps the start of the address when the domain doesn't fit", () => {
        expect(middleTruncate("taylor.morgan@mail.dev", 9)).toBe("taylor.m…");
        expect(middleTruncate("taylor.morgan@mail.dev", 7)).toBe("taylor…");
    });

    it("never leaves too little of the name to tell two addresses of one domain apart", () => {
        for (const budget of ACCOUNT_BUDGETS.filter((b) => b >= ACCOUNT_NAME_BUDGET)) {
            const one = middleTruncate("jordan.lee@acme.example", budget);
            const other = middleTruncate("john.doe@acme.example", budget);
            expect(one, `at ${budget}`).not.toBe(other);
        }
    });

    it("cuts a long address once, from the whole address: one ellipsis, as many characters as the budget allows", () => {
        const cut = middleTruncate("jonathan.ross@anthropic.com", 9);
        expect(cut).toBe("jonathan…");
        expect(cut.match(/…/g)).toHaveLength(1);
    });

    it("cuts a label with no address to its start", () => {
        expect(middleTruncate("Not logged in", 9)).toBe("Not logg…");
    });

    it("drops a key account's mark before it cuts the name", () => {
        expect(middleTruncate("Work key · API", 14)).toBe("Work key · API");
        expect(middleTruncate("Work key · API", 12)).toBe("Work key");
        expect(middleTruncate("Work key · API", 8)).toBe("Work key");
        expect(middleTruncate("Work key · API", 7)).toBe("Work k…");
        const long = "Research team shared evaluation key · API";
        expect(middleTruncate(long, 15)).toBe("Research team…");
        for (const budget of ACCOUNT_BUDGETS) {
            const cut = middleTruncate(long, budget);
            expect(cut).not.toContain("API");
            expect(cut.length).toBeLessThanOrEqual(budget);
        }
    });

    it("never returns more than the budget", () => {
        for (const budget of ACCOUNT_BUDGETS) {
            expect(middleTruncate("someone.long.name@example.org", budget).length).toBeLessThanOrEqual(budget);
        }
    });
});

describe("middleTruncate: two accounts never read alike from the full form up", () => {
    // Each pair differs only at the end of the name, of the domain or of a key's name, or at the domain's start.
    const PAIRS: [string, string][] = [
        ["agent.one@contoso-corp.com", "agent.two@contoso-corp.com"],
        ["taylor.morgan@northwind-traders.com", "taylor.morgan@northwind-traders.co.uk"],
        ["Production key for team A · API", "Production key for team B · API"],
        ["agent.one@northwind-traders.com", "agent.two@northwind-traders.com"],
        ["jonathan.alexander.ross1@example.com", "jonathan.alexander.ross2@example.com"],
        ["christopher.lee@contoso.onmicrosoft.com", "christopher.lee@fabrikam.onmicrosoft.net"],
        ["taylor.morgan@contoso-europe.example.com", "taylor.morgan@contoso-europe.example.org"],
        ["build.bot.staging@example-industries.dev", "build.bot.release@example-industries.dev"],
        ["agent.one@contoso-corp.com (Acme Team)", "agent.two@contoso-corp.com (Acme Team)"],
        ["taylor.morgan@northwind-traders.com (Personal)", "taylor.morgan@northwind-traders.co.uk (Personal)"],
        ["Research team shared evaluation key 1 · API", "Research team shared evaluation key 2 · API"],
        ["Shared service login for the build farm east", "Shared service login for the build farm west"],
    ];

    it.each(PAIRS)("%s and %s", (one, other) => {
        for (const budget of [ACCOUNT_FULL_BUDGET, ...ACCOUNT_SPARE_BUDGETS]) {
            expect(middleTruncate(one, budget), `at ${budget}`).not.toBe(middleTruncate(other, budget));
        }
    });

    it("stays in the budget where no organisation is kept past it", () => {
        for (const budget of [ACCOUNT_FULL_BUDGET, ...ACCOUNT_SPARE_BUDGETS]) {
            for (const label of PAIRS.flat().filter((l) => !l.endsWith(")"))) {
                expect(middleTruncate(label, budget).length, `${label} at ${budget}`).toBeLessThanOrEqual(budget);
            }
        }
    });

    it("keeps a long key's mark", () => {
        expect(middleTruncate("Production key for team A · API", ACCOUNT_FULL_BUDGET)).toBe("Productio…team A · API");
    });
});

describe("chooseMiddleBudget", () => {
    // The account's width at a budget: 8 px a character and a 30 px dot.
    const widthAt = (budget: number) => 30 + budget * 8;

    it("takes the widest budget that keeps the rows", () => {
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, widthAt, (w) => w <= 140)).toBe(12);
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, widthAt, (w) => w <= 200)).toBe(18);
    });

    it("takes none when even the narrowest doesn't fit, so the account shows its letter", () => {
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, widthAt, (w) => w <= 70)).toBeUndefined();
    });

    it("skips a budget that was not measured", () => {
        expect(chooseMiddleBudget(ACCOUNT_BUDGETS, (b) => (b === 9 ? 100 : undefined), () => true)).toBe(9);
    });
});


describe("chooseForms: the account never shows a shorter form in a wider strip", () => {
    // A long address (full 192) with the middle forms at 30 + 8 px a character and a 32 px letter, a readout that
    // spells out (150) or is short (24), and the context reading and Shell, as the strip at about 400 to 700 px.
    const full = { runtime: 168, auth: 192, ctx: 160, hostShell: 72, stats: 150 };
    const compact = { auth: 32, ctx: 112, hostShell: 32, stats: 24 };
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

    /** The lines the strip takes with the forms `chooseForms` picked. */
    const linesAt = (width: number) => {
        const { keys, budget } = chooseForms(order, full, compact, rowsAt(width), { key: "auth", budgets: ACCOUNT_BUDGETS, middle });
        return rowsAt(width)({
            ...full,
            ...Object.fromEntries([...keys].map((k) => [k, compact[k as keyof typeof compact]])),
            ...(keys.has("auth") && budget !== undefined ? { auth: middle[budget] } : {}),
        });
    };
    // The rows the strip keeps at a width: the fewest its compact forms give. A strip that gets a row fewer by
    // giving the account its letter is the one trade the account's form does not win (rows first).
    const rowsKept = (width: number) => rowsAt(width)({ ...full, ...compact });
    // Neighbouring widths with the same rows, the account compact at both (the order keeps it full where it stays full):
    // the pairs where its form must not shrink.
    const compactAt = (w: number) => chooseCompactKeys(order, full, compact, rowsAt(w)).has("auth");
    const sameRows = widths.flatMap((w, i) =>
        i > 0 && rowsKept(w) === rowsKept(widths[i - 1]) && compactAt(w) && compactAt(widths[i - 1]) ? [[widths[i - 1], w]] : []
    );
    const samePicked = widths.flatMap((w, i) =>
        i > 0 && linesAt(w) === linesAt(widths[i - 1]) && after(w) <= ACCOUNT_BUDGETS.length && after(widths[i - 1]) <= ACCOUNT_BUDGETS.length
            ? [[widths[i - 1], w]]
            : []
    );

    it("was not monotone before: a wider strip, with the same rows, gave the account a shorter form", () => {
        expect(sameRows.some(([narrow, wide]) => before(wide) < before(narrow))).toBe(true);
    });

    it("is monotone now: at the same lines, the account's form only grows as the strip widens", () => {
        expect(samePicked.length).toBeGreaterThan(20);
        for (const [narrow, wide] of samePicked) {
            expect(after(wide), `${narrow} px to ${wide} px`).toBeGreaterThanOrEqual(after(narrow));
        }
    });

    it("takes a second line for the name, never a third", () => {
        for (const width of widths) {
            expect(linesAt(width), `lines at ${width} px`).toBeLessThanOrEqual(Math.max(2, rowsKept(width)));
        }
    });

    it("is chooseCompactKeys when there is no ranked slot, or it has no middle form measured", () => {
        const rows = rowsAt(420);
        const plain = [...chooseCompactKeys(order, full, compact, rows)];
        expect([...chooseForms(order, full, compact, rows).keys]).toEqual(plain);
        expect([...chooseForms(order, full, compact, rows, { key: "auth", budgets: ACCOUNT_BUDGETS, middle: {} }).keys]).toEqual(plain);
    });
});

describe("chooseForms: the seat shrinks another only to save a line", () => {
    // The account ("Logged in"), then the seat's tag: "Leader · product", or "Leader".
    const full = { runtime: 168, auth: 152, seat: 200, ctx: 256, hostShell: 72 };
    const compact = { auth: 32, seat: 90, ctx: 112, hostShell: 32 };
    const without = { ...full, seat: 0 };
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: Object.fromEntries(ACCOUNT_BUDGETS.map((b) => [b, 30 + b * 8])) };
    const widths = Array.from({ length: 176 }, (_, i) => 200 + i * 4);

    /** The widths in these forms, the seat left out. */
    const applied = (forms: ReturnType<typeof chooseForms>): Record<string, number> => {
        const out: Record<string, number> = { ...without };
        for (const k of forms.keys) if (k !== "seat") out[k] = compact[k as keyof typeof compact];
        if (forms.budget !== undefined) out.auth = ranked.middle[forms.budget];
        return out;
    };
    /** The rows the seat takes beside these forms, in whichever of its own two forms is better. */
    const seated = (forms: ReturnType<typeof chooseForms>, rows: (w: Record<string, number>) => number) =>
        Math.min(rows({ ...applied(forms), seat: full.seat }), rows({ ...applied(forms), seat: compact.seat }));

    it("leaves every other slot as it is without a seat, where the seat then costs no line", () => {
        let checked = 0;
        for (const width of widths) {
            const rows = rowsAt(width);
            const alone = chooseForms(COMPACT_ORDER, without, compact, rows, ranked);
            if (seated(alone, rows) > rows(applied(alone))) continue;
            checked++;
            const withSeat = chooseForms(COMPACT_ORDER, full, compact, rows, ranked);
            withSeat.keys.delete("seat");
            expect([...withSeat.keys].sort(), `${width} px`).toEqual([...alone.keys].sort());
            expect(withSeat.budget, `${width} px`).toBe(alone.budget);
        }
        expect(checked).toBeGreaterThan(0);
    });

    it("lets the others shorten where the seat would cost a line and that saves it", () => {
        let saved = 0;
        for (const width of widths) {
            const rows = rowsAt(width);
            const alone = chooseForms(COMPACT_ORDER, without, compact, rows, ranked);
            const chosen = chooseForms(COMPACT_ORDER, full, compact, rows, ranked);
            expect(seated(chosen, rows), `${width} px`).toBeLessThanOrEqual(seated(alone, rows));
            if (seated(chosen, rows) < seated(alone, rows)) saved++;
        }
        expect(saved).toBeGreaterThan(0);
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

describe("chooseForms: the words worth a second line", () => {
    // Runtime 172, the account (112, names of 100 / 82 / 64 / 52, letter 16), context, Shell's group, the readout
    // and the tag. Every other word short and both of these kept: 172 + 64 + 76 + 74 + 56 + 42 + 5 gaps = 524.
    const full = { runtime: 172, auth: 112, ctx: 137, hostShell: 93, stats: 71, label: 42 };
    const compact = { auth: 16, ctx: 76, hostShell: 74, stats: 56, label: 14 };
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: { 15: 100, 12: 82, 9: 64, 7: 52 } };
    const at = (width: number) => chooseForms(COMPACT_ORDER, full, compact, rowsAt(width), ranked);

    it("takes a second line rather than cut the tag or the name", () => {
        // One line of 450 would need "A" and "N" (172 + 16 + 76 + 74 + 56 + 14 + 40 = 448).
        const chosen = at(450);
        expect(chosen.keys.has("label")).toBe(false);
        expect(chosen.keys.has("auth")).toBe(false);
    });

    it("stays on one line, the other words short, where the tag and a telling name fit it", () => {
        const chosen = at(530);
        expect([...chosen.keys].sort()).toEqual(["auth", "ctx", "hostShell", "stats"]);
        expect(chosen.budget).toBe(ACCOUNT_NAME_BUDGET);
    });

    it("never shows a name shorter than the telling one while two lines hold it", () => {
        for (let width = 600; width >= 300; width -= 4) {
            const chosen = at(width);
            if (chosen.keys.has("auth")) expect(chosen.budget, `at ${width} px`).toBeGreaterThanOrEqual(ACCOUNT_NAME_BUDGET);
            expect(chosen.keys.has("label"), `at ${width} px`).toBe(false);
        }
    });

    it("gives the words up where two lines can't hold them", () => {
        // 524 in lines of 250 is three lines; "A" and "N" make 448, two.
        const chosen = at(250);
        expect(chosen.keys.has("label") || chosen.budget === undefined).toBe(true);
    });
});

// The strip's own items, as a browser measured them in the app's face and sizes (rounded as the strip rounds them,
// the readout with the fixed boxes of its figures), at every width.
describe("chooseForms with the strip's own widths, 200 to 900 px", () => {
    const measured = { runtime: 172, auth: 144, ctx: 137, stats: 77, hostShell: 93, label: 42 };
    const short = { auth: 18, ctx: 79, stats: 62, hostShell: 75, label: 14 };
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: { 18: 120, 15: 102, 12: 84, 9: 66, 7: 54 } };
    const gap = 5;
    const items = (widths: Record<string, number>) => {
        const folded = foldLabelWidth(widths, widths.label ?? 0, 5);
        return ["seat", "runtime", "auth", "ctx", "stats", "hostShell"].map((key) => ({ key, width: folded[key] ?? 0 }));
    };
    const strip = (seat: number, seatShort: number, available: number) => {
        const full: Record<string, number> = { ...measured, seat };
        const compact: Record<string, number> = { ...short, seat: seatShort };
        const forms = chooseForms(COMPACT_ORDER, full, compact, (w) => lineCost(items(w), available, gap), ranked);
        const widths = { ...full };
        for (const k of forms.keys) widths[k] = compact[k];
        if (forms.budget !== undefined && forms.keys.has("auth")) widths.auth = ranked.middle[forms.budget as 9];
        const account = forms.keys.has("auth") ? (forms.budget ?? 1) : Infinity;
        return { keys: forms.keys, account, lines: bestLines(items(widths), available, gap) };
    };
    /** The seat's tag, long ("Leader · product") and short, or one that has a single form. */
    const seats = [
        ["a long role tag", 110, 50],
        ["a short role tag", 50, 50],
    ] as const;

    it.each(seats)("never shows a shorter name in a wider strip of as many lines, with %s", (_, seat, seatShort) => {
        let before = strip(seat, seatShort, 184);
        for (let available = 185; available <= 884; available++) {
            const now = strip(seat, seatShort, available);
            if (now.lines.length === before.lines.length)
                expect(now.account, `${available} px`).toBeGreaterThanOrEqual(before.account);
            before = now;
        }
    });

    it("keeps the readout on the context reading's line wherever the two fit one", () => {
        for (let available = 184; available <= 884; available++) {
            const { lines } = strip(110, 50, available);
            const line = lines.find((l) => [...l.left, ...l.right].includes("ctx"))!;
            expect([...line.left, ...line.right], `${available} px`).toContain("stats");
        }
    });

    it("cuts a long role tag before it cuts the account's name to a letter", () => {
        for (let available = 184; available <= 884; available++) {
            const { keys, account } = strip(110, 50, available);
            if (account === 1) expect(keys.has("seat"), `${available} px`).toBe(true);
        }
    });
});

describe("spareBudget: the account grows only into room nothing else needs", () => {
    // 400 px is the address whole, 250 px cut to 40; the full form is FULL.auth.
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: { 254: 400, 40: 250, 18: 120 } };
    const spare = [254, 40] as const;
    const at = (width: number, keys: string[] = []) => spareBudget(new Set(keys), FULL, COMPACT, rowsAt(width), ranked, spare);

    it("takes the widest form that costs no line", () => {
        expect(at(1000)).toBe(254);
        expect(at(800)).toBe(40);
        expect(at(672)).toBeUndefined();
    });

    it("counts the room the others' compact forms leave", () => {
        expect(at(672, ["ctx"])).toBe(40);
    });

    it("grows nothing while the account is compact", () => {
        expect(at(1000, ["auth"])).toBeUndefined();
    });

    it("never gives a form narrower than the full one", () => {
        const narrow = { ...ranked, middle: { 254: FULL.auth - 1 } };
        expect(spareBudget(new Set(), FULL, COMPACT, rowsAt(1000), narrow, spare)).toBeUndefined();
    });
});

describe("middleTruncate: an address two accounts share", () => {
    const shared = "taylor.somebody@project-one.iam.example.com (Acme Team)";

    it("keeps the organisation in every form wider than the full one", () => {
        for (const budget of ACCOUNT_SPARE_BUDGETS.filter((b) => b < shared.length)) {
            expect(middleTruncate(shared, budget), `at ${budget}`).toMatch(/….* \(Acme Team\)$/);
        }
        expect(middleTruncate(shared, 56)).toBe(shared);
        expect(middleTruncate(shared, 48)).toBe(`${middleTruncate("taylor.somebody@project-one.iam.example.com", 36)} (Acme Team)`);
    });

    it("keeps within the budget where the organisation and both ends of the address fit", () => {
        // The shortest address that still shows both ends, "ta…dy@p…le.com", beside the organisation.
        for (let budget = 14 + " (Acme Team)".length; budget < shared.length; budget++) {
            expect(middleTruncate(shared, budget).length, `at ${budget}`).toBeLessThanOrEqual(budget);
        }
    });
});

describe("middleTruncate: one way of cutting an address at every width", () => {
    const long = "samantha.longfellow-winter@customer-example.invalid";
    const all = [...ACCOUNT_BUDGETS, ACCOUNT_FULL_BUDGET, ...ACCOUNT_SPARE_BUDGETS];

    it("cuts a long address from its end below the full form, and keeps both its ends from there up", () => {
        for (const budget of all.filter((b) => b < ACCOUNT_FULL_BUDGET)) {
            expect(middleTruncate(long, budget).match(/…/g), `at ${budget}`).toHaveLength(1);
        }
        expect(middleTruncate(long, 22)).toBe("samantha.l…er@c…nvalid");
    });

    it("keeps the end of the name where the domain leaves room, so two like addresses stay apart", () => {
        expect(middleTruncate("alice.dev.one@example.com", 22)).toBe("alice.d…ne@example.com");
        expect(middleTruncate("alice.dev.two@example.com", 22)).toBe("alice.d…wo@example.com");
    });

    const shared = "jonathan.ross@anthropic.example (Organisation)";

    it("keeps the organisation behind a long address", () => {
        expect(middleTruncate(shared, ACCOUNT_FULL_BUDGET)).toBe("jo…ss@a…xample (Organisation)");
        expect(middleTruncate("jonathan.ross@anthropic.example (Acme)", 18)).toBe("jonathan.r… (Acme)");
    });

    it("never says less in a wider chip", () => {
        let kept = false;
        let shown = 0;
        for (let budget = 7; budget <= 60; budget++) {
            const cut = middleTruncate(shared, budget);
            const keeps = cut.endsWith(" (Organisation)");
            expect(keeps || !kept, `the organisation at ${budget}`).toBe(true);
            if (keeps === kept) expect(cut.length, `at ${budget}`).toBeGreaterThanOrEqual(shown);
            kept = keeps;
            shown = cut.length;
        }
        expect(kept).toBe(true);
    });
});

describe("chooseForms: the account is not cut where a narrower strip shows it whole", () => {
    // A short address: its letter saves less than the context reading's short form does.
    const full = { runtime: 100, auth: 60, ctx: 100 };
    const compact = { auth: 20, ctx: 40 };
    const middle = Object.fromEntries(ACCOUNT_BUDGETS.map((b) => [b, 20 + b]));
    const pick = (width: number) =>
        chooseForms(COMPACT_ORDER, full, compact, rowsAt(width, 0), { key: "auth", budgets: ACCOUNT_BUDGETS, middle });

    it("keeps it whole by shortening another slot, at every width where that is enough", () => {
        for (let width = 200; width < 260; width++) {
            const { keys } = pick(width);
            expect(keys.has("auth"), `at ${width} px`).toBe(false);
            expect(keys.has("ctx"), `at ${width} px`).toBe(true);
        }
    });

    it("still cuts it where shortening the others is not enough", () => {
        expect(pick(180).keys.has("auth")).toBe(true);
    });

    it("cuts the account first where it frees the most: no narrower strip shows it whole", () => {
        for (let width = 150; width < 310; width++) {
            const long = chooseForms(COMPACT_ORDER, { runtime: 100, auth: 150, ctx: 60 }, { auth: 20, ctx: 40 }, rowsAt(width, 0), {
                key: "auth",
                budgets: ACCOUNT_BUDGETS,
                middle,
            });
            if (long.keys.has("ctx")) expect(long.keys.has("auth"), `at ${width} px`).toBe(true);
        }
    });
});

describe("chooseFormsAt: a wider strip does not cut what a narrower one shows whole", () => {
    // Lines as packed: under 360 px only the context reading's short form saves one; from 360 to 399 the account's
    // does as well, and it comes first in the order.
    const full = { auth: 150, ctx: 100 };
    const compact = { auth: 20, ctx: 60 };
    const middle = Object.fromEntries(ACCOUNT_BUDGETS.map((b) => [b, 20 + b]));
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle };
    const rowsFor = (widths: Record<string, number>, width: number) => {
        if (width >= 400) return 2;
        return widths.ctx <= 60 || (width >= 360 && widths.auth <= 100) ? 2 : 3;
    };

    it("keeps the account whole from 350 to 390 px", () => {
        expect(chooseForms(COMPACT_ORDER, full, compact, (w) => rowsFor(w, 360), ranked).keys.has("auth")).toBe(true);
        for (const width of [350, 360, 370, 380, 390]) {
            const { keys } = chooseFormsAt(COMPACT_ORDER, full, compact, rowsFor, width, ranked);
            expect([...keys], `at ${width} px`).toEqual(["ctx"]);
        }
    });

    it("still cuts it where no narrower strip of as many lines shows it whole", () => {
        const tight = (widths: Record<string, number>, width: number) => (width >= 400 || widths.auth <= 100 ? 2 : 3);
        expect(chooseFormsAt(COMPACT_ORDER, full, compact, tight, 390, ranked).keys.has("auth")).toBe(true);
    });
});

describe("middleTruncate: the organisation from the shortest name up", () => {
    const at = (budget: number, organisation: string) => middleTruncate(`robin.asher@example.com (${organisation})`, budget);

    it("tells two organisations of one address apart at every width a name is shown", () => {
        for (const budget of [ACCOUNT_NAME_BUDGET, 12, 15, 18, ACCOUNT_FULL_BUDGET]) {
            expect(at(budget, "Acme Team"), `at ${budget}`).toMatch(/\(Acme Team\)$/);
            expect(at(budget, "Personal"), `at ${budget}`).toMatch(/\(Personal\)$/);
        }
    });

    it("may drop it under the shortest name", () => {
        expect(at(7, "Acme Team")).toBe("robin.…");
    });
});

describe("chooseFormsAt: an address longer than its full form", () => {
    // One line: the context reading's short form frees more than the account's would, so a narrow strip shortens it
    // and draws the address whole (170) in the room; from 350 px both fit full, and the address would be cut again.
    const full = { auth: 150, ctx: 200 };
    const compact = { auth: 20, ctx: 60 };
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: { ...Object.fromEntries(ACCOUNT_BUDGETS.map((b) => [b, 20 + b])), 254: 170 } };
    const rowsFor = (widths: Record<string, number>, width: number) => (widths.auth + widths.ctx <= width ? 1 : 2);

    it("is whole at every width from the first that shows it whole", () => {
        for (let width = 230; width <= 420; width++) {
            const { keys, budget } = chooseFormsAt(COMPACT_ORDER, full, compact, rowsFor, width, ranked, ACCOUNT_SPARE_BUDGETS);
            const roomy = spareBudget(keys, full, compact, (w) => rowsFor(w, width), ranked, ACCOUNT_SPARE_BUDGETS);
            expect(budget ?? roomy, `at ${width} px`).toBe(254);
            expect(keys.has("ctx"), `at ${width} px`).toBe(width < 370);
        }
    });
});

describe("chooseFormsAt: a sweep with every slot, lines packed as the strip packs them", () => {
    // A 29-character address at 6.5 px a character beside 20 px of chip.
    const chars = (n: number) => 20 + 6.5 * Math.min(n, 29);
    const full = { runtime: 146, auth: chars(22), ctx: 155, stats: 102, hostShell: 76 };
    const compact = { auth: 30, ctx: 52, stats: 94, hostShell: 39 };
    const budgets = [...ACCOUNT_BUDGETS, ...ACCOUNT_SPARE_BUDGETS];
    const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle: Object.fromEntries(budgets.map((b) => [b, chars(b)])) };
    const rowsAtWidth = (widths: Record<string, number>, width: number) =>
        lineCost(Object.keys(full).map((key) => ({ key, width: widths[key] ?? 0 })), width, 8);

    it("never cuts the address where a narrower strip of as many lines shows it whole", () => {
        const wholeFrom = new Map<number, number>();
        for (let width = 300; width <= 900; width += 2) {
            const { keys, budget } = chooseFormsAt(COMPACT_ORDER, full, compact, rowsAtWidth, width, ranked, ACCOUNT_SPARE_BUDGETS);
            const count = (widths: Record<string, number>) => rowsAtWidth(widths, width);
            const shown = budget ?? spareBudget(keys, full, compact, count, ranked, ACCOUNT_SPARE_BUDGETS);
            const widths = Object.fromEntries(Object.entries(full).map(([k, v]) => [k, keys.has(k) ? compact[k as keyof typeof compact] : v]));
            if (shown !== undefined) widths.auth = chars(shown);
            const lines = Math.ceil(count(widths) - 1e-9);
            if (widths.auth === chars(29)) {
                if (!wholeFrom.has(lines)) wholeFrom.set(lines, width);
            } else {
                expect(wholeFrom.get(lines), `cut at ${width} px (${lines} lines)`).toBeUndefined();
            }
        }
        expect(wholeFrom.size).toBeGreaterThan(0);
    });
});

describe("chooseFormsAt: what it costs", () => {
    // Made-up layouts, the same every run: strips of every slot with addresses of 14 to 40 characters.
    const counted = (layouts: number) => {
        let seed = 7;
        const rnd = (a: number, b: number) => {
            seed = (seed * 48271) % 2147483647;
            return a + (seed % (b - a + 1));
        };
        const keys = ["runtime", "auth", "seat", "stats", "ctx", "hostShell"];
        let calls = 0;
        let most = 0;
        const rowsAtWidth = (widths: Record<string, number>, width: number) => {
            calls++;
            const folded = foldLabelWidth(widths, widths[LABEL_KEY] ?? 0, 8);
            return lineCost(keys.map((key) => ({ key, width: folded[key] ?? 0 })).filter((i) => i.width > 0), width, 8);
        };
        for (let c = 0; c < layouts; c++) {
            const seat: Record<string, number> = c % 3 === 0 ? { seat: rnd(80, 160) } : {};
            const full: Record<string, number> = { runtime: rnd(90, 200), stats: rnd(80, 200), ctx: rnd(70, 260), hostShell: rnd(60, 100), [LABEL_KEY]: rnd(30, 70), ...seat };
            const compact: Record<string, number> = { auth: rnd(20, 34), stats: rnd(50, 70), ctx: rnd(40, 70), hostShell: rnd(28, 40), [LABEL_KEY]: 16, ...(c % 3 === 0 ? { seat: rnd(30, 70) } : {}) };
            const long = c % 2 === 1;
            const chars = long ? rnd(23, 40) : rnd(14, 22);
            const px = (n: number) => 20 + 6.5 * Math.min(n, chars);
            full.auth = px(22);
            const middle = Object.fromEntries([...ACCOUNT_BUDGETS, ...ACCOUNT_SPARE_BUDGETS].map((b) => [b, px(b)]));
            const order = COMPACT_ORDER.filter((k) => full[k]);
            const ranked = { key: "auth", budgets: ACCOUNT_BUDGETS, middle };
            for (let width = 280; width <= 900; width += 7) {
                calls = 0;
                chooseFormsAt(order, full, compact, rowsAtWidth, width, ranked, long ? ACCOUNT_SPARE_BUDGETS : undefined);
                most = Math.max(most, calls);
            }
        }
        return most;
    };

    it("counts rows no more than 300 times at any width", () => {
        expect(counted(60)).toBeLessThanOrEqual(300);
    });
});
