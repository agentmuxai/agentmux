// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The strip's measured layout through the component: the real widths its
 * observers report decide how many lines there are, which slots share one,
 * what stays put and what a measurement is rounded to. jsdom has no layout,
 * so a fake ResizeObserver delivers the strip width and
 * `getBoundingClientRect` answers from a table of widths per element.
 * The line arithmetic itself is in composer-lines.test.ts; the unmeasured
 * fallback and the slots' content are in AgentComposerStrip.test.tsx.
 */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";


import { AgentComposerStrip } from "./AgentComposerStrip";
import { ACCOUNT_FULL_BUDGET, middleTruncate } from "./composer-forms";
import { createShownLines, SETTLE_MS } from "./composer-lines-view";

vi.mock("../runtime-apply", () => ({ applyRuntimeChange: vi.fn().mockResolvedValue(undefined) }));

// The pane's readout: figures there or not, and a plain stand-in for the badge, which draws a tooltip.
const readout = vi.hoisted(() => ({ on: false }));
vi.mock("@/app/hook/useBlockStats", () => ({
    useBlockStats: () => () => (readout.on ? { cpu: 1, mem: 1, peak: 1, pids: 1 } : null),
}));
vi.mock("@/element/blockstats", () => ({
    BlockStatsBadge: (p: { form?: string }) => (
        <span class="block-stats-badge" data-form={p.form}>
            {p.form}
        </span>
    ),
}));

type ROCallback = (entries: ResizeObserverEntry[]) => void;
interface FakeRecord {
    cb: ROCallback;
    targets: Set<Element>;
    disconnected: boolean;
}
let observers: FakeRecord[] = [];
class FakeResizeObserver {
    private rec: FakeRecord;
    constructor(cb: ROCallback) {
        this.rec = { cb, targets: new Set(), disconnected: false };
        observers.push(this.rec);
    }
    observe(el: Element): void {
        this.rec.targets.add(el);
    }
    unobserve(el: Element): void {
        this.rec.targets.delete(el);
    }
    disconnect(): void {
        this.rec.targets.clear();
        this.rec.disconnected = true;
    }
}

/** The width each measured element reports, by what it is. The rows element reports the strip width. */
const widths: Record<string, number> = {};
let rowsWidth = 0;
let outerWidth = 0;
let columnGap = "0px";
let spaceTwo = "";
/** The width of each hidden probe, by its `data-probe` ("auth:full", "auth:compact"). None: nothing to choose forms from. */
const probeWidths: Record<string, number> = {};
const SELECTORS: [string, string][] = [
    [".agent-runtime-dropup-trigger", "runtime"],
    [".agent-composer-strip-auth", "auth"],
    [".agent-session-stats-trigger", "ctxReading"],
    [".agent-composer-strip-compact-btn", "compact"],
    [".agent-composer-strip-log-btn", "shell"],
    [".runtime-badge", "badge"],
    [".agent-composer-strip-view", "view"],
    [".block-stats-badge", "stats"],
    [".agent-composer-strip-seat", "seat"],
];
function widthOf(el: Element): number {
    const probe = el.getAttribute("data-probe");
    if (probe) return probeWidths[probe] ?? 0;
    if (el.classList.contains("agent-composer-strip-rows")) return rowsWidth;
    if (el.classList.contains("agent-composer-strip")) return outerWidth;
    for (const [selector, name] of SELECTORS) if (el.matches(selector)) return widths[name] ?? 0;
    return 0;
}

const realRect = Element.prototype.getBoundingClientRect;
const realComputedStyle = window.getComputedStyle;

beforeEach(() => {
    observers = [];
    for (const k of Object.keys(widths)) delete widths[k];
    Object.assign(widths, { runtime: 120, auth: 100, ctxReading: 90, compact: 70, shell: 50, badge: 60 });
    for (const k of Object.keys(probeWidths)) delete probeWidths[k];
    readout.on = false;
    rowsWidth = 0;
    outerWidth = 100;
    columnGap = "0px";
    spaceTwo = "";
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    Element.prototype.getBoundingClientRect = function (this: Element): DOMRect {
        const w = widthOf(this);
        return { width: w, height: 20, top: 0, left: 0, right: w, bottom: 20, x: 0, y: 0, toJSON() {} } as DOMRect;
    };
    window.getComputedStyle = (() =>
        ({ columnGap, getPropertyValue: () => spaceTwo }) as unknown as CSSStyleDeclaration) as typeof window.getComputedStyle;
});

afterEach(() => {
    cleanup();
    Element.prototype.getBoundingClientRect = realRect;
    window.getComputedStyle = realComputedStyle;
    vi.unstubAllGlobals();
});

const baseProps = {
    logOpen: false,
    onToggleLog: () => {},
    providerId: "claude",
    blockId: "b1",
    blockAtom: () => ({ meta: {} }) as never,
    authStatus: "authenticated" as const,
    contextTokens: 50_000,
    contextWindow: 200_000,
    onCompact: () => {},
    agentMode: "host",
};

