// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The request a browser pane puts over its page when an agent or the page waits on the person: its words for each kind, and its buttons. */

import { placeText } from "@/app/deeplinks/place-markup";
import { createEffect, createSignal, For, Match, on, onCleanup, Show, Switch, type Accessor, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { PROMPT_CLASS_LOOK } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { tip } from "@/app/element/tip";
import { useMotion } from "@/app/motion/solid";
import { agentDisplayName, followAgentNames } from "@/app/store/agent-names";
import { attentionLook, dialogMessage, isTestPayment } from "./attention-kinds";
import { asksEachLine, hasEnterSpacePower, hasTerminalPower, hasUploadsPower, latePromptLimit, LINE_PREVIEW_CHARS, minutesLabel, siteLabel } from "./bypass";
import type { BrowserViewModel } from "./browser-model";
import { handoffAnswer, handoffAnswerLine, handoffBaseline, handoffPageChanged } from "./handoff-done";

type Part = { attention: Accessor<BrowserAttention> };

/** The agent's name, or the words for an agent that has none. */
function whoName(a: BrowserAttention): string {
    return agentDisplayName(a.agent ?? "") || t("browser.attention.anAgent");
}

/** The sites a bypass names, as one list. */
function sitesOf(a: BrowserAttention): string {
    return (a.origins ?? []).map(siteLabel).join(", ");
}
/** A long terminal line is read in full ("Show all") before Run it works. */
type LineView = { open: Accessor<boolean>; setOpen: (open: boolean) => void };

type Decision = Parameters<BrowserViewModel["resolveAttention"]>[0];
type HandoffFacts = Parameters<BrowserViewModel["resolveAttention"]>[1];

/** Runs `run` after the frame that carries the click's visible answer has been produced: the next frame, then a macrotask. */
function afterPaint(run: () => void): void {
    requestAnimationFrame(() => setTimeout(run, 0));
}

/**
 * The person's answer to the request. The banner answers the press in the frame of the click (it fades out through the
 * compositor, and the bar's progress mark turns on); only after that frame is the answer sent to the host and srv. If it
 * is refused, the banner comes back with the reason, never a silent loss. One `[perf]` line per answer says how long the
 * click took to show and how long the work took.
 */
function useAnswer(model: BrowserViewModel, a: Accessor<BrowserAttention>, root: () => HTMLElement | undefined) {
    const motion = useMotion();
    const [answering, setAnswering] = createSignal<Decision | null>(null);
    const [hidden, setHidden] = createSignal(false);
    const [failure, setFailure] = createSignal<string | null>(null);
    let fade: { cancel: () => void } | undefined;
    // `a` is the accessor <Show> hands the banner and it throws once the request is gone, so what a late callback needs to
    // know (is this banner still up, and is it still this request) is kept in plain variables.
    let disposed = false;
    let currentId = a().id;
    const reset = () => {
        fade?.cancel();
        fade = undefined;
        // A fade that has finished keeps its end state (fill: forwards) and its handle can no longer cancel it: clear it,
        // or the next request in this banner would sit at opacity 0.
        for (const animation of root()?.getAnimations?.() ?? []) animation.cancel();
        setAnswering(null);
        setHidden(false);
        model.setAnswering(false);
    };
    const answer = (decision: Decision, handoff?: HandoffFacts) => {
        if (answering()) return;
        const clickedAt = performance.now();
        const asked = currentId;
        setFailure(null);
        setAnswering(decision);
        model.setAnswering(true);
        const el = root();
        if (el) {
            const handle = motion.exit(el, "fade");
            fade = handle;
            // Out of the layout once it has faded; with motion off that is at once.
            void handle.finished.then(() => {
                if (!disposed && answering() && currentId === asked) setHidden(true);
            });
        }
        afterPaint(() => {
            const shown = performance.now() - clickedAt;
            const worked = performance.now();
            const line = (end: string) =>
                console.warn(`[perf] browser-answer ${decision} click-to-hidden ${shown.toFixed(1)}ms, work ${(performance.now() - worked).toFixed(1)}ms${end}`);
            model
                .resolveAttention(decision, handoff)
                .then(() => {
                    model.setAnswering(false);
                    line("");
                })
                .catch((err: unknown) => {
                    line(", refused");
                    if (disposed || currentId !== asked) return;
                    reset();
                    setFailure((typeof err === "string" ? err : err instanceof Error ? err.message : "") || "try again");
                    const back = root();
                    if (back) motion.enter(back, "slideY");
                });
        });
    };
    // Another request in the same banner is a new question: it starts out asked.
    createEffect(
        on(
            () => a().id,
            (id) => {
                currentId = id;
                reset();
                setFailure(null);
            },
            { defer: true }
        )
    );
    onCleanup(() => {
        disposed = true;
        model.setAnswering(false);
    });
    return { answer, answering, hidden, failure };
}

export function BrowserAttentionBanner(props: { model: BrowserViewModel; attention: Accessor<BrowserAttention> }): JSX.Element {
    const a = props.attention;
    const [open, setOpen] = createSignal(false);
    let root: HTMLDivElement | undefined;
    const { answer, answering, hidden, failure } = useAnswer(props.model, a, () => root);
    const handoff = useHandoffDone(props.model, a, answer);
    followAgentNames();
    return (
        <div
            ref={root}
            class="browser-attention prompt-frame"
            classList={{
                "browser-attention--answering": !!answering(),
                "browser-attention--gone": hidden(),
            }}
            data-kind={a().kind}
            data-prompt-class={attentionLook(a()).promptClass}
            data-operator-only
            role="alertdialog"
            aria-live="assertive"
        >
            <PromptHeader class={attentionLook(a()).promptClass} />
            <div class="browser-attention-body">
                <AttentionHead attention={a} />
                <AttentionDetails attention={a} open={open} setOpen={setOpen} />
                <Show when={failure() !== null}>
                    <div class="browser-attention-error" role="alert">
                        {t("browser.attention.answerRefused", { reason: failure() ?? "" })}
                    </div>
                </Show>
                <Show
                    when={handoff.checking()}
                    fallback={
                        <AttentionActions
                            model={props.model}
                            attention={a}
                            open={open}
                            setOpen={setOpen}
                            answer={answer}
                            done={handoff.pressDone}
                            answering={() => !!answering()}
                        />
                    }
                >
                    <HandoffCheck handoff={handoff} answering={() => !!answering()} />
                </Show>
            </div>
        </div>
    );
}

/**
 * The hand-off's Done (spec §4). A Done after a change in the page (its address or title since the card appeared) goes
 * straight through; with none, it opens the inline "Did you finish?" check instead, and "Yes, I finished" sends it.
 * Either way one log line says after how many seconds and whether the page had changed, and the same facts are
 * sent with the answer, so the agent is told too (SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §4).
 */
function useHandoffDone(model: BrowserViewModel, a: Accessor<BrowserAttention>, answer: (decision: Decision, handoff?: HandoffFacts) => void) {
    // The title is the page's own only once it has loaded; before that the pane shows a stand-in, which is not evidence.
    const page = () => ({ url: model.urlAtom() ?? "", title: (model.viewNameIsPlaceholder() ? "" : model.titleAtom()) ?? "" });
    let base = handoffBaseline(page(), Date.now());
    const [checking, setChecking] = createSignal(false);
    // Another request in the same banner is a new card: its own baseline, and not yet asked "did you finish?".
    createEffect(
        on(
            () => a().id,
            () => {
                base = handoffBaseline(page(), Date.now());
                setChecking(false);
            },
            { defer: true }
        )
    );
    const send = (changed: boolean) => {
        const facts = handoffAnswer(base, changed, Date.now());
        console.warn(handoffAnswerLine(a().id, facts));
        setChecking(false);
        answer("done", facts);
    };
    return {
        checking,
        /** The Done button: a hand-off with a change in the page goes through; one with none asks first. */
        pressDone: () => {
            if (a().kind !== "handoff") return answer(attentionLook(a()).answer);
            if (handoffPageChanged(base, page())) return send(true);
            setChecking(true);
        },
        yes: () => send(false),
        notYet: () => setChecking(false),
    };
}

/** "Nothing in the page has changed yet. Did you finish?", in the card itself: a panel, never a modal. */
function HandoffCheck(props: { handoff: ReturnType<typeof useHandoffDone>; answering: Accessor<boolean> }): JSX.Element {
    return (
        <div class="browser-attention-check" role="group" aria-label={t("browser.attention.handoffCheck")}>
            <div>{t("browser.attention.handoffCheck")}</div>
            <div class="browser-attention-actions">
                <Button tone="attention" density="comfortable" disabled={props.answering()} onClick={props.handoff.yes}>
                    {t("browser.attention.handoffYes")}
                </Button>
                <Button density="comfortable" disabled={props.answering()} onClick={props.handoff.notYet}>
                    {t("browser.attention.handoffNotYet")}
                </Button>
            </div>
        </div>
    );
}

/** The sentence a page's dialog starts with: asking something, and after whose action if an agent's. */
function dialogKey(a: BrowserAttention): string {
    return a.agent ? "browser.attention.dialogAskAfter" : "browser.attention.dialogAsk";
}

/** The sentence that says who wants what (the class icon is in the header above it). */
function AttentionHead(props: Part): JSX.Element {
    const a = props.attention;
    return (
        <div class="browser-attention-head">
            <Switch
                fallback={
                    <span>
                        <Rich
                            k={
                                a().kind === "handoff"
                                    ? "browser.attention.needs"
                                    : a().kind === "bypass"
                                      ? "browser.attention.bypassAsk"
                                      : "browser.attention.wants"
                            }
                            params={{
                                agent: whoName(a()),
                                what: (a().kind === "handoff" || a().kind === "bypass" ? a().reason : a().what) ?? "",
                            }}
                        />
                    </span>
                }
            >
                <Match when={attentionLook(a()).text}>{(text) => <span>{text()}</span>}</Match>
                <Match when={a().kind === "line"}>
                    <span>
                        <Rich
                            k={a().reason ? "browser.attention.lineWhy" : "browser.attention.line"}
                            params={{ agent: whoName(a()), site: siteLabel(a().origin ?? ""), reason: a().reason ?? "" }}
                        />
                    </span>
                </Match>
                <Match when={a().kind === "take"}>
                    <span>
                        <Rich
                            k={a().reason ? "browser.attention.takeWhy" : "browser.attention.take"}
                            params={{ agent: whoName(a()), reason: a().reason ?? "" }}
                        />
                    </span>
                </Match>
                <Match when={a().kind === "navigation"}>
                    <span>
                        <Rich
                            k={a().popup ? "browser.attention.navigationPopup" : "browser.attention.navigationGo"}
                            params={{ origin: a().origin ?? "" }}
                        />
                    </span>
                </Match>
                <Match when={a().kind === "dialog"}>
                    <span>
                        <Rich
                            k={dialogKey(a())}
                            params={{
                                origin: a().origin || t("browser.attention.thisSite"),
                                agent: agentDisplayName(a().agent ?? ""),
                            }}
                        />
                    </span>
                </Match>
            </Switch>
        </div>
    );
}

/** The picture of a canvas in an approval: only the small JPEG data URL srv makes, never an address a page could name. */
function isCanvasPicture(image: string | undefined): boolean {
    return typeof image === "string" && image.startsWith("data:image/jpeg;base64,") && image.length < 400_000;
}

/** What the request is about, in the lines under the head that its kind has. */
function AttentionDetails(props: Part & LineView): JSX.Element {
    const a = props.attention;
    return (
        <>
            <Show when={a().kind === "handoff"}>
                <div class="browser-attention-target">{t("browser.attention.handoffHint")}</div>
            </Show>
            <Show when={a().kind === "line"}>
                <LineDetails attention={a} open={props.open} setOpen={props.setOpen} />
            </Show>
            <Show when={a().kind === "approval" && a().description}>
                <div class="browser-attention-target browser-attention-description">
                    {(a().description ?? "").length > 200
                        ? `${(a().description ?? "").slice(0, 200)}…`
                        : a().description}
                </div>
            </Show>
            <Show when={isTestPayment(a())}>
                <div class="browser-attention-target browser-attention-test-payment">{t("browser.attention.testPayment")}</div>
            </Show>
            <Show when={a().kind === "approval" && a().why}>
                <div class="browser-attention-target">{t("browser.attention.askedBecause", { why: a().why ?? "" })}</div>
            </Show>
            {/* The page's own words, as text in a box of their own, so
                they can't pass for AgentMux's (dialogs spec §8.1). */}
            <Show when={a().kind === "dialog" && dialogMessage(a().message)}>
                <blockquote class="browser-attention-page-text">{dialogMessage(a().message)}</blockquote>
            </Show>
            <Show when={attentionLook(a()).showUrl && a().url}>
                <div class="browser-attention-target" {...tip(a().url)}>
                    {a().url}
                </div>
            </Show>
            <Show when={a().kind === "navigation"}>
                <div class="browser-attention-target">
                    {t(a().popup ? "browser.attention.navigationPopupNote" : "browser.attention.navigationGoNote")}
                </div>
            </Show>
            <Show when={a().kind === "bypass"}>
                <div class="browser-attention-target">
                    <Rich k="browser.attention.bypass" params={{ sites: sitesOf(a()), time: minutesLabel(a().minutes ?? 60) }} />
                </div>
            </Show>
            <Show when={a().kind === "bypass" && asksEachLine(a().powers)}>
                <div class="browser-attention-target">
                    <Rich k="browser.attention.bypassAskEach" params={{ sites: sitesOf(a()) }} />
                </div>
            </Show>
            <Show when={a().kind === "bypass" && hasTerminalPower(a().powers) && !asksEachLine(a().powers)}>
                <div class="browser-attention-target">
                    <Rich k="browser.attention.bypassTerminal" params={{ sites: sitesOf(a()), limit: latePromptLimit() }} />
                </div>
            </Show>
            <Show when={a().kind === "bypass" && hasEnterSpacePower(a().powers)}>
                <div class="browser-attention-target">
                    <Rich k="browser.attention.bypassEnterSpace" params={{ sites: sitesOf(a()) }} />
                </div>
            </Show>
            <Show when={a().kind === "bypass" && hasUploadsPower(a().powers)}>
                <div class="browser-attention-target">
                    <Rich k="browser.attention.bypassUploads" params={{ sites: sitesOf(a()) }} />
                </div>
            </Show>
            <Show when={a().window}>
                <div class="browser-attention-target">{t("browser.attention.popupWindow", { window: a().window ?? "" })}</div>
            </Show>
            <Show when={a().kind === "approval" && (a().fields?.length ?? 0) > 0}>
                <table class="browser-attention-fields">
                    <tbody>
                        <For each={a().fields}>
                            {(f) => (
                                <tr classList={{ "browser-attention-field-kept": f[2] === false }}>
                                    <td>{f[0]}</td>
                                    <td>
                                        {f[1]}
                                        {f[2] === false ? <span class="browser-attention-field-note"> {t("browser.attention.alreadyOnPage")}</span> : null}
                                    </td>
                                </tr>
                            )}
                        </For>
                    </tbody>
                </table>
            </Show>
            <Show when={a().kind === "approval" && isCanvasPicture(a().image)}>
                <img class="browser-attention-picture" src={a().image} alt={t("browser.attention.canvasPicture")} />
            </Show>
            <Show when={a().kind === "approval" && a().action}>
                <div class="browser-attention-target">{t("browser.attention.sendsTo", { action: a().action ?? "" })}</div>
            </Show>
        </>
    );
}

/** The terminal line to run, and what the terminal shows around it. Both are the page's: text only, in boxes of their own. */
function LineDetails(props: Part & LineView): JSX.Element {
    const a = props.attention;
    const line = () => a().line ?? "";
    const shown = () => (a().long && !props.open() ? `${line().slice(0, LINE_PREVIEW_CHARS)}…` : line());
    return (
        <>
            <pre class="browser-attention-line" aria-label={t("browser.attention.lineLabel")}>
                {shown()}
            </pre>
            <Show when={a().long && !props.open()}>
                <div class="browser-attention-actions">
                    <Button density="compact" onClick={() => props.setOpen(true)}>
                        {t("browser.attention.showAll", { length: line().length })}
                    </Button>
                </div>
            </Show>
            <Show when={(a().rows?.length ?? 0) > 0}>
                <div class="browser-attention-target">{t("browser.attention.terminalShows")}</div>
                <pre class="browser-attention-page-text">{(a().rows ?? []).join("\n")}</pre>
            </Show>
        </>
    );
}

/** The buttons: the answer for the kind, Always (a bypass kept in Settings), and the way out. */
function AttentionActions(
    props: Part & LineView & { model: BrowserViewModel; answer: (decision: Decision, handoff?: HandoffFacts) => void; done: () => void; answering: Accessor<boolean> }
): JSX.Element {
    const model = props.model;
    const a = props.attention;
    return (
        <div class="browser-attention-actions">
            <Show when={attentionLook(a()).back}>
                <Button
                    density={attentionLook(a()).density}
                    disabled={!model.canGoBackAtom() || props.answering()}
                    onClick={() => props.answer("back")}
                >
                    {t("browser.attention.back")}
                </Button>
            </Show>
            <Show when={attentionLook(a()).yes}>
                {(yes) => (
                    <Button
                        tone={attentionLook(a()).tone ?? PROMPT_CLASS_LOOK[attentionLook(a()).promptClass].tone}
                        density={attentionLook(a()).density}
                        disabled={props.answering() || (a().kind === "line" && !!a().long && !props.open())}
                        title={a().kind === "line" && a().long && !props.open() ? t("browser.attention.showAllFirst") : undefined}
                        onClick={props.done}
                    >
                        {yes()}
                    </Button>
                )}
            </Show>
            <Show when={a().kind === "bypass" && !a().local && hasTerminalPower(a().powers) && !asksEachLine(a().powers)}>
                <Button
                    density={attentionLook(a()).density}
                    title={t("browser.attention.allowAskTitle")}
                    disabled={props.answering()}
                    onClick={() => props.answer("approve_ask")}
                >
                    {t("browser.attention.allowAsk")}
                </Button>
            </Show>
            <Show when={a().kind === "bypass" && !a().local}>
                <Button
                    density={attentionLook(a()).density}
                    title={placeText("browser.attention.alwaysTitle")}
                    disabled={props.answering()}
                    onClick={() => props.answer("approve_always")}
                >
                    {t("browser.attention.always", {
                        agent: a().agent ? agentDisplayName(a().agent ?? "") : t("browser.attention.thisAgent"),
                    })}
                </Button>
            </Show>
            <Button density={attentionLook(a()).density} disabled={props.answering()} onClick={() => props.answer("cancel")}>
                {attentionLook(a()).no}
            </Button>
        </div>
    );
}
