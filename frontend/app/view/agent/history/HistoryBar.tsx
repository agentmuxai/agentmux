// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Agent History has below its transcript, laid out like the bottom of the conversation it is a tab beside: a strip
 * with the arrows between the person's messages in the place the conversation shows them, and where the message box is
 * there, one line that says what is shown. The choice of what to look at is above the strip: it takes more lines in a
 * narrow pane, and there they push nothing. So going from one view to the other the arrows stay under the pointer.
 */

import { createEffect, createSignal, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { MessageJumpButtons } from "../components/MessageJumpButtons";
import type { MessageJumpControls } from "../message-jump-bridge";
import { jumpPlaceOf, registerJumpArrow, stripsArranged, underJumpArrow, USUAL_JUMP_PLACE, type JumpPlace } from "../jump-place";
import { historyMetaText } from "./history-meta-text";
import type { AgentHistoryViewProps, HistoryReader } from "./history-reader-state";
import { HistoryNavigator } from "./HistoryNavigator";

/** Where the conversation shows its Up arrow: asked when this tab comes to the front, and when that
 *  strip is arranged anew or the message box under it changes its height. */
function useJumpPlace(s: HistoryReader): () => JumpPlace {
    const [place, setPlace] = createSignal(USUAL_JUMP_PLACE, { equals: (a, b) => a.right === b.right && a.bottom === b.bottom });
    let under: Element | null | undefined;
    const look = () => {
        setPlace((was) => jumpPlaceOf(s.readBlockId) ?? was);
        const now = underJumpArrow(s.readBlockId);
        if (now === under) return;
        under = now;
        observer?.disconnect();
        if (now) observer?.observe(now);
    };
    let frame: number | undefined;
    // A frame later: its items are where it put them by then.
    const lookSoon = () => {
        frame ??= requestAnimationFrame(() => {
            frame = undefined;
            look();
        });
    };
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(() => !s.hidden() && lookSoon());
    onCleanup(() => observer?.disconnect());
    onMount(look);
    createEffect(on(stripsArranged, () => !s.hidden() && lookSoon(), { defer: true }));
    createEffect(on(s.hidden, (hidden) => !hidden && look(), { defer: true }));
    onCleanup(() => frame !== undefined && cancelAnimationFrame(frame));
    return place;
}

export function HistoryBar(props: { view: AgentHistoryViewProps; s: HistoryReader; jump: MessageJumpControls; showNext: () => boolean }): JSX.Element {
    const s = props.s;
    const place = useJumpPlace(s);
    const meta = () =>
        // Loading is told apart from an agent with nothing recorded: until the first page is in, both have no lines (#2509).
        historyMetaText({
            loading: s.loading(),
            loadError: s.loadError(),
            mode: s.mode(),
            totalLines: s.totalLines(),
            historyOffset: s.historyOffset(),
            endLine: s.endLine(),
            withSpan: s.withSpan,
        });
    return (
        <div
            class="agent-history-bar"
            data-zoom-scope="chrome"
            style={{ "--jump-right": `${place().right}px`, "--jump-bottom": `${place().bottom}px` }}
        >
            <div class="agent-history-controls">
                <HistoryNavigator
                    agentId={props.view.agentId}
                    readBlockId={s.readBlockId}
                    mode={s.mode}
                    archiveZone={s.archiveZone}
                    hasNewer={() => s.endLine() < s.totalLines()}
                    hasOlder={() => s.historyOffset() > 0}
                    onOpenArchive={s.act.openArchive}
                    onPick={s.act.pickPlace}
                    onJump={s.act.jumpTo}
                    onShowNewer={() => void s.act.loadNewer()}
                    onShowOlder={() => void s.act.showOlder()}
                    onLatest={() => void s.act.backToLatest()}
                />
                <Show when={s.stale()}>
                    <Button class="agent-history-jump-latest" onClick={() => s.act.jumpToLatest()}>
                        {t("agentHistory.jumpLatest")}
                    </Button>
                </Show>
            </div>
            <div class="agent-history-strip">
                <div class="agent-history-title">{t("agentHistory.title")}</div>
                <Show when={props.jump.canJump()}>
                    <MessageJumpButtons
                        atOldest={props.jump.atOldest}
                        phase={props.jump.phase}
                        onPrevious={props.jump.previous}
                        onNext={props.jump.next}
                        showNext={props.showNext}
                        nextIsEnd={props.jump.nextIsEnd}
                        upRef={(el) => onCleanup(registerJumpArrow(props.view.blockId, el))}
                    />
                </Show>
                <div class="agent-history-back-room">
                    <Show when={props.view.onBackToConversation}>
                        <Button
                            tone="accent"
                            density="compact"
                            icon="arrow-left"
                            class="agent-history-back"
                            aria-label={t("agentHistory.backToConversation")}
                            {...tip(t("agentHistory.backToConversation"))}
                            onClick={() => props.view.onBackToConversation?.()}
                        >
                            <span class="agent-history-back-word">{t("agentHistory.back")}</span>
                        </Button>
                    </Show>
                </div>
            </div>
            <div class="agent-history-meta" {...tip(meta())}>
                {meta()}
            </div>
        </div>
    );
}