function renderStrip(extra: Partial<Parameters<typeof AgentComposerStrip>[0]> = {}) {
    const utils = render(() => <AgentComposerStrip {...baseProps} {...extra} />);
    const strip = utils.container.querySelector(".agent-composer-strip") as HTMLElement;
    // The strip's own layout width, which the zoom ratio divides the rect by.
    Object.defineProperty(strip, "clientWidth", { configurable: true, value: 100 });
    return { ...utils, strip };
}

function slotKey(slot: Element): string {
    if (slot.querySelector(".block-stats-badge")) return "stats";
    if (slot.querySelector(".agent-composer-strip-log-btn")) return "hostShell";
    if (slot.querySelector(".agent-runtime-dropup-trigger")) return "runtime";
    if (slot.querySelector(".agent-composer-strip-auth")) return "auth";
    return "ctx";
}
function layout(container: HTMLElement): { left: string[]; right: string[] }[] {
    const keys = (row: Element, side: string) =>
        [...row.querySelectorAll(`:scope > .agent-composer-strip-row-${side} > .agent-composer-strip-slot-measure`)].map(slotKey);
    return [...container.querySelectorAll(".agent-composer-strip-row")].map((row) => ({ left: keys(row, "left"), right: keys(row, "right") }));
}

/** The observer reports a new width for the rows element, as the browser would after a layout. */
function resizeTo(container: HTMLElement, width: number): void {
    rowsWidth = width;
    const rows = container.querySelector(".agent-composer-strip-rows")!;
    for (const o of observers) if (o.targets.has(rows)) o.cb([{ target: rows } as ResizeObserverEntry]);
}

const ONE_ROW = [{ left: ["runtime", "auth"], right: ["ctx", "hostShell"] }];
const TWO_ROWS = [
    { left: ["auth"], right: ["ctx"] },
    { left: ["runtime"], right: ["hostShell"] },
];

/** The narrowest strip, in px, on which everything shares one row. */
function narrowestOneRow(container: HTMLElement): number {
    for (let w = 100; w <= 900; w++) {
        resizeTo(container, w);
        if (layout(container).length === 1) return w;
    }
    return -1;
}

describe("AgentComposerStrip — measured row layout", () => {
    it("shows the fixed-side single row until the strip has reported a width", () => {
        const { container } = renderStrip();
        expect(layout(container)).toEqual(ONE_ROW);
    });

    it("keeps everything on one row when the slots and their gaps fit", () => {
        const { container } = renderStrip();
        resizeTo(container, 1000);
        expect(layout(container)).toEqual(ONE_ROW);
    });

    it("splits into two balanced rows, each with content on both sides, when they don't", () => {
        const { container } = renderStrip();
        resizeTo(container, 400);
        expect(layout(container)).toEqual(TWO_ROWS);
    });

    it("gives each item a line of its own in a very narrow strip", () => {
        const { container } = renderStrip();
        resizeTo(container, 150);
        expect(layout(container)).toEqual([
            { left: ["auth"], right: [] },
            { left: [], right: ["ctx"] },
            { left: ["runtime"], right: [] },
            { left: [], right: ["hostShell"] },
        ]);
    });

    it("is exactly as wide as its slots and the gaps between them: 120 + 100 + 160 + 110 + 3 x 8", () => {
        const { container } = renderStrip();
        expect(narrowestOneRow(container)).toBe(514);
        resizeTo(container, 513);
        expect(layout(container)).toEqual(TWO_ROWS);
    });

    it("takes the ticking context reading in whole pixels, with no spare room rounded in", () => {
        const { container } = renderStrip();
        widths.ctxReading = 83;
        expect(narrowestOneRow(container)).toBe(507);
        widths.ctxReading = 90.2;
        expect(narrowestOneRow(container)).toBe(515);
        // Two width searches, one pixel at a time: close to the default 5 s on a busy CI runner.
    }, 20_000);

    it("rounds a slot up to a whole pixel", () => {
        const { container } = renderStrip();
        widths.auth = 96.2;
        expect(narrowestOneRow(container)).toBe(511);
    });

    it("adds the column gap between the children of a multi-child slot", () => {
        columnGap = "4px";
        const { container } = renderStrip();
        expect(narrowestOneRow(container)).toBe(522);
    });

    it("scales the gaps by the strip's zoom (its rect over its layout width)", () => {
        columnGap = "4px";
        outerWidth = 200;
        const { container } = renderStrip();
        expect(narrowestOneRow(container)).toBe(554);
    });

    it("scales the gap inside a multi-child slot by the zoom as well, not only the gap between slots", () => {
        columnGap = "10px";
        outerWidth = 200;
        const { container } = renderStrip();
        // 120 + 100 + (160 + 20) + (110 + 20) = 530, plus 3 gaps of 8 x 2.
        expect(narrowestOneRow(container)).toBe(578);
    });

    it("measures a slot again when only what it says changes (the model button gaining a warning)", async () => {
        const { container } = renderStrip();
        resizeTo(container, 520);
        expect(layout(container)).toEqual(ONE_ROW);
        widths.runtime = 134;
        const button = container.querySelector(".agent-runtime-dropup-trigger")!;
        const reads = vi.spyOn(Element.prototype, "getBoundingClientRect");
        button.append(" \u26a0");
        await Promise.resolve();
        button.append("!");
        await Promise.resolve();
        await new Promise((done) => requestAnimationFrame(done));
        expect(layout(container)).toEqual(TWO_ROWS);
        // Both edits in one frame's measurement.
        expect(reads.mock.contexts.filter((el) => el === button)).toHaveLength(1);
    });

    it("draws everything on a line one gap apart, the gap the line arithmetic adds", () => {
        const scss = readFileSync(resolve(__dirname, "../styles/_composer-strip.scss"), "utf8");
        for (const rule of [".agent-composer-strip-row-left", ".agent-composer-strip-row-right", ".agent-composer-strip-probe", ".agent-composer-strip-row"]) {
            const body = scss.split(`\n${rule} {`).at(-1)?.split("\n}")[0];
            expect(body, rule).toMatch(/\bgap: var\(--space-2\);/);
        }
    });

    it("reads the gap between a row's children from --space-2, 8 px when it can't", () => {
        spaceTwo = "12";
        const { container } = renderStrip();
        expect(narrowestOneRow(container)).toBe(526);
    });

    it("measures again when only the strip width changes, so a slot a container query hid drops out", () => {
        const { container } = renderStrip();
        resizeTo(container, 450);
        expect(layout(container)).toEqual(TWO_ROWS);
        widths.auth = 0;
        resizeTo(container, 451);
        expect(layout(container)).toEqual([{ left: ["runtime", "auth"], right: ["ctx", "hostShell"] }]);
    });

    it("keeps a slot that measures 0 px out of the pairing and folds it into the last row on its own side", () => {
        widths.auth = 0;
        const { container } = renderStrip();
        resizeTo(container, 300);
        expect(layout(container)).toEqual([
            { left: [], right: ["ctx"] },
            { left: ["runtime", "auth"], right: ["hostShell"] },
        ]);
    });
});

