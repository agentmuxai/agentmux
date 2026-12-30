// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A changing figure never changes the number of lines or moves an item, at any strip width. The real component and
 * the real figure text, in a fake layout where text is as wide as the app's monospace face draws it: every
 * character the same, 6 px at the strip's size. A box's `min-width` in characters is honoured, as a browser would.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AgentComposerStrip } from "./AgentComposerStrip";
import { SETTLE_MS } from "./composer-lines-view";

vi.mock("../runtime-apply", () => ({ applyRuntimeChange: vi.fn().mockResolvedValue(undefined) }));

const readout = vi.hoisted(() => ({ read: (() => null) as () => unknown }));
vi.mock("@/app/hook/useBlockStats", () => ({ useBlockStats: () => () => readout.read() }));

const CHAR_PX = 6;
const ICON_PX = 12;
const BUTTON_PADDING_PX = 10;
const GAP_PX = 5;
const MIB = 1024 * 1024;
/**
 * The width sweeps' step, under CHAR_PX on purpose: a figure that grows a character can move something only over a
 * run of CHAR_PX widths, and a smaller step never passes a whole run.
 */
const STEP_PX = 5;

type ROCallback = (entries: ResizeObserverEntry[]) => void;
let observers: { cb: ROCallback; targets: Set<Element> }[] = [];
class FakeResizeObserver {
    private rec: { cb: ROCallback; targets: Set<Element> };
    constructor(cb: ROCallback) {
        this.rec = { cb, targets: new Set() };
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
    }
}

let rowsWidth = 0;
/** Off while a line is compared without Next, which comes and goes. */
let countNext = true;

function textWidth(node: Node): number {
    if (node.nodeType === Node.TEXT_NODE) return (node.textContent?.length ?? 0) * CHAR_PX;
    if (!(node instanceof HTMLElement)) return 0;
    if (node.tagName === "I" || node.tagName.toLowerCase() === "svg") return ICON_PX;
    if (node.classList.contains("agent-composer-strip-auth-dot")) return ICON_PX;
    if (!countNext && node.classList.contains("agent-jump-next-message")) return 0;
    const inside = [...node.childNodes].reduce((sum, child) => sum + textWidth(child), 0);
    const reserved = node.style.minWidth.endsWith("ch") ? parseFloat(node.style.minWidth) * CHAR_PX : 0;
    return Math.max(reserved, inside) + (node.tagName === "BUTTON" ? BUTTON_PADDING_PX : 0);
}

const widthOf = (el: Element): number => {
    if (el.classList.contains("agent-composer-strip-rows")) return rowsWidth;
    if (el.classList.contains("agent-composer-strip")) return 100;
    return textWidth(el);
};

const realRect = Element.prototype.getBoundingClientRect;
const realComputedStyle = window.getComputedStyle;

beforeEach(() => {
    observers = [];
    rowsWidth = 0;
    vi.useFakeTimers();
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    Element.prototype.getBoundingClientRect = function (this: Element): DOMRect {
        const w = widthOf(this);
        return { width: w, height: 20, top: 0, left: 0, right: w, bottom: 20, x: 0, y: 0, toJSON() {} } as DOMRect;
    };
    window.getComputedStyle = (() =>
        ({ columnGap: `${GAP_PX}px`, getPropertyValue: () => `${GAP_PX}px` }) as unknown as CSSStyleDeclaration) as typeof window.getComputedStyle;
});

afterEach(() => {
    cleanup();
    vi.useRealTimers();
    Element.prototype.getBoundingClientRect = realRect;
    window.getComputedStyle = realComputedStyle;
    vi.unstubAllGlobals();
});

interface Figures {
    cpu: number;
    mem: number;
    tokens: number;
}

const BASE: Figures = { cpu: 1.6, mem: 574 * MIB, tokens: 245_000 };

const CHANGES: [string, Partial<Figures>, Partial<Figures>][] = [
    ["processor 9.9% and 10.0%", { cpu: 9.9 }, { cpu: 10 }],
    ["processor 99.9% and 100%", { cpu: 99.9 }, { cpu: 100 }],
    ["context 9k and 10k", { tokens: 9_000 }, { tokens: 10_000 }],
    ["context 99k and 100k", { tokens: 99_000 }, { tokens: 100_000 }],
    ["context 999k and 1.0m", { tokens: 999_000 }, { tokens: 1_000_000 }],
    ["memory 999M and 1.0G", { mem: 999 * MIB }, { mem: 1000 * MIB }],
];

