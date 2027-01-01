// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The search backwards that Up starts at the oldest loaded message (usePersonMessageJump.ts). It waits for a read
 * that is already under way, asks for more until a message appears before the one it stands on, and lands there.
 * A press made meanwhile is one more message back. It ends when all presses are used, at the start of
 * everything, at a read that failed, or when the person moves on.
 */

import { createEffect, createRoot, onCleanup, untrack, type Accessor } from "solid-js";

/**
 * What one attempt to reach further back did: the document grew ("loaded") or now shows another
 * conversation ("replaced"), the reader put itself on the message asked for ("placed"), it was opened somewhere
 * else ("left"), there is nothing earlier ("none"), or it could not be read just now ("failed").
 */
export type Reach = "loaded" | "replaced" | "placed" | "left" | "none" | "failed";

/** The messages before the loaded ones. */
export interface EarlierMessages {
    /** There may be a message from the person before the loaded ones. */
    may: Accessor<boolean>;
    /** Messages are being read now: the first ones, or an older page, whoever asked for it. */
    reading: Accessor<boolean>;
    /** One step further back, asked only while nothing is being read. `tries` counts the steps since the last message
     *  found; `stopped` turns true when nobody waits for the answer any more; `further` is how many messages more are
     *  asked for by now, past the one this step is for, for who goes on elsewhere ("left"). */
    reach: (tries: number, stopped: () => boolean, further: () => number) => Promise<Reach>;
    /** The loaded messages are all of the conversation: it starts with them. */
    whole?: () => boolean;
    /** Read the next older page in the background, when there is one to read here. */
    ahead?: () => void;
}

/**
 * What the last Up is doing: nothing, waiting for earlier messages, stopped at a read that failed, or it found
 * that there is no earlier message.
 */
export type JumpPhase = "idle" | "looking" | "failed" | "end";

/** Resolves once `busy` is false: at once when it is now. */
export function whenDone(busy: Accessor<boolean>): Promise<void> {
    if (!untrack(busy)) return Promise.resolve();
    return new Promise((resolve) =>
        createRoot((dispose) =>
            createEffect(() => {
                if (busy()) return;
                resolve();
                dispose();
            })
        )
    );
}

export interface WalkBack {
    /** One more message back. Starts the search from message `from` (null: from the end of what gets loaded), or adds to the one running. */
    press: (from: string | null) => void;
    /** The reader stands on this message now: a running search goes on from it. */
    standOn: (id: string | null) => void;
    /** Call the search off. A read under way ends by itself and moves nothing. */
    stop: () => void;
    running: () => boolean;
}

export function createWalkBack(p: {
    earlier: EarlierMessages;
    messages: Accessor<readonly { id: string }[]>;
    land: (id: string) => void;
    phase: (phase: JumpPhase) => void;
}): WalkBack {
    let wanted = 0;
    let from: string | null = null;
    // Bumped by every start and stop: a search that finds it changed is over.
    let run = 0;
    let running = false;
    const stop = (): void => {
        run++;
        running = false;
        wanted = 0;
    };
    onCleanup(stop);

    /** Uses the presses on what is loaded: lands as far back as they and the loaded messages go. */
    const takeSteps = (): void => {
        const list = p.messages();
        if (from !== null && !list.some((m) => m.id === from)) from = list[0]?.id ?? null;
        const at = from === null ? list.length : list.findIndex((m) => m.id === from);
        const to = Math.max(0, at - wanted);
        if (to >= at) return;
        wanted -= at - to;
        from = list[to].id;
        p.land(from);
    };

    const walk = async (mine: number): Promise<void> => {
        const stopped = (): boolean => mine !== run;
        const further = (): number => (stopped() ? 0 : Math.max(0, wanted - 1));
        const end = (phase: JumpPhase): void => {
            stop();
            p.phase(phase);
        };
        for (let tries = 0; ; tries++) {
            // Join a read that is under way, whoever started it: it may bring the message.
            while (untrack(p.earlier.reading)) {
                await whenDone(p.earlier.reading);
                if (stopped()) return;
            }
            const before = wanted;
            untrack(takeSteps);
            if (wanted <= 0) return end("idle");
            if (wanted < before) tries = 0;
            // A step that breaks is a read that failed: the next press tries again.
            const result = await p.earlier.reach(tries, stopped, further).catch((): Reach => "failed");
            if (stopped()) return;
            if (result === "left") return end("idle");
            if (result === "failed") return end("failed");
            if (result === "none") return end("end");
            if (result === "replaced") from = null;
            if (result === "placed") wanted--;
        }
    };

    return {
        press: (start) => {
            wanted++;
            if (running) return;
            running = true;
            from = start;
            p.phase("looking");
            void walk(++run);
        },
        standOn: (id) => (from = id),
        stop,
        running: () => running,
    };
}