describe("AgentComposerStrip — a hidden slot", () => {
    it("on the right folds into the last row's right side", () => {
        widths.ctxReading = 0;
        widths.compact = 0;
        const { container } = renderStrip();
        resizeTo(container, 300);
        expect(layout(container)).toEqual([
            { left: ["auth"], right: [] },
            { left: ["runtime"], right: ["ctx", "hostShell"] },
        ]);
    });
});

describe("AgentComposerStrip — what stays put", () => {
    it("keeps the model button and Shell the same elements when the line count changes", () => {
        const { container } = renderStrip();
        resizeTo(container, 1000);
        const runtime = container.querySelector(".agent-runtime-dropup-trigger");
        const shell = container.querySelector(".agent-composer-strip-log-btn");
        expect(runtime).not.toBeNull();
        for (const [width, lines] of [[400, 2], [150, 4], [1000, 1]]) {
            resizeTo(container, width);
            expect(layout(container).length).toBe(lines);
            expect(container.querySelector(".agent-runtime-dropup-trigger")).toBe(runtime);
            expect(container.querySelector(".agent-composer-strip-log-btn")).toBe(shell);
        }
    });

    it("keeps Shell on the last line, and the model button with it where the two fit", () => {
        const { container } = renderStrip();
        for (const w of [1000, 400, 150]) {
            resizeTo(container, w);
            const last = layout(container).at(-1)!;
            expect(last.right.at(-1), `at ${w}`).toBe("hostShell");
            expect(last.left.includes("runtime"), `at ${w}`).toBe(w > 150);
        }
    });

    it("moves nothing while the pointer is on it, and catches up when it leaves", async () => {
        vi.useFakeTimers();
        const [size, setSize] = createSignal(200_000);
        const { container } = render(() => <AgentComposerStrip {...baseProps} contextWindow={size()} />);
        const strip = container.querySelector(".agent-composer-strip") as HTMLElement;
        Object.defineProperty(strip, "clientWidth", { configurable: true, value: 100 });
        resizeTo(container, 514);
        vi.advanceTimersByTime(SETTLE_MS + 1);
        expect(layout(container).length).toBe(1);
        fireEvent.pointerEnter(strip);
        widths.ctxReading = 120;
        setSize(1_000_000);
        // The changed text is measured in the next frame.
        await vi.advanceTimersByTimeAsync(20);
        expect(layout(container).length).toBe(1);
        fireEvent.pointerLeave(strip);
        expect(layout(container).length).toBe(2);
        vi.useRealTimers();
    });

    it("moves nothing while a popover of its own is open, and catches up when it closes", async () => {
        vi.useFakeTimers();
        const [size, setSize] = createSignal(200_000);
        const { container } = render(() => <AgentComposerStrip {...baseProps} contextWindow={size()} />);
        const strip = container.querySelector(".agent-composer-strip") as HTMLElement;
        Object.defineProperty(strip, "clientWidth", { configurable: true, value: 100 });
        resizeTo(container, 514);
        vi.advanceTimersByTime(SETTLE_MS + 1);
        expect(layout(container).length).toBe(1);
        // What a popover's button says while it is open; closing it changes no width and no pointer.
        const opener = container.querySelector(".agent-composer-strip-compact-btn") as HTMLElement;
        opener.setAttribute("aria-expanded", "true");
        widths.ctxReading = 120;
        setSize(1_000_000);
        await vi.advanceTimersByTimeAsync(20);
        expect(layout(container).length).toBe(1);
        opener.setAttribute("aria-expanded", "false");
        await vi.advanceTimersByTimeAsync(0);
        expect(layout(container).length).toBe(2);
        vi.useRealTimers();
    });

    it("takes a turn's end that came while it was held, once it is let go", () => {
        vi.useFakeTimers();
        const [widths, setWidths] = createSignal<Record<string, number>>({ ctx: 100, hostShell: 100 });
        const [busy, setBusy] = createSignal(true);
        const [pointed, setPointed] = createSignal(false);
        const { lines, dispose } = createRoot((dispose) => ({
            lines: createShownLines({
                keys: () => ["ctx", "hostShell"],
                widths,
                stripWidth: () => 150,
                metrics: () => ({ gap: 8, key: "" }),
                busy,
                pointed,
                strip: () => undefined,
            }),
            dispose,
        }));
        expect(lines().length).toBe(2);
        vi.advanceTimersByTime(SETTLE_MS + 1);
        setPointed(true);
        // One line would hold them now, with less to spare than a mid-turn rearrangement asks for.
        setWidths({ ctx: 40, hostShell: 100 });
        setBusy(false);
        expect(lines().length).toBe(2);
        setPointed(false);
        expect(lines().length).toBe(1);
        dispose();
        vi.useRealTimers();
    });

    it("keeps focus on a button that is moved to another line", () => {
        const { container } = renderStrip();
        resizeTo(container, 1000);
        const compact = real(container, ".agent-composer-strip-compact-btn");
        compact.focus();
        resizeTo(container, 150);
        expect(document.activeElement).toBe(compact);
    });
});

