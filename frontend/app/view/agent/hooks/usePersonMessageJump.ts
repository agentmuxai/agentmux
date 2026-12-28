// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One pane's person-message jump cursor (jump-to-message.ts). The newest message starts marked.
 * Up steps to the message before the mark and never re-selects it; Down walks forward, and from
 * the newest goes to the bottom while the mark stays. A newer person message during a jump, a
 * target that rolls out of the loaded slice, or a re-engaged follow puts the mark on the newest.
 * Past the oldest loaded message, Up looks further back (walk-back.ts): `phase` says that it is waiting, that a read
 * failed, or that there is none; only then does the button say so. Down, typing, scrolling away and a newer message
 * call the wait off. Registers the pane's controls for the palette and keyboard and returns them for the jump button.
 */

import type { DocumentNode } from "@/app/agent-model/types";
import { createEffect, createMemo, createSignal, on, onCleanup, untrack, type Accessor } from "solid-js";
import { initialJumpState, personMessages, sameMessage, stepJump, syncJumpState, transcriptLineOf, type JumpState } from "../../../agent-model/jump-to-message";
import { registerMessageJumpControls, type MessageJumpControls } from "../message-jump-bridge";
import { watchForLeaving } from "./leaving";
import { createWalkBack, type EarlierMessages, type JumpPhase } from "./walk-back";

/** With fewer loaded messages than this before the marked one, Up has the next older page read in the background. */
const AHEAD_MESSAGES = 3;
/** The landing comes first: the page is asked for this long after it. */
const AHEAD_DELAY_MS = 150;
/** "No earlier message" goes by itself after this long. */
const END_SHOWN_MS = 4_000;

/** The phase of the last Up. While it is not idle the person's next move in `root` calls `leave`. */
function createPhase(root: (() => HTMLElement | undefined) | undefined, leave: () => void) {
    const [phase, setPhase] = createSignal<JumpPhase>("idle");
    createEffect(() => {
        const now = phase();
        if (now === "idle") return;
        const el = root?.();
        if (el) onCleanup(watchForLeaving(el, leave));
        if (now === "end") {
            const timer = setTimeout(() => setPhase("idle"), END_SHOWN_MS);
            onCleanup(() => clearTimeout(timer));
        }
    });
    return [phase, setPhase] as const;
}

/** Whether `list` is what ended at `newest`, with something newer added. */
const hasNewer = (list: readonly { id: string }[], newest: string | null): boolean =>
    newest !== null && list.length > 0 && list[list.length - 1].id !== newest && list.some((m) => m.id === newest);

/** Shows a message at the top. `latest`: it is the last one there is, so with the end in view the list follows again. */
type JumpToTop = (nodeId: string, latest: boolean) => void;
type Messages = Accessor<readonly { id: string }[]>;
type Mark = ReturnType<typeof createMark>;

interface MarkInput {
    messages: Messages;
    following: Accessor<boolean>;
    jumpToTop: JumpToTop;
    /** Whether something is known to come after the loaded messages. */
    more: () => boolean;
    /** Whether messages after the loaded ones come as a page of older reading, and not because the person wrote them. */
    pages: () => boolean;
    /** The person wrote a newer message. */
    onNewer: () => void;
    onBottom: () => void;
}

/** The mark: which of `messages` the jump stands on, kept in step with them. */
function createMark({ messages, following, jumpToTop, more, pages, onNewer, onBottom }: MarkInput) {
    const isLatest = (id: string | null): boolean => id !== null && messages().at(-1)?.id === id && !more();
    const show = (id: string): void => jumpToTop(id, untrack(() => isLatest(id)));
    const [markedId, setMarkedId] = createSignal<string | null>(null);
    let state = initialJumpState();
    // A jump took the person to a message, and they have not been back at the bottom since.
    const [moving, setMoving] = createSignal(false);
    const hold = (next: JumpState): void => {
        state = next.cursor === null ? syncJumpState(next, messages()) : next;
        setMarkedId(state.cursor);
    };
    const rest = (): void => {
        setMoving(false);
        hold({ ...state, cursor: null });
    };
    createEffect(
        on(messages, (list) => {
            const before = state.cursor;
            if (hasNewer(list, state.newest)) {
                if (pages() && untrack(moving) && list.some((m) => m.id === before)) {
                    state = { cursor: before, newest: list[list.length - 1].id };
                    return;
                }
                onNewer();
            }
            state = syncJumpState(state, list);
            setMarkedId(state.cursor);
            // A newer person message during a jump becomes the mark, and the scroll follows it.
            if (untrack(moving) && state.cursor && state.cursor !== before) show(state.cursor);
        })
    );
    createEffect(
        on(
            following,
            (atBottom, wasAtBottom) => {
                if (atBottom && wasAtBottom === false) {
                    onBottom();
                    rest();
                }
            },
            { defer: true }
        )
    );
    return {
        markedId,
        moving,
        onLatest: (): boolean => isLatest(markedId()),
        rest,
        /** Where the mark is among the loaded messages; -1 when there is none. */
        index: () => messages().findIndex((m) => m.id === syncJumpState(state, messages()).cursor),
        land: (id: string): void => {
            const list = messages();
            hold({ cursor: id, newest: list[list.length - 1]?.id ?? null });
            setMoving(true);
            show(id);
        },
        /** One step among the loaded messages. True when that is past the newest: the bottom. */
        step: (direction: "previous" | "next"): boolean => {
            const next = stepJump(state, messages(), direction);
            hold(next.state);
            if (next.target) show(next.target);
            setMoving((was) => next.target !== null || (was && !next.bottom));
            return next.bottom;
        },
    };
}

