// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The composer strip's forms: which slots show their compact form so the strip keeps to as few rows as it can.
 * Pure functions, no DOM; AgentComposerStrip measures both forms of each slot (hidden probes) and renders the form
 * this picks. The same idea as the top band's priority layout (`top-band/layout.ts`): everything full when it fits;
 * otherwise the slots collapse one at a time in a fixed order until the row fits.
 *
 * Two words are worth a second line: the NATIVE / CONTAINER tag, and an account name long enough to tell two
 * accounts apart (`keptWords`). Every other word goes to keep one line.
 *
 * The order is what collapses first. Never hidden, in any form: the runtime trigger (mode, model, effort), the
 * context reading, the CPU and memory readout, the jump to the last message, the NATIVE / CONTAINER tag and Shell
 * (the strip's one action). The jump arrow has no compact form: it is part of Shell's width at every pane width.
 *
 * Once the account is collapsed, `chooseForms` gives it the widest middle form that collapsing the later slots makes room
 * for, and where a narrower strip would show it full it stays full, so in nearly all cases it is not shorter in a
 * wider strip (`chooseFormsAt`).
 *
 * How far it goes is decided by rows, not by one row: the fewest rows the strip can have is what it gets with every
 * compact form (one row when they fit, else two, ...); the fewest slots then collapse that reach that many rows
 * (of equal counts, the earliest in the order), so a pane keeps whatever full forms it has room for.
 */
import { API_MARK } from "../failure/key-accounts";

/** The agent's role tag. It is not in `COMPACT_ORDER`: beside it another slot is shortened only to save a line (`chooseForms`). */
export const SEAT_KEY = "seat";


/** The NATIVE / CONTAINER tag's key: drawn inside Shell, with a short form of its own. */
export const LABEL_KEY = "label";

/**
 * Collapse order, first to collapse first: the account (to its dot and initial), the context reading (to
 * "392k/1m", Compact to an icon), Shell (to an icon), then the CPU readout, whose compact form is almost as wide
 * as its full one. The tag (to its initial) is last, and only when the others do not bring the rows down.
 */
export const COMPACT_ORDER = ["auth", "ctx", "hostShell", "stats", LABEL_KEY] as const;

/**
 * The tag is drawn inside Shell, so the row layout must not also give it a slot. Its width, and the row's flex
 * `gap` (in the same zoomed pixels) that spaces it from the other Shell children, are added to Shell, and its key
 * is set to 0 so it takes no row of its own. A Shell the strip is not drawing (0) does not gain it. Widths with no
 * measurement of the tag are returned as they are.
 */
export function foldLabelWidth(widths: Record<string, number>, labelWidth: number, gap = 0): Record<string, number> {
    const host = widths.hostShell ?? 0;
    const add = labelWidth > 0 && host > 0 ? labelWidth + gap : 0;
    if (add === 0 && widths[LABEL_KEY] === undefined) return widths;
    return { ...widths, [LABEL_KEY]: 0, ...(add > 0 ? { hostShell: host + add } : {}) };
}

/**
 * The keys that show their compact form. `full` holds every slot's width in its full form and `compact` the width
 * of those that have a compact form (a slot the strip hides measures 0 in `full` and takes no part). `rowCount`
 * says how many rows the strip's layout makes of the slots at the widths it is given. Picks the fewest slots to
 * collapse that bring the layout down to the rows it has with every compact form, and of the sets of that size
 * the one that comes first in `order`. Exhaustive: at most a handful of slots have a compact form.
 */
export function chooseCompactKeys(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number
): Set<string> {
    const candidates = order.filter((k) => (full[k] ?? 0) > 0 && compact[k] !== undefined && compact[k] < full[k]);
    const target = rowCount({ ...full, ...Object.fromEntries(candidates.map((k) => [k, compact[k]])) });
    // The tag is the last word to go: it keeps its word while the others reach the target without it, and where
    // they can't, every one of them has given its up too.
    const spared = order.filter((k) => k !== LABEL_KEY);
    const keys = searchKeys(spared, full, compact, rowCount, target);
    const reached = rowCount({ ...full, ...Object.fromEntries([...keys].map((k) => [k, compact[k]])) }) <= target + 1e-9;
    return reached ? keys : new Set(candidates);
}

/** The fewest slots, earliest in `order` among equal numbers, whose compact forms bring the layout down to `target` rows. */
function searchKeys(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number,
    target: number
): Set<string> {
    const candidates = order.filter((k) => (full[k] ?? 0) > 0 && compact[k] !== undefined && compact[k] < full[k]);
    let best: string[] = candidates;
    let bestCost = [candidates.length, Infinity];
    for (let mask = 0; mask < 1 << candidates.length; mask++) {
        const picked = candidates.filter((_, i) => mask & (1 << i));
        // Cost: how many collapse, then how late in the order they are (an earlier slot is the cheaper to give up).
        const cost = [picked.length, picked.reduce((sum, k) => sum + order.indexOf(k), 0)];
        if (cost[0] > bestCost[0] || (cost[0] === bestCost[0] && cost[1] >= bestCost[1])) continue;
        if (rowCount({ ...full, ...Object.fromEntries(picked.map((k) => [k, compact[k]])) }) > target + 1e-9) continue;
        best = picked;
        bestCost = cost;
    }
    return new Set(best);
}

/** A slot whose compact form has middle forms (the account): its budgets, widest first, and the width it measured at each. */
export interface RankedSlot {
    key: string;
    budgets: readonly number[];
    middle: Readonly<Record<number, number | undefined>>;
}

/** The shortest account name that still tells two accounts apart: nine characters reach into the domain. */
export const ACCOUNT_NAME_BUDGET = 9;

/** How many lines the strip takes with every given compact form on. A row wider than the strip wraps onto another. */
function lines(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number
): number {
    const on = order.filter((k) => (full[k] ?? 0) > 0 && compact[k] !== undefined && compact[k] < full[k]);
    return Math.ceil(rowCount({ ...full, ...Object.fromEntries(on.map((k) => [k, compact[k]])) }) - 1e-9);
}

/** The compact widths with `keep`'s words held: the tag has no short form, the account stops at its shortest name. */
function holding(keep: ReadonlySet<string>, compact: Record<string, number>, ranked?: RankedSlot): Record<string, number> {
    const held = { ...compact };
    if (keep.has(LABEL_KEY)) delete held[LABEL_KEY];
    if (ranked && keep.has(ranked.key)) held[ranked.key] = ranked.middle[ACCOUNT_NAME_BUDGET]!;
    return held;
}

/**
 * The words the strip keeps at this width: the tag's and the account's name where two lines can hold them, and
 * where no form of anything does better than the lines they take. Else they are given up one at a time, the tag's
 * first: it still reads short ("N", "C"), where one letter of an account says nothing.
 */
function keptWords(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number,
    ranked?: RankedSlot
): ReadonlySet<string> {
    const name = ranked?.middle[ACCOUNT_NAME_BUDGET] === undefined ? [] : [ranked.key];
    const allowed = Math.max(2, lines(order, full, compact, rowCount));
    const choices = [[LABEL_KEY, ...name], name, [LABEL_KEY], []].map((words) => new Set(words));
    return choices.find((keep) => lines(order, full, holding(keep, compact, ranked), rowCount) <= allowed) ?? new Set();
}

/**
 * The slots that show their compact form, and the budget of the ranked slot's middle form (none: its one letter).
 * First the words worth a line are held (`keptWords`). Whether the ranked slot is compact at all is then
 * `chooseCompactKeys`' answer, so the order above holds and the rows are the same. With it compact, its form comes
 * before the later collapses: it gets the widest middle form that any collapse of the other slots makes room for,
 * and those collapse only as far as that takes (the fewest, then the earliest in `order`). So at the same rows the
 * slot never shows a shorter form in a wider strip, as it did when a narrower strip had to collapse the view chip,
 * which freed room for a form that the wider one, collapsing only the slot, did not have.
 */
export function chooseForms(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number,
    ranked?: RankedSlot
): { keys: Set<string>; budget: number | undefined } {
    if (!((full[SEAT_KEY] ?? 0) > 0)) return chooseRest(order, full, compact, rowCount, ranked);
    // The seat is fitted into what the others leave: they take the forms they would have without it. Only where it
    // would then cost a line are they chosen again beside its short form: that saves the line, or keeps them from
    // shortening for a line count the seat takes away anyway.
    const without = { ...full, [SEAT_KEY]: 0 };
    const spare = chooseRest(order, without, compact, rowCount, ranked);
    const fitted = withSeat(spare, full, compact, rowCount, ranked);
    const alone = Math.ceil(rowCount(applied(spare, without, compact, ranked)) - 1e-9);
    if (Math.ceil(fitted.rows - 1e-9) <= alone) return fitted.forms;
    const beside = { ...full, [SEAT_KEY]: compact[SEAT_KEY] ?? full[SEAT_KEY] };
    const made = withSeat(chooseRest(order, beside, compact, rowCount, ranked), full, compact, rowCount, ranked);
    return Math.ceil(made.rows - 1e-9) <= Math.ceil(fitted.rows - 1e-9) ? made.forms : fitted.forms;
}

type Forms = { keys: Set<string>; budget: number | undefined };

// The narrower strips `chooseFormsAt` asks, as px under the width, nearest first. Each costs a `chooseForms`, so it
// asks a few: those that most often showed the address whole in made-up layouts.
const NARROWER_OFFSETS = [24, 40, 60, 92, 120] as const;

/**
 * `chooseForms` at `width`, where in nearly all cases a wider strip does not cut the ranked slot that a narrower one
 * of as many lines shows whole (in its full form, or wider, in room to spare: `spare`). Lines are packed, so
 * shortening another slot can be enough at one width and, a little wider, not be called for. The narrower strip's
 * forms fit the wider one, which takes them. Another slot's word is never given up for a longer cut, only for what a
 * narrower strip does.
 *
 * It asks the strips at `NARROWER_OFFSETS` under this one, not every width. A case it misses is cut where a narrower
 * strip shows it whole.
 */
export function chooseFormsAt(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCountAt: (widths: Record<string, number>, width: number) => number,
    width: number,
    ranked?: RankedSlot,
    spare?: readonly number[]
): Forms {
    // A count packs the strip, and the search asks for the same layout again: each is counted once a width.
    const counted = new Map<string, number>();
    const count = (w: number) => (widths: Record<string, number>) => {
        const key = `${w} ${JSON.stringify(widths)}`;
        let rows = counted.get(key);
        if (rows === undefined) counted.set(key, (rows = rowCountAt(widths, w)));
        return rows;
    };
    const here = chooseForms(order, full, compact, count(width), ranked);
    if (!ranked) return here;
    const whole = Math.max(full[ranked.key] ?? 0, ...(spare ?? []).map((budget) => ranked.middle[budget] ?? 0));
    const wholeAt = (forms: Forms, w: number) => {
        const budget = forms.budget ?? (spare && spareBudget(forms.keys, full, compact, count(w), ranked, spare));
        const own = (forms.keys.has(ranked.key) ? compact : full)[ranked.key] ?? 0;
        return (budget === undefined ? own : ranked.middle[budget]!) >= whole;
    };
    if (wholeAt(here, width)) return here;
    // A cost is the lines a layout takes, with a fraction for a pair it splits.
    const costAt = (forms: Forms, w: number) => count(w)(applied(forms, full, compact, ranked));
    const cost = costAt(here, width);
    const linesOf = (value: number) => Math.floor(value + 1e-9);
    const lines = linesOf(cost);
    // Where even the shortest forms of everything else leave no room for it whole, no narrower strip's forms do.
    const shortest = new Set(Object.keys(compact).filter((k) => k !== ranked.key));
    const roomiest = { ...applied({ keys: shortest, budget: undefined }, full, compact), [ranked.key]: whole };
    if (linesOf(count(width)(roomiest)) > lines) return here;

    for (const offset of NARROWER_OFFSETS) {
        const narrower = width - offset;
        if (narrower <= 0) break;
        const there = chooseForms(order, full, compact, count(narrower), ranked);
        if (linesOf(costAt(there, narrower)) > lines) break;
        if (costAt(there, width) <= cost + 1e-9 && wholeAt(there, narrower)) return there;
    }
    return here;
}

/** The widths the slots have in these forms. */
function applied(forms: Forms, full: Record<string, number>, compact: Record<string, number>, ranked?: RankedSlot): Record<string, number> {
    const widths = { ...full };
    for (const k of forms.keys) if (widths[k] > 0) widths[k] = compact[k] ?? full[k];
    if (ranked && forms.budget !== undefined) widths[ranked.key] = ranked.middle[forms.budget]!;
    return widths;
}

/** The seat beside the others' forms: it drops its area only where that saves a row. */
function withSeat(
    others: Forms,
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number,
    ranked?: RankedSlot
): { forms: Forms; rows: number } {
    const keys = new Set(others.keys);
    keys.delete(SEAT_KEY);
    const widths = applied({ keys, budget: others.budget }, full, compact, ranked);
    const narrow = compact[SEAT_KEY];
    let rows = rowCount(widths);
    if (narrow !== undefined) {
        const short = rowCount({ ...widths, [SEAT_KEY]: narrow });
        if (short < rows) {
            keys.add(SEAT_KEY);
            rows = short;
        }
    }
    return { forms: { keys, budget: others.budget }, rows };
}

/** `chooseForms` for every slot but the seat. */
function chooseRest(
    order: readonly string[],
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number,
    ranked?: RankedSlot
): { keys: Set<string>; budget: number | undefined } {
    const keep = keptWords(order, full, compact, rowCount, ranked);
    const held = holding(keep, compact, ranked);
    const candidates = order.filter((k) => (full[k] ?? 0) > 0 && held[k] !== undefined && held[k] < full[k]);
    const target = rowCount({ ...full, ...Object.fromEntries(candidates.map((k) => [k, held[k]])) });
    const keys = chooseCompactKeys(order, full, held, rowCount);
    if (!ranked || !keys.has(ranked.key)) return { keys, budget: undefined };
    const floor = keep.has(ranked.key) ? ACCOUNT_NAME_BUDGET : undefined;
    // With the tag short every word has gone: the account keeps to its floor.
    if (keys.has(LABEL_KEY)) return { keys, budget: floor };
    const others = order.filter((k) => k !== ranked.key && k !== LABEL_KEY);
    const everyOther = Object.fromEntries(others.filter((k) => candidates.includes(k)).map((k) => [k, held[k]]));
    // A slot that frees more than the account would is shortened alone by a narrower strip, which then shows the account
    // full: a wider one must not cut it.
    const saved = (k: string) => full[k] - held[k];
    const narrowerKeepsIt = others.some((k) => candidates.includes(k) && saved(k) > saved(ranked.key));
    if (narrowerKeepsIt && rowCount({ ...full, ...everyOther }) <= target + 1e-9) {
        return { keys: searchKeys(others, full, held, rowCount, target), budget: undefined };
    }
    for (const budget of ranked.budgets) {
        if (floor !== undefined && budget < floor) break;
        const width = ranked.middle[budget];
        // A form that was not measured, or is no narrower than the full one, is no step down.
        if (width === undefined || width >= (full[ranked.key] ?? 0)) continue;
        const widths = { ...full, [ranked.key]: width };
        if (rowCount({ ...widths, ...everyOther }) > target + 1e-9) continue;
        const rest = searchKeys(others, widths, held, rowCount, target);
        return { keys: new Set([ranked.key, ...rest]), budget };
    }
    return { keys, budget: floor };
}

/** The context reading short: "392k / 1.0m" is "392k/1m". Anything else is left as it is. */
export function shortContextText(text: string): string {
    return text.replace(/\s*\/\s*/, "/").replace(/(\d)\.0(?=[a-z]*$)/i, "$1");
}

/** The one letter an account shows when it is tight: the first letter or digit of the label, upper case. */
export function accountInitial(label: string): string {
    const found = label.match(/[\p{L}\p{N}]/u);
    return found ? found[0].toUpperCase() : "?";
}

/**
 * How many characters (the ellipsis counted) a tight account may show between its full label and its one letter,
 * widest first. The strip measures the account at each and gives it the widest that keeps the rows it has.
 */
export const ACCOUNT_BUDGETS = [18, 15, 12, 9, 7] as const;

/**
 * The account's forms wider than its full one, which cuts an address to 22 characters, widest first. The first is any
 * address whole (none is longer). They are drawn only in room no other slot needs (`spareBudget`).
 */
export const ACCOUNT_SPARE_BUDGETS = [254, 72, 64, 56, 48, 40, 32, 26] as const;

/**
 * How far the ranked slot's full form can grow into room the chosen forms leave over: the widest of `spare` that costs
 * the strip nothing (no line more, nothing run over, no pair split). The other slots keep the forms they have. None
 * when the slot is compact, or nothing wider than its full form fits.
 */
export function spareBudget(
    keys: ReadonlySet<string>,
    full: Record<string, number>,
    compact: Record<string, number>,
    rowCount: (widths: Record<string, number>) => number,
    ranked: RankedSlot,
    spare: readonly number[]
): number | undefined {
    if (keys.has(ranked.key)) return undefined;
    const widths = applied({ keys: new Set(keys), budget: undefined }, full, compact);
    const cost = rowCount(widths);
    return spare.find((budget) => {
        const width = ranked.middle[budget];
        return width !== undefined && width > (widths[ranked.key] ?? 0) && rowCount({ ...widths, [ranked.key]: width }) <= cost + 1e-9;
    });
}

/** How much of the name a cut address shows before its domain is worth keeping. */
const MIN_NAME_CHARS = 4;

/** How much of the name's end a cut address keeps: what tells `…one@` from `…two@`. */
const NAME_TAIL = 2;

/** How long an address is in the account's full form. */
export const ACCOUNT_FULL_BUDGET = 22;

/**
 * An address cut to `budget` characters, the ellipsis counted, the one way the chip cuts it at every width: the start
 * of the local part and the whole domain when the domain fits beside at least four characters of the name
 * ("taylo…@mail.dev"), with the name's end too once there is room for both ("alice.d…ne@example.com"), else the start
 * of the address ("taylor.m…"): "t…@mail.dev" would not tell one account from another. A label that already fits is
 * left as it is. From the full form up, two labels that differ at the end of the name, of the domain or of a key's
 * name do not come out the same: those ends stay, whichever part has to give.
 */
export function middleTruncate(label: string, budget: number): string {
    return cutLabel(label, budget, budget >= ACCOUNT_FULL_BUDGET);
}

/** How much of a long domain's end, or of a long name with no address, tells it from another. */
const END_TAIL = 6;

/** The fewest characters a domain is cut to where its end has to show ("c…rp.com"). */
const MIN_DOMAIN_CHARS = END_TAIL + 2;

/** `text` in `max` characters, its start and its last `tail` around one ellipsis. */
function keepEnds(text: string, max: number, tail: number): string {
    return text.length <= max ? text : `${text.slice(0, Math.max(1, max - 1 - tail))}…${text.slice(-tail)}`;
}

/** `middleTruncate`; `apart`: the label's ends stay, past the budget where an organisation leaves too little of it. */
function cutLabel(label: string, budget: number, apart: boolean): string {
    if (label.length <= budget) return label;
    // A key account's label ends in its mark ("Work key · API"): the mark goes first, and the name is cut only when
    // it does not fit on its own.
    const mark = ` · ${API_MARK}`;
    if (label.endsWith(mark)) {
        const name = label.slice(0, -mark.length);
        if (name.length <= budget) return name;
        return apart ? `${keepEnds(name, budget - mark.length, END_TAIL)}${mark}` : `${name.slice(0, Math.max(1, budget - 1)).trimEnd()}…`;
    }
    // Two accounts can share an address, and the organisation after it tells them apart: from the shortest name up,
    // the address is cut and the organisation kept, past the budget where the two don't fit in it.
    const shared = /^([^\s@]+@[^\s@]+)( \(.+\))$/.exec(label);
    if (shared && budget >= ACCOUNT_NAME_BUDGET) {
        return cutLabel(shared[1], Math.max(budget - shared[2].length, MIN_NAME_CHARS + 1), apart) + shared[2];
    }
    const at = label.lastIndexOf("@");
    const domain = at > 0 ? label.slice(at) : "";
    const keep = budget - domain.length - 1;
    if (domain && keep >= Math.min(MIN_NAME_CHARS, at)) {
        const tail = keep >= MIN_NAME_CHARS + (apart ? 0 : NAME_TAIL) ? NAME_TAIL : 0;
        return `${label.slice(0, keep - tail)}…${label.slice(at - tail, at)}${domain}`;
    }
    if (!apart) return `${label.slice(0, Math.max(1, budget - 1))}…`;
    if (!domain) return keepEnds(label, budget, END_TAIL);
    // The domain doesn't fit: the name stays whole where that leaves the domain its end, else it keeps both its ends.
    const name = keepEnds(label.slice(0, at), Math.max(NAME_TAIL * 2 + 1, budget - 1 - MIN_DOMAIN_CHARS), NAME_TAIL);
    return `${name}@${keepEnds(domain.slice(1), Math.max(MIN_DOMAIN_CHARS, budget - 1 - name.length), END_TAIL)}`;
}

/**
 * The widest budget whose width still keeps the strip to the rows it has, or none (the account then shows its one
 * letter). `widthAt` is the account's measured width at a budget (none when it hasn't been measured), `fits` says
 * whether the strip keeps its rows with the account that wide.
 */
export function chooseMiddleBudget(
    budgets: readonly number[],
    widthAt: (budget: number) => number | undefined,
    fits: (width: number) => boolean
): number | undefined {
    return budgets.find((budget) => {
        const width = widthAt(budget);
        return width !== undefined && fits(width);
    });
}