describe("AgentComposerStrip — the observer", () => {
    it("watches the rows element and lets go of it on unmount", () => {
        const { container, unmount } = renderStrip();
        const rows = container.querySelector(".agent-composer-strip-rows")!;
        expect(observers.some((o) => o.targets.has(rows))).toBe(true);
        unmount();
        expect(observers.every((o) => o.disconnected)).toBe(true);
    });
});

// Both forms of a slot, as the hidden probes measure them. The full ones match the slot widths above,
// so one row takes 120 + 100 + 160 + 110 + 3 x 8 = 514.
const PROBES = {
    "auth:full": 100,
    "auth:compact": 32,
    "ctx:full": 160,
    "ctx:compact": 112,
    "hostShell:full": 110,
    "hostShell:compact": 32,
};

/** The first match outside the hidden probes, which draw the same elements. */
function real(container: HTMLElement, selector: string): HTMLElement {
    const found = [...container.querySelectorAll<HTMLElement>(selector)].find((el) => !el.closest(".agent-composer-strip-probes"));
    if (!found) throw new Error(`no ${selector} outside the probes`);
    return found;
}

describe("AgentComposerStrip — compact forms", () => {
    const withProbes = () => Object.assign(probeWidths, PROBES);
    const authed = { authEmail: "alice@example.com" };
    // The account's letter frees more than any other short form does, so it is the first to give way at every width.
    // (With `PROBES` as they are Shell frees more, and a narrower strip then keeps the address whole.)
    const withAccountFirst = () => Object.assign(probeWidths, { ...PROBES, "auth:compact": 20 });

    it("keeps every slot in its full form while they fit one row", () => {
        withProbes();
        const { container } = renderStrip(authed);
        resizeTo(container, 520);
        expect(layout(container)).toEqual(ONE_ROW);
        expect(real(container, ".agent-composer-strip-auth").textContent).toContain("alice");
        expect(real(container, ".agent-composer-strip-compact-btn").textContent).toBe("Compact");
        expect(real(container, ".agent-composer-strip-log-btn").textContent).toBe("Shell");
    });

    it("never cuts an address that a narrower strip shows whole", () => {
        withProbes();
        const { container } = renderStrip(authed);
        const whole = () => real(container, ".agent-composer-strip-auth").textContent === authed.authEmail;
        let cut = false;
        for (let width = 540; width >= 320; width -= 2) {
            resizeTo(container, width);
            expect(whole() && cut, `whole again at ${width} px`).toBe(false);
            cut ||= !whole();
        }
        expect(cut).toBe(true);
    });

    it("shrinks the account first, then the context reading, then Shell, and stays on one row", () => {
        withAccountFirst();
        const { container } = renderStrip(authed);
        const shell = () => real(container, ".agent-composer-strip-log-btn");
        const compactBtn = () => real(container, ".agent-composer-strip-compact-btn");
        const auth = () => real(container, ".agent-composer-strip-auth");

        resizeTo(container, 460);
        expect(layout(container)).toEqual(ONE_ROW);
        expect(auth().textContent).toBe("A");
        expect(compactBtn().textContent).toBe("Compact");
        expect(shell().textContent).toBe("Shell");

        resizeTo(container, 400);
        expect(layout(container)).toEqual(ONE_ROW);
        expect(compactBtn().getAttribute("aria-label")).toBe("Compact");
        expect(compactBtn().textContent).toBe("");
        expect(shell().textContent).toBe("Shell");

        resizeTo(container, 320);
        expect(layout(container)).toEqual(ONE_ROW);
        expect(shell().getAttribute("aria-label")).toBe("Shell");
        expect(shell().textContent).toBe("");
    });

    it("is one row down to 320 px with the compact forms, 520 px without", () => {
        withProbes();
        const { container } = renderStrip(authed);
        expect(narrowestOneRow(container)).toBe(320);
    });

    it("wraps only when even the compact forms don't fit, and keeps the full forms where they cost no row", () => {
        withProbes();
        const { container } = renderStrip(authed);
        resizeTo(container, 300);
        expect(layout(container).length).toBeGreaterThan(1);
        // The compact forms make as many rows as the full ones here, so nothing is shrunk for nothing.
        expect(real(container, ".agent-composer-strip-auth").textContent).toContain("alice");
        expect(real(container, ".agent-composer-strip-log-btn").textContent).toBe("Shell");
    });

    it("uses every compact form that saves a row when one row is out of reach", () => {
        withProbes();
        const { container } = renderStrip(authed);
        resizeTo(container, 280);
        const rows = layout(container).length;
        expect(rows).toBeGreaterThan(1);
        resizeTo(container, 1000);
        expect(layout(container).length).toBe(1);
    });

    it("gives the full forms back when the strip widens", () => {
        withProbes();
        const { container } = renderStrip(authed);
        resizeTo(container, 320);
        resizeTo(container, 1000);
        expect(real(container, ".agent-composer-strip-auth").textContent).toContain("alice");
        expect(real(container, ".agent-composer-strip-log-btn").textContent).toBe("Shell");
    });

    it("marks a signed-out account with ! when it is tight, the full label in its accessible name", () => {
        withAccountFirst();
        const { container } = renderStrip({ authStatus: "unauthenticated" });
        resizeTo(container, 400);
        const auth = real(container, ".agent-composer-strip-auth");
        expect(auth.textContent).toBe("!");
        const named = auth.querySelector("[aria-label]");
        expect(named?.getAttribute("aria-label")).toBe("Not logged in");
        expect(named?.getAttribute("role")).toBe("img");
    });

    it("counts a slot the strip hides (0 px) as taking no room, so the others collapse no earlier than they must", () => {
        withProbes();
        widths.auth = 0;
        const { container } = renderStrip(authed);
        // Without the account: 120 + 160 + 112 + 2 x 8 = 408 in full forms.
        resizeTo(container, 408);
        expect(layout(container).length).toBe(1);
        expect(real(container, ".agent-composer-strip-compact-btn").textContent).toBe("Compact");
        expect(real(container, ".agent-composer-strip-log-btn").textContent).toBe("Shell");
    });

    it("leaves the forms alone until the probes report a width", () => {
        const { container } = renderStrip(authed);
        resizeTo(container, 200);
        expect(real(container, ".agent-composer-strip-auth").textContent).toContain("alice");
        expect(real(container, ".agent-composer-strip-log-btn").textContent).toBe("Shell");
    });

    it("measures a probe again when its own width changes at a constant strip width (the readout gaining digits)", () => {
        readout.on = true;
        widths.stats = 80;
        Object.assign(probeWidths, PROBES, { "stats:full": 80, "stats:compact": 56 });
        const { container } = renderStrip({ authEmail: "alice@example.com" });
        resizeTo(container, 408);
        expect(real(container, ".block-stats-badge").dataset.form).toBe("full");
        // The live figures grow: the probe is 200 px now, the strip is the same width.
        probeWidths["stats:full"] = 200;
        for (const o of observers) {
            if ([...o.targets].some((t) => (t as HTMLElement).dataset?.probe === "stats:full")) o.cb([]);
        }
        expect(real(container, ".block-stats-badge").dataset.form).toBe("compact");
    });

    it("keeps the probes out of the rows, hidden from assistive tech and inert", () => {
        withProbes();
        const { container } = renderStrip(authed);
        resizeTo(container, 400);
        const probes = container.querySelector(".agent-composer-strip-probes")!;
        expect(probes.getAttribute("aria-hidden")).toBe("true");
        expect(probes.hasAttribute("inert")).toBe(true);
        expect(probes.closest(".agent-composer-strip-rows")).toBeNull();
        // Three slots and the tag in two forms each, and the account's five middle forms (composer-forms.ts
        // ACCOUNT_BUDGETS).
        expect(probes.querySelectorAll("[data-probe]").length).toBe(8 + 5);
    });

    it("measures the account's eight wider forms only while the chip cuts its address", () => {
        withProbes();
        const [email, setEmail] = createSignal("a@up.example");
        const { container } = render(() => <AgentComposerStrip {...baseProps} authEmail={email()} />);
        resizeTo(container, 400);
        const count = () => container.querySelectorAll(".agent-composer-strip-probes [data-probe]").length;
        expect(count()).toBe(8 + 5);
        setEmail("sa-with-a-long-name@project-one.iam.example.com");
        expect(count()).toBe(8 + 5 + 8);
        setEmail("a@up.example");
        expect(count()).toBe(8 + 5);
    });

    it("shows an address whole when the strip has room to spare, and never takes another slot's word for it", () => {
        // Whole, the address is 100 px wider than its 22-character form.
        Object.assign(probeWidths, PROBES, { "auth:b254": PROBES["auth:full"] + 100 });
        const email = "sa-with-a-long-name@project-one.iam.example.com";
        const { container } = renderStrip({ authEmail: email });
        const chip = () => real(container, ".agent-composer-strip-auth").textContent;
        const words = () => [".agent-composer-strip-compact-btn", ".agent-composer-strip-log-btn"].map((s) => real(container, s).textContent);
        resizeTo(container, 1000);
        expect(chip()).toBe(email);
        resizeTo(container, 614); // 120 + 200 + 160 + 110 + 3 x 8
        expect(chip()).toBe(email);
        resizeTo(container, 613);
        expect(chip()).toBe(middleTruncate(email, ACCOUNT_FULL_BUDGET));
        expect(words()).toEqual(["Compact", "Shell"]);
        expect(layout(container)).toEqual(ONE_ROW);
    });
});