/** Up past the oldest loaded message: the search, what it says, and the page read ahead of it. */
function createLookBack(messages: Messages, mark: () => Mark, earlier: EarlierMessages | undefined, root: (() => HTMLElement | undefined) | undefined) {
    const [exhausted, setExhausted] = createSignal(false);
    // A new oldest message (turns rolled off, another conversation) may have something before it again.
    createEffect(
        on(
            createMemo(() => messages()[0]?.id ?? null),
            () => setExhausted(false),
            { defer: true }
        )
    );
    const may = (): boolean => !!earlier && !exhausted() && (earlier.may() || earlier.reading());
    const leave = (): void => {
        walk?.stop();
        setPhase("idle");
    };
    const [phase, setPhase] = createPhase(root, leave);
    let aheadTimer: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(aheadTimer));
    /** After an Up: near the oldest loaded message, the page before it is read now, so the next presses find it there. */
    const readAhead = (): void => {
        clearTimeout(aheadTimer);
        aheadTimer = setTimeout(() => {
            const at = mark().index();
            if (at >= 0 && at < AHEAD_MESSAGES && may() && !earlier!.reading()) earlier!.ahead?.();
        }, AHEAD_DELAY_MS);
    };
    const walk = earlier
        ? createWalkBack({
              earlier,
              messages,
              land: (id) => {
                  mark().land(id);
                  readAhead();
              },
              phase: (now) => {
                  if (now === "end") setExhausted(true);
                  setPhase(now);
              },
          })
        : undefined;
    return {
        may,
        phase,
        leave,
        readAhead,
        searching: (): boolean => walk?.running() ?? false,
        standOn: (id: string | null) => walk?.standOn(id),
        /** One message before the oldest loaded one, or one more when a search is running. */
        further: (): void => {
            if (walk?.running() || may()) walk!.press(messages()[0]?.id ?? null);
            else if (messages().length > 0) setPhase("end");
        },
    };
}

/** What Next does past what the jump can step to. */
export interface LaterMessages {
    /** Whether it takes the step from `at` over; `next` is the loaded message after it, if there is one. */
    take: (at: DocumentNode | undefined, next: DocumentNode | undefined) => boolean;
    /** Call off a step that waits for messages to load. */
    stop: () => void;
    /** What is added after the loaded messages is a page that was read, not a message just written. */
    pages: () => boolean;
    /** Whether something is known to come after the loaded messages: the last of them is not the latest. */
    more?: () => boolean;
}

export function usePersonMessageJump(
    blockId: string,
    nodes: Accessor<readonly DocumentNode[]>,
    following: Accessor<boolean>,
    jumpToTop: JumpToTop,
    jumpToBottom: (reason: string) => void,
    earlier?: EarlierMessages,
    root?: () => HTMLElement | undefined,
    later?: LaterMessages
): MessageJumpControls {
    const messages = createMemo(() => personMessages(nodes()));
    const back = createLookBack(messages, () => mark, earlier, root);
    /** The person moved on: neither an Up nor a Next that waits lands any more. */
    const leave = (): void => {
        back.leave();
        later?.stop();
    };
    // A newer message of theirs, or the bottom again: the wait for an old one is over. Not that for a later one, whose
    // page looks like that when it arrives.
    const mark = createMark({ messages, following, jumpToTop, more: () => later?.more?.() ?? false, pages: () => later?.pages() ?? false, onNewer: back.leave, onBottom: back.leave });
    const next = (): void => {
        back.leave();
        const at = mark.index();
        if (later?.take(messages()[at], messages()[at + 1])) return;
        if (mark.step("next")) jumpToBottom("message-next");
    };
    const takeOver = (message: DocumentNode | undefined, further = 0): boolean => {
        if (!message) return false;
        leave();
        mark.land(message.id);
        for (let i = 0; i < further && mark.moving(); i++) next();
        return true;
    };
    const controls: MessageJumpControls = {
        previous: () => {
            later?.stop();
            if (back.searching() || mark.index() <= 0) return back.further();
            back.leave();
            mark.step("previous");
            back.readAhead();
        },
        next,
        newest: (beforeLine) => {
            const list = messages();
            const before = beforeLine === undefined ? list : list.filter((m) => (transcriptLineOf(m.id) ?? -1) < beforeLine);
            const target = before[before.length - 1]?.id;
            // Presses made while this was being loaded go on from here.
            back.standOn(target ?? list[0]?.id ?? null);
            if (target) mark.land(target);
            else back.further();
        },
        canJump: () => messages().length > 0 || back.may(),
        atOldest: () => {
            const list = messages();
            const id = mark.markedId();
            return !back.may() && list.length > 0 && id !== null && list[0].id === id;
        },
        away: mark.moving,
        nextIsEnd: mark.onLatest,
        rest: () => {
            leave();
            mark.rest();
        },
        landOn: mark.land,
        takeOver: (message, further) => takeOver(sameMessage(messages(), message), further),
        takeOverStart: (further) => takeOver(earlier?.whole?.() ? messages()[0] : undefined, further),
        markedId: mark.markedId,
        phase: back.phase,
        leave,
    };
    onCleanup(registerMessageJumpControls(blockId, controls));
    return controls;
}