const SEATS = { worker: { role: "worker" }, leader: { role: "leader", qualifier: "product" } };

function renderStrip(role: keyof typeof SEATS) {
    const [figures, setFigures] = createSignal<Figures>(BASE);
    const [countdown, setCountdown] = createSignal<string>();
    const [next, setNext] = createSignal(false);
    readout.read = () => ({ cpu: figures().cpu, mem: figures().mem, peak: 1, pids: 1 });
    const meta = { "agent:seat": SEATS[role], "agent:runtime": { model: "sonnet", permissionMode: "bypass", effort: "high" } };
    const { container } = render(() => (
        <AgentComposerStrip
            logOpen={false}
            onToggleLog={() => {}}
            providerId="claude"
            blockId="b1"
            blockAtom={() => ({ meta }) as never}
            agentMode="host"
            authStatus="authenticated"
            canSwitchAccount
            onSwitchAccount={() => {}}
            authEmail="sam.rivera@example.com"
            contextTokens={figures().tokens}
            contextWindow={1_000_000}
            onCompact={() => {}}
            showJumpPrevious={() => true}
            onJumpPrevious={() => {}}
            showJumpNext={next}
            onJumpNext={() => {}}
            onOpenView={() => {}}
            prepCountdown={countdown()}
            onSwitchNow={() => {}}
        />
    ));
    Object.defineProperty(container.querySelector(".agent-composer-strip")!, "clientWidth", { configurable: true, value: 100 });
    const fire = () => {
        for (const o of [...observers]) if (o.targets.size > 0) o.cb([...o.targets].map((target) => ({ target }) as ResizeObserverEntry));
    };
    const resizeTo = (width: number) => {
        rowsWidth = width;
        fire();
        vi.advanceTimersByTime(SETTLE_MS + 1);
    };
    const show = (next: Partial<Figures>) => {
        setFigures({ ...BASE, ...next });
        fire();
    };
    /** The figures change and nothing else does: no observer of sizes is told. */
    const tick = (next: Partial<Figures>) => setFigures({ ...BASE, ...next });
    /** Each line's items and their widths, as drawn. */
    const drawn = () =>
        [...container.querySelectorAll(".agent-composer-strip-row")]
            .map((row) =>
                [...row.children]
                    .map((side) =>
                        [...side.children]
                            .map((slot) => `${slot.firstElementChild?.getAttribute("class")?.split(" ")[0]} ${[...slot.children].reduce((s, c) => s + widthOf(c), 0)}`)
                            .join(", "),
                    )
                    .join(" | "),
            )
            .join(" / ");
    const lines = () => container.querySelectorAll(".agent-composer-strip-row").length;
    return { container, resizeTo, show, tick, setCountdown, setNext, drawn, lines };
}

describe("AgentComposerStrip — a changing figure", () => {
    // Without this the checks below would hold of a strip that never learned its width.
    it("is laid out on more lines in a narrow strip than in a wide one", () => {
        const strip = renderStrip("leader");
        strip.resizeTo(900);
        const wide = strip.lines();
        strip.resizeTo(220);
        expect([wide, strip.lines() > wide]).toEqual([1, true]);
    });

    it.each(CHANGES)(
        "keeps the lines and every item's place from 200 to 900 px (%s)",
        (_name, low, high) => {
            const strip = renderStrip("leader");
            const moved: string[] = [];
            const relined: number[] = [];
            for (const [from, to] of [
                [low, high],
                [high, low],
            ]) {
                for (let width = 200; width <= 900; width += STEP_PX) {
                    strip.show(from);
                    strip.resizeTo(width);
                    const before = strip.drawn();
                    const count = strip.lines();
                    strip.show(to);
                    const after = strip.drawn();
                    if (after !== before) moved.push(`${width}: ${before}  ->  ${after}`);
                    if (strip.lines() !== count) relined.push(width);
                }
            }
            expect({ lines: relined.length, moved: moved.length }, moved.slice(0, 3).join("\n")).toEqual({ lines: 0, moved: 0 });
        },
        120_000,
    );

    it.each(CHANGES)("keeps them for a worker at 300 px (%s)", (_name, low, high) => {
        const strip = renderStrip("worker");
        strip.show(low);
        strip.resizeTo(300);
        const before = strip.drawn();
        strip.show(high);
        expect(strip.drawn()).toBe(before);
    });

    // Near the full context the reading gains a countdown to auto-compact: new content, which the short form of a
    // slot makes room for.
    it.each(["worker", "leader"] as const)(
        "adds no line when the countdown to auto-compact appears (%s)",
        (role) => {
            const strip = renderStrip(role);
            const added: number[] = [];
            for (let width = 200; width <= 900; width += STEP_PX) {
                strip.show({ tokens: 245_000 });
                strip.resizeTo(width);
                const before = strip.lines();
                strip.show({ tokens: 960_000 });
                if (strip.lines() > before) added.push(width);
            }
            expect(added).toEqual([]);
        },
        120_000,
    );
});