describe("AgentComposerStrip — the CPU and memory readout", () => {
    const keysOf = (container: HTMLElement) => layout(container).flatMap((r) => [...r.left, ...r.right]);

    it("is no slot until the pane has its first figures", () => {
        const { container } = renderStrip();
        resizeTo(container, 1000);
        expect(keysOf(container)).not.toContain("stats");
        expect(container.querySelector(".block-stats-badge")).toBeNull();
    });

    it("is a slot of the strip beside the context reading, in the full form when the row has room", () => {
        readout.on = true;
        widths.stats = 80;
        const { container } = renderStrip();
        resizeTo(container, 1000);
        const keys = keysOf(container);
        // On the right, passive slots sit on the inner side: the readout, then the context reading, then Shell.
        expect(keys.slice(keys.indexOf("stats"))).toEqual(["stats", "ctx", "hostShell"]);
        expect(real(container, ".block-stats-badge").dataset.form).toBe("full");
    });

    it("counts toward the row: one slot more is 80 px and a gap wider", () => {
        readout.on = true;
        widths.stats = 80;
        const { container } = renderStrip();
        expect(narrowestOneRow(container)).toBe(514 + 80 + 8);
    });

    it("gives way last: the account, the context reading and Shell shrink first, then the readout to its chip", () => {
        readout.on = true;
        widths.stats = 80;
        Object.assign(probeWidths, PROBES, { "stats:full": 80, "stats:compact": 56 });
        const { container } = renderStrip({ authEmail: "alice@example.com" });
        const chip = () => real(container, ".block-stats-badge");

        // 120 + 32 + 112 + 80 + 32 + 4 x 8 = 408 with the three others compact: the readout is still full.
        resizeTo(container, 408);
        expect(layout(container).length).toBe(1);
        expect(chip().dataset.form).toBe("full");
        expect(real(container, ".agent-composer-strip-log-btn").getAttribute("aria-label")).toBe("Shell");

        // Its chip is 24 px smaller: one row down to 384, never hidden.
        resizeTo(container, 384);
        expect(layout(container).length).toBe(1);
        expect(chip().dataset.form).toBe("compact");

        resizeTo(container, 200);
        expect(keysOf(container)).toContain("stats");
    });
});

