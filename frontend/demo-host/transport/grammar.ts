// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The demo's words without a model: seeded random numbers, cards dealt without repeats, and sentences built from
 * parts that expand into other parts. No dependency and nothing random but the seed, so a test can fix it.
 */

export type Rng = () => number;

/** A small seeded generator (mulberry32). */
export function seeded(seed: number): Rng {
    let state = seed >>> 0;
    return () => {
        state = (state + 0x6d2b79f5) >>> 0;
        let mixed = state;
        mixed = Math.imul(mixed ^ (mixed >>> 15), mixed | 1);
        mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
        return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
    };
}

/** A whole number from `low` to `high`, both included. */
export function between(rng: Rng, low: number, high: number): number {
    return low + Math.floor(rng() * (high - low + 1));
}

export function pick<T>(rng: Rng, items: readonly T[]): T {
    return items[Math.floor(rng() * items.length)];
}

function shuffled<T>(rng: Rng, items: readonly T[]): T[] {
    const out = [...items];
    for (let i = out.length - 1; i > 0; i--) {
        const j = Math.floor(rng() * (i + 1));
        [out[i], out[j]] = [out[j], out[i]];
    }
    return out;
}

/** Deals `items` like cards: none comes back until the deck is used up, and never twice in a row across decks. */
export class Bag<T> {
    private deck: T[] = [];
    private last: T | undefined;

    constructor(
        private readonly items: readonly T[],
        private readonly rng: Rng
    ) {}

    draw(): T {
        if (this.deck.length === 0) {
            this.deck = shuffled(this.rng, this.items);
            // The next card is taken from the end.
            if (this.deck.length > 1 && this.deck[this.deck.length - 1] === this.last) this.deck.unshift(this.deck.pop()!);
        }
        this.last = this.deck.pop()!;
        return this.last;
    }
}

export type Grammar = Record<string, readonly string[]>;

/** Fills `#rule#` from the grammar (and again inside what it put there) and `{name}` from `vars`. */
export function expand(rng: Rng, grammar: Grammar, template: string, vars: Record<string, string | number> = {}, depth = 0): string {
    if (depth > 8) throw new Error(`grammar recurses: ${template}`);
    return template
        .replace(/#(\w+)#/g, (_, rule: string) => {
            const choices = grammar[rule];
            if (!choices) throw new Error(`no rule: ${rule}`);
            return expand(rng, grammar, pick(rng, choices), vars, depth + 1);
        })
        .replace(/\{(\w+)\}/g, (_, name: string) => {
            if (!(name in vars)) throw new Error(`no value: ${name}`);
            return String(vars[name]);
        });
}
