// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The auto-timeout: one timer per head question, held back while someone is here who can't yet read it; its
 *  published copy; and Cancel (which stops it). */

import { createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { msSinceLastInput } from "@/app/store/last-input";
import {
    endQuestionTimer,
    holdQuestionTimer,
    reconcileQuestionTimer,
    releaseQuestionTimer,
    startQuestionTimer,
} from "@/app/store/question-timer";
import type { QuestionAnswers } from "./question-panel-answers";
import { fitQuestion } from "./question-panel-readable";
import type { RecommendedActions } from "./question-panel-recommended";
import type { QuestionState } from "./question-panel-state";

/** Someone is at this window if they used it this recently. */
const PERSON_HERE_MS = 2 * 60_000;

/**
 * Lays the card out so the head question can be read (question-panel-readable.ts), and holds the automatic pick
 * while it still can't be and someone is here to scroll to it, for five minutes in all at most (question-timer.ts).
 * With nobody here, or once those are spent, it goes ahead as usual.
 */
function useQuestionReadable(s: QuestionState) {
    const [waits, setWaits] = createSignal(false);
    const [short, setShort] = createSignal(false);
    const look = () => {
        const unread = !fitQuestion(s.rootEl) && msSinceLastInput() < PERSON_HERE_MS;
        const id = s.request()?.tool_use_id;
        // A question that is never answered for the person has no pick to hold.
        const wait = !!id && (s.props.mayAutoAnswer?.(id) ?? true) && holdQuestionTimer(id, unread);
        setShort(s.rootEl?.hasAttribute("data-short") ?? false);
        setWaits(wait);
        return wait;
    };
    // Looked at again when the panel or its share of the pane changes size, when it is scrolled, and every second:
    // a tab switched to changes no size, and neither does someone arriving or leaving.
    createEffect(
        on(
            () => s.request()?.tool_use_id,
            (id) => {
                if (!id) return setWaits(false);
                let gone = false;
                let frame = 0;
                let again: ReturnType<typeof setInterval> | undefined;
                let observer: ResizeObserver | undefined;
                let el: HTMLElement | undefined;
                // The next frame: a new layout from inside the observer's own call is reported as a loop.
                const later = () => {
                    frame ||= requestAnimationFrame(() => {
                        frame = 0;
                        look();
                    });
                };
                // The panel is drawn by the time the microtask runs.
                queueMicrotask(() => {
                    el = s.rootEl;
                    if (gone || !el) return;
                    el.addEventListener("scroll", look, { passive: true });
                    if (typeof ResizeObserver !== "undefined") {
                        observer = new ResizeObserver(later);
                        observer.observe(el);
                        if (el.parentElement) observer.observe(el.parentElement);
                    }
                    again = setInterval(look, 1000);
                    look();
                });
                onCleanup(() => {
                    holdQuestionTimer(id, false); // a panel that is gone is not waiting
                    gone = true;
                    cancelAnimationFrame(frame);
                    clearInterval(again);
                    observer?.disconnect();
                    el?.removeEventListener("scroll", look);
                });
            }
        )
    );
    return { waits, short, look };
}

/** Creates the timer effect, the reconcile effect (when published) and the unmount release, in this order. */
export function useQuestionTimeout(s: QuestionState, a: QuestionAnswers, rec: RecommendedActions) {
    // 30s auto-timeout: fires unconditionally at zero once armed, regardless
    // of any *past* interaction. Deliberately NOT disarmed permanently on the
    // first click/keystroke — an earlier design did that, and it was
    // rejected because it directly undercuts the feature's own goal ("work
    // does not stop"): a user who answers one question in a multi-question
    // set and then steps away would otherwise cancel the safety net
    // entirely, leaving the rest blocked forever. Instead,
    // `applyRecommendedDefaults` merges — anything the user already answered
    // survives untouched. See
    // docs/specs/SPEC_ASK_USER_QUESTION_AUTO_TIMEOUT_2026_08_06.md §5.1.
    //
    // A fresh full timer per head question, only while it may be answered for
    // the person (`mayAutoAnswer`) and it isn't waiting for someone here to
    // read it. With nothing to time this also clears a timer key a crashed
    // owner left in block meta (§2.2 of the Swarm question spec). A memo, so a
    // change that leaves the answer the same does not restart the countdown.
    const { waits, short, look } = useQuestionReadable(s);
    const timed = createMemo(() => {
        const id = s.request()?.tool_use_id;
        return id && (s.props.mayAutoAnswer?.(id) ?? true) && !waits() ? id : undefined;
    });
    createEffect(
        on(
            timed,
            (id) => {
                if (!id) {
                    endQuestionTimer(s.timerKey, { publish: s.publish });
                    return;
                }
                const durationMs = s.autoTimeoutMs();
                startQuestionTimer(s.timerKey, {
                    durationMs,
                    // Asked once more at zero: someone who can't read it yet is still waited for, if there is time left.
                    onExpire: () => {
                        if (!look()) a.submit(rec.applyRecommendedDefaults(), durationMs);
                    },
                    publish: s.publish,
                });
            }
        )
    );
    // Keep the published copy in step with this panel's timer (Swarm question spec §2.2).
    if (s.publish) createEffect(() => reconcileQuestionTimer(s.timerKey));
    onCleanup(() => releaseQuestionTimer(s.timerKey));

    // Cancel — a REAL protocol-level decline delivered to the agent (Cancel
    // button / Escape), replacing the old "Answer later" defer/minimize
    // behavior. That earlier behavior only hid the panel and logged a
    // message; it never told the agent anything, so the agent stayed
    // blocked on the question forever — confirmed non-functional, not a
    // design choice being revisited. `onCancel` is a real RPC call
    // (`agentcancel` → a control_response with `behavior: "deny"`); this
    // component's job is just to stop its own local timers/countdown and
    // hand off. See docs/specs/SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md.
    const cancel = () => {
        const r = s.request();
        endQuestionTimer(s.timerKey);
        if (r) s.props.onCancel(r.tool_use_id);
    };

    return { cancel, short, waits };
}

export type QuestionTimeout = ReturnType<typeof useQuestionTimeout>;