describe("AgentComposerStrip — a ~420 px pane (the operator's screenshot, #30203)", () => {
    it("is two lines, the readout beside the context reading, the anchors on the last", () => {
        readout.on = true;
        // The parts as a 420 px pane measured them: all compact they add up to ~450 px, so one line is out of reach.
        Object.assign(widths, { runtime: 172, auth: 160, ctxReading: 90, compact: 70, shell: 25, badge: 42, stats: 90 });
        Object.assign(probeWidths, {
            "auth:full": 160,
            "auth:compact": 24,
            "ctx:full": 168,
            "ctx:compact": 72,
            "hostShell:full": 140,
            "hostShell:compact": 72,
            "stats:full": 90,
            "stats:compact": 56,
        });
        const { container } = renderStrip({ authEmail: "alice@example.com" });
        resizeTo(container, 404);
        const rows = layout(container);
        expect(rows).toHaveLength(2);
        const first = [...rows[0].left, ...rows[0].right];
        expect(first).toEqual(expect.arrayContaining(["stats", "ctx"]));
        expect(Math.abs(first.indexOf("stats") - first.indexOf("ctx"))).toBe(1);
        const last = [...rows[1].left, ...rows[1].right];
        expect(last).toEqual(expect.arrayContaining(["runtime", "hostShell"]));
        // Shell is the outermost slot on the right, runtime on the left, whatever else shares the line.
        expect(rows[1].right.at(-1)).toBe("hostShell");
        expect(rows[1].left[0]).toBe("runtime");
    });
});