// Reading a width right after a write makes the browser lay the page out there and then, in every open agent pane.
describe("AgentComposerStrip — what a tick reads", () => {
    const frames = () => vi.advanceTimersByTimeAsync(SETTLE_MS);

    async function settled(from: Partial<Figures>, countdown?: string) {
        const strip = renderStrip("leader");
        strip.setCountdown(countdown);
        strip.show(from);
        strip.resizeTo(900);
        await frames();
        return { strip, reads: vi.spyOn(Element.prototype, "getBoundingClientRect") };
    }

    it.each([
        ["processor", { cpu: 9.9 }, { cpu: 10 }, "10.0%"],
        ["memory", { mem: 999 * MIB }, { mem: 1000 * MIB }, "1.0G"],
        ["context", { tokens: 245_000 }, { tokens: 246_000 }, "246k"],
        ["countdown to auto-compact", { tokens: 960_000 }, { tokens: 961_000 }, "961k"],
    ] as [string, Partial<Figures>, Partial<Figures>, string][])("reads no widths when the %s figure ticks", async (_name, from, to, shows) => {
        const { strip, reads } = await settled(from);
        strip.tick(to);
        await frames();
        expect(strip.container.querySelector(".agent-composer-strip-rows")!.textContent).toContain(shows);
        expect(reads).not.toHaveBeenCalled();
    });

    it("reads no widths when the time left before an account switch ticks", async () => {
        const { strip, reads } = await settled({}, "switching · 59 s");
        strip.setCountdown("switching · 58 s");
        await frames();
        expect(strip.container.querySelector(".agent-composer-strip-rows")!.textContent).toContain("58 s");
        expect(reads).not.toHaveBeenCalled();
    });

    it("still measures a figure that outgrows its box, and again when it comes back", async () => {
        const { strip, reads } = await settled({ cpu: 9.9 });
        strip.tick({ cpu: 16_000 });
        await frames();
        expect(reads).toHaveBeenCalled();
        reads.mockClear();
        strip.tick({ cpu: 9.9 });
        await frames();
        expect(reads).toHaveBeenCalled();
    });
});

describe("AgentComposerStrip — Next, left of Up while the person is on an older message", () => {
    it.each(["worker", "leader"] as const)("adds no line and changes no other item from 200 to 900 px (%s)", (role) => {
        const strip = renderStrip(role);
        const button = () => strip.container.querySelector<HTMLElement>(".agent-composer-strip-row .agent-jump-next-message");
        const changed: string[] = [];
        for (let width = 200; width <= 900; width += 7) {
            strip.setNext(false);
            strip.resizeTo(width);
            const before = strip.drawn();
            strip.setNext(true);
            strip.show({});
            vi.advanceTimersByTime(SETTLE_MS + 1);
            expect(button()?.nextElementSibling?.classList.contains("agent-jump-last-message"), `${width}`).toBe(true);
            countNext = false;
            const after = strip.drawn();
            countNext = true;
            if (after !== before) changed.push(`${width}: ${before}  ->  ${after}`);
        }
        expect(changed).toEqual([]);
    }, 60_000);
});
