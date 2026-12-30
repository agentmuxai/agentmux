// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent starting an agent, told to the person in the agent's own pane
 * (docs/specs/SPEC_AGENT_SPAWN_NOTICE_IN_THE_PANE_2026_11_08.md §2). Nothing waits for a click, except a Move in step
 * and sending mail:
 * - `AgentNoticeCard`: the first start, with a countdown that goes ahead on its own. Stop it,
 *   Start now, and Always allow this agent (which belongs to the agent that was shown).
 * - `AgentNoticeLine`: a start that needs no answer (the person's own turn, the "Agents may start
 *   agents" setting, or an Always already given), one line that goes by itself.
 *
 * Both are drawn from srv's own record (`agent:notice`); the agent's words appear only as the
 * quoted brief, never as a title or a button. The dock is operator-only, so an agent's UI query,
 * click and keys reach neither. The tone, tab badge and notification come from srv's attention
 * event for the same pane, so the card adds no wait of its own.
 */

import { createSignal, onCleanup, Show, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { Button, CloseButton } from "@/app/element/ui";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import { openConnectors } from "@/app/store/section-panes";
import type { NoticeView } from "@/types/rpc/NoticeView";
import "./agent-notice-card.scss";

export type NoticeChoice = "veto" | "now" | "always";

/** `m:ss` of `seconds`. */
function mmss(seconds: number): string {
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

/** Milliseconds left until `deadlineMs`, updated every 250 ms. */
function msLeft(deadlineMs: () => number): () => number {
    const [now, setNow] = createSignal(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 250);
    onCleanup(() => clearInterval(timer));
    return () => Math.max(0, deadlineMs() - now());
}

function Quote(props: { text: string }): JSX.Element {
    return (
        <Show when={props.text}>
            <p class="agent-notice-quote">
                <q>{props.text}</q>
            </p>
        </Show>
    );
}

/** `deadline` is the notice's deadline as it stands: srv can start the countdown again. */
export function AgentNoticeCard(props: { notice: NoticeView; deadline?: () => number; decide: (choice: NoticeChoice) => Promise<void> } & PaneRequestProps): JSX.Element {
    const n = props.notice;
    const deadline = () => props.deadline?.() ?? n.deadline_ms;
    const left = msLeft(deadline);
    const time = () => mmss(Math.ceil(left() / 1000));
    const total = () => Math.max(1, deadline() - n.opened_ms);
    const [error, setError] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    const answer = async (choice: NoticeChoice) => {
        setBusy(true);
        try {
            await props.decide(choice);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
            setBusy(false);
        }
    };
    return (
        // Starting an agent goes ahead on its own unless stopped: an Allow, and the countdown bar is the mark of that.
        <section class="agent-notice-card" data-prompt-class={promptClassOf("agent.start")} aria-label={n.headline} data-testid="agent-notice-card" data-notice-kind={n.kind} data-notice-id={n.id}>
            <PromptHeader class={promptClassOf("agent.start")} />
            <h3 class="agent-notice-title" data-testid="agent-notice-headline">{n.headline}</h3>
            <p class="agent-notice-deadline" role="timer">
                {/* A start says Start, anything that goes ahead on its own says Goes ahead; Move in and sending mail
                    wait for the person and refuse on silence, so they say so. */}
                {n.kind === "spawn" ? (
                    <Rich k="agentNotice.startsIn" params={{ time: time() }} />
                ) : n.kind === "move_in" || n.kind === "google_send" ? (
                    <Rich k="agentNotice.answerWithin" params={{ time: time() }} />
                ) : (
                    <Rich k="agentNotice.goesAheadIn" params={{ time: time() }} />
                )}
            </p>
            <div class="agent-notice-bar" aria-hidden="true">
                <div class="agent-notice-bar-fill" style={{ width: `${Math.min(100, (left() * 100) / total())}%` }} />
            </div>
            <div class="agent-notice-body" data-testid="agent-notice-body">
                <p>{n.body}</p>
                <Quote text={n.quote} />
            </div>
            {/* Not in the text, which scrolls: the reason an answer failed has to be seen, in a short card too. */}
            <Show when={error()}>
                <div class="agent-notice-error settings-config-error" role="alert" ref={(el) => requestAnimationFrame(() => el.scrollIntoView?.({ block: "nearest" }))}>
                    {error()}
                </div>
            </Show>
            <div class="agent-notice-actions">
                <div class="agent-notice-pinned">
                    <div class="agent-notice-stop">
                        <Button tone="danger" disabled={busy()} onClick={() => answer("veto")} data-testid="agent-notice-stop">
                            {n.kind === "google_send" ? t("agentNotice.dontSend") : t("agentNotice.stopIt")}{" "}
                            {/* For the eye, where the sentence above has no room: a screen reader has the timer. */}
                            <span class="agent-notice-stop-time" aria-hidden="true">
                                {time()}
                            </span>
                        </Button>
                    </div>
                    <Button tone="accent" class="agent-notice-now" disabled={busy()} onClick={() => answer("now")} data-testid="agent-notice-allow">
                        {n.kind === "spawn" ? t("agentNotice.startNow") : n.kind === "google_send" ? t("agentNotice.send") : t("agentNotice.allowNow")}
                    </Button>
                </div>
                <Show when={n.always_label}>
                    <Button class="agent-notice-always" disabled={busy()} onClick={() => answer("always")}>
                        {n.always_label}
                    </Button>
                </Show>
            </div>
        </section>
    );
}

/** Whether a notice is a sentence that stays until srv clears it or the person dismisses it (a container agent refused a credential, an agent at its memory limit, two agents stopped from messaging each other with nobody to tell), and says so in full. */
export function isCredentialNotice(kind: NoticeView["kind"]): boolean {
    return kind === "github" || kind === "aws" || kind === "memorylimit" || kind === "exchangelimit" || kind === "signin";
}

export function AgentNoticeLine(props: { notice: NoticeView } & PaneRequestProps): JSX.Element {
    const n = props.notice;
    const credential = isCredentialNotice(n.kind);
    // A refused credential or a memory limit stopped something and offers a way on (Blocked); a start that needed no answer is news.
    const lineClass = credential ? promptClassOf("agent.notice") : promptClassOf("notice.status");
    // One line, cut with an ellipsis; the whole of it is in the tooltip.
    const whole = [n.headline, n.body, n.quote && `"${n.quote}"`]
        .filter(Boolean)
        .map((part) => String(part).replace(/[.\s]+$/, ""))
        .join(". ");
    return (
        <section
            class="agent-notice-line"
            classList={{ "agent-notice-line--credential": credential }}
            data-prompt-class={lineClass}
            aria-label={n.headline}
        >
            <PromptHeader class={lineClass} inline />
            <p class="agent-notice-line-text" {...tip(whole)}>
                <strong>{n.headline}</strong>
                <Show when={n.quote}>
                    {": "}
                    {n.quote}
                </Show>
            </p>
            {/* GitHub is connected, and its sign-in kept, in Connectors; an AWS login is the person's to renew on the host. */}
            <Show when={n.kind === "github"}>
                <Button variant="link" opens class="agent-notice-line-link" onClick={() => void openConnectors("accounts")}>
                    {t("agentNotice.openConnectors")}
                </Button>
            </Show>
            <CloseButton size="sm" label={t("agentNotice.dismiss")} tooltip={false} onClick={() => props.close()} />
        </section>
    );
}