describe("AgentComposerStrip — the view eye", () => {
    const eyeProps = { viewChip: "Replies · this pane", onOpenView: () => {} };

    it("sits right of the runtime label and left of Shell, in the same slot, on the Compact and Shell side", () => {
        widths.view = 24;
        Object.assign(probeWidths, PROBES);
        const { container } = renderStrip({ authEmail: "alice@example.com", ...eyeProps });
        resizeTo(container, 1000);
        const slot = container.querySelector(".agent-composer-strip-log-btn")!.parentElement!;
        const order = [...slot.children].map((el) => (el.matches(".runtime-badge") ? "badge" : el.matches(".agent-composer-strip-view") ? "eye" : el.matches(".agent-composer-strip-log-btn") ? "shell" : "other"));
        expect(order).toEqual(["badge", "eye", "shell"]);
        expect(layout(container).flatMap((r) => r.right)).toContain("hostShell");
    });

    const childKind = (el: Element): string =>
        el.matches(".runtime-badge") ? "badge"
        : el.matches(".agent-jump-last-message") ? "jump"
        : el.matches(".agent-composer-strip-view") ? "eye"
        : el.matches(".agent-composer-strip-log-btn") ? "shell"
        : "other";
    const liveJump = (container: HTMLElement): HTMLElement | undefined =>
        [...container.querySelectorAll<HTMLElement>(".agent-jump-last-message")].find((el) => !el.closest(".agent-composer-strip-probes"));

    it("draws the arrow directly left of the eye, and keeps it at every width", () => {
        widths.view = 24;
        Object.assign(probeWidths, PROBES);
        const onJumpPrevious = vi.fn();
        const { container } = renderStrip({
            authEmail: "alice@example.com",
            ...eyeProps,
            showJumpPrevious: () => true,
            onJumpPrevious,
        });
        resizeTo(container, 1000);
        const slot = () => real(container, ".agent-composer-strip-log-btn").parentElement!;
        expect([...slot().children].map(childKind)).toEqual(["badge", "jump", "eye", "shell"]);
        liveJump(container)!.click();
        expect(onJumpPrevious).toHaveBeenCalledOnce();
        for (const width of [520, 400, 320, 260, 200, 150]) {
            resizeTo(container, width);
            expect(liveJump(container), `at ${width} px`).toBeTruthy();
            expect([...slot().children].map(childKind), `at ${width} px`).toEqual(["badge", "jump", "eye", "shell"]);
        }
    });

    it("is an eye with no text at every width, named by the view", () => {
        widths.view = 24;
        Object.assign(probeWidths, PROBES);
        const { container } = renderStrip({ authEmail: "alice@example.com", ...eyeProps });
        const eye = () => real(container, ".agent-composer-strip-view");
        resizeTo(container, 1000);
        expect(eye().textContent).toBe("");
        expect(eye().getAttribute("aria-label")).toBe("View: Replies · this pane");
        resizeTo(container, 400);
        expect(eye().textContent).toBe("");
        expect(eye().getAttribute("title")).toContain("Replies · this pane");
    });

    it("is the same element whatever the view is, so the popover's anchor is never replaced under it", () => {
        widths.view = 24;
        const [view, setView] = createSignal<string | null>(null);
        const utils = render(() => <AgentComposerStrip {...baseProps} viewChip={view()} onOpenView={() => {}} />);
        resizeTo(utils.container, 400);
        const eye = () => utils.container.querySelector<HTMLElement>("[data-agent-view-chip]");
        const first = eye()!;
        expect(first).not.toBeNull();
        for (const next of ["Replies · this pane", "Custom · this pane", null, "Standard"]) {
            setView(next);
            expect(eye()).toBe(first);
            expect(first.isConnected).toBe(true);
        }
    });
});

describe("AgentComposerStrip — a role tag beside a model button that was measured cut short", () => {
    const seated = { blockAtom: () => ({ meta: { "agent:seat": { role: "leader", qualifier: "product" } } }) as never };
    /** The model button reports 80 px: a row it shared had cut 40 px off its label. */
    const cutShort = (container: HTMLElement) => {
        widths.runtime = 80;
        widths.seat = 80;
        const label = container.querySelector(".agent-runtime-dropup-trigger-label")!;
        Object.defineProperty(label, "scrollWidth", { configurable: true, value: 140 });
        Object.defineProperty(label, "clientWidth", { configurable: true, value: 100 });
    };

    it("counts the button at its whole label, so nothing is paired with it that only fits because it is cut", () => {
        const { container } = renderStrip(seated);
        cutShort(container);
        // 120 for the button, not 80: 120 + 100 + 80 + 160 + 110 + 4 x 8.
        expect(narrowestOneRow(container)).toBe(602);
    });

    it("drops only the qualifier in its short form: a steward keeps the duty tag", () => {
        const { container } = renderStrip({
            blockAtom: () => ({ meta: { "agent:seat": { role: "worker", qualifier: "builds", steward: true } } }) as never,
        });
        resizeTo(container, 300);
        const short = container.querySelector('[data-probe="seat:compact"]')!;
        expect(short.textContent).toContain("Worker");
        expect(short.textContent).not.toContain("builds");
        expect(short.querySelector(".seat-duty-tag")?.textContent).toBe("Steward");
    });

    it("leaves a pane with no seat laid out as before", () => {
        const { container } = renderStrip();
        cutShort(container);
        expect(narrowestOneRow(container)).toBe(474);
    });
});

describe("AgentComposerStrip — the arrow and the NATIVE / CONTAINER tag (#52347)", () => {
    // Widths as a browser measured the parts of a pane's strip, at the strip's own gaps (8 px between slots, 6 inside
    // Shell): the arrow, eye and Shell with the tag left out of Shell's probes.
    const MEASURED = {
        "auth:full": 112,
        "auth:compact": 16,
        "ctx:full": 137,
        "ctx:compact": 76,
        "hostShell:full": 93,
        "hostShell:compact": 74,
        "stats:full": 71,
        "stats:compact": 56,
        "label:full": 44,
        "label:compact": 14,
    };
    const measuredPane = (extra: Partial<Parameters<typeof AgentComposerStrip>[0]> = {}) => {
        readout.on = true;
        spaceTwo = "8";
        Object.assign(widths, { runtime: 172, auth: 112, ctxReading: 74, compact: 56, shell: 44, badge: 44, view: 16, stats: 71 });
        Object.assign(probeWidths, MEASURED);
        return renderStrip({ authEmail: "alice@example.com", agentMode: "standalone", onOpenView: () => {}, showJumpPrevious: () => true, onJumpPrevious: () => {}, ...extra });
    };
    const tag = (container: HTMLElement) => real(container, ".runtime-badge");
    const arrow = (container: HTMLElement) =>
        [...container.querySelectorAll(".agent-jump-last-message")].filter((el) => !el.closest(".agent-composer-strip-probes"));

    it.each([
        ["standalone", "NATIVE"],
        [undefined, "NATIVE"],
        ["host", "NATIVE"],
        ["container", "CONTAINER"],
    ])("a pane whose agentMode is %s says %s", (agentMode, word) => {
        const { container } = renderStrip({ agentMode: agentMode as string | undefined });
        expect(tag(container).textContent).toBe(word);
    });

    // Next goes away under the pointer, and the tag takes its place: a quick second press lands on it.
    it("a press on the tag leaves the focus where it was", () => {
        const { container } = measuredPane();
        const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
        tag(container).dispatchEvent(down);
        expect(down.defaultPrevented).toBe(true);
    });

    it("has the arrow and the whole word at 1000 px", () => {
        const { container } = measuredPane();
        resizeTo(container, 1000);
        expect(arrow(container)).toHaveLength(1);
        expect(tag(container).textContent).toBe("NATIVE");
    });

    it.each([460, 458, 380, 300, 250])("has the arrow and a tag at %i px", (width) => {
        const { container } = measuredPane();
        resizeTo(container, width);
        expect(arrow(container)).toHaveLength(1);
        expect(["NATIVE", "N"]).toContain(tag(container).textContent);
    });

    const names = { "auth:b18": 120, "auth:b15": 101, "auth:b12": 83, "auth:b9": 65, "auth:b7": 53 };
    const account = (container: HTMLElement) => real(container, ".agent-composer-strip-auth").textContent ?? "";

    it.each([460, 458, 380])("takes two lines at %i px rather than cut the tag or the account's name", (width) => {
        Object.assign(probeWidths, names);
        const { container } = measuredPane();
        resizeTo(container, width);
        expect(layout(container)).toHaveLength(2);
        expect(tag(container).textContent).toBe("NATIVE");
        expect(account(container).length).toBeGreaterThan(1);
    });

    it("says N, named Native, only where two lines cannot hold the word, the other words short by then", () => {
        Object.assign(probeWidths, names);
        const { container } = measuredPane();
        let shortened = 0;
        for (let width = 700; width >= 200; width -= 2) {
            resizeTo(container, width);
            if (tag(container).textContent !== "N") continue;
            shortened++;
            expect(width, "a pane this wide holds the word on two lines").toBeLessThan(340);
            expect(tag(container).getAttribute("aria-label")).toBe("NATIVE");
            expect(real(container, ".agent-composer-strip-log-btn").textContent, `at ${width} px`).toBe("");
        }
        expect(shortened).toBeGreaterThan(0);
    });

    it("does not change its forms when a CPU figure changes width by a digit", () => {
        const { container } = measuredPane();
        resizeTo(container, 458);
        const shape = () => [layout(container), tag(container).textContent, real(container, ".block-stats-badge").dataset.form, real(container, ".agent-composer-strip-log-btn").textContent];
        const before = JSON.stringify(shape());
        for (const width of [72, 66, 71]) {
            probeWidths["stats:full"] = width;
            for (const o of observers) if ([...o.targets].some((t) => (t as HTMLElement).dataset?.probe === "stats:full")) o.cb([]);
            expect(JSON.stringify(shape())).toBe(before);
        }
    });
});
