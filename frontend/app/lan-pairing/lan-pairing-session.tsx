// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One pairing in progress, step by step (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 4.1): a request to answer,
// the code to read out, the code to type (or to compare, when the person prefers), and "my own machine" or "another person's". It is a
// panel in the flow of the network panel or Settings, never over the window.

import { Button } from "@/app/element/ui";
import { TextInput } from "@/app/element/ui/inputs";
import { Notice } from "@/app/element/ui/Notice";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";
import { createMemo, createSignal, Show, type JSX } from "solid-js";
import type { PairingActor } from "./lan-pairing-actor";
import { clock, endedByCancel, groupedCode, isCodeComplete, secondsLeft, sentence, sessionLabel, unanswered, unreachableHint } from "./lan-pairing-model";
import type { PairSession, Relation } from "./lan-pairing-state";

/** The code, large, for the person to read out to the other machine's person. */
function BigCode(props: { code: string }): JSX.Element {
    return (
        <div class="lan-pair-code" role="img" aria-label={t("lanPairing.codeAria", { code: props.code.split("").join(" ") })} data-testid="lan-pair-code">
            {groupedCode(props.code)}
        </div>
    );
}

/** The time left on a code, counting down. */
function CodeClock(props: { endsAt: number }): JSX.Element {
    const tick = useTick(1000);
    const left = createMemo(() => (tick(), secondsLeft(props.endsAt, Math.floor(Date.now() / 1000))));
    return <span class="lan-pair-clock">{t("lanPairing.codeLifetime", { time: clock(left()) })}</span>;
}

/** The asked person typing the code they read off the other screen. */
function TypeTheCode(props: { s: PairSession; actor: PairingActor }): JSX.Element {
    const [typed, setTyped] = createSignal("");
    const submit = async () => {
        if (!isCodeComplete(typed())) return;
        const ok = await props.actor.run({ action: "code", sid: props.s.sid, code: typed() });
        if (ok !== undefined) setTyped("");
    };
    return (
        <div class="lan-pair-step">
            <div class="lan-pair-ask">{t("lanPairing.typeTheCode", { name: sessionLabel(props.s) })}</div>
            <div class="lan-pair-entry">
                <TextInput
                    inputmode="numeric"
                    autocomplete="off"
                    maxLength={9}
                    value={typed()}
                    aria-label={t("lanPairing.codeBoxAria")}
                    placeholder="000 000"
                    onInput={(e) => setTyped(e.currentTarget.value)}
                    onKeyDown={(e) => e.key === "Enter" && void submit()}
                />
                <Button tone="accent" disabled={!isCodeComplete(typed()) || props.actor.busy()} onClick={() => submit()}>
                    {t("lanPairing.confirmCode")}
                </Button>
            </div>
            <div class="lan-pair-note">{t("lanPairing.triesLeft", { count: props.s.tries_left })}</div>
            <Button variant="link" onClick={() => props.actor.run({ action: "show_here", sid: props.s.sid })}>
                {t("lanPairing.showItHere")}
            </Button>
        </div>
    );
}

/** The asked person who chose to compare: the same code, and "does it match?". */
function CompareTheCode(props: { s: PairSession; actor: PairingActor }): JSX.Element {
    return (
        <div class="lan-pair-step">
            <Show when={props.s.code}>{(code) => <BigCode code={code()} />}</Show>
            <div class="lan-pair-ask">{t("lanPairing.doesItMatch", { name: sessionLabel(props.s) })}</div>
            <div class="lan-pair-actions">
                <Button tone="accent" disabled={props.actor.busy()} onClick={() => props.actor.run({ action: "compare", sid: props.s.sid, same: true })}>
                    {t("lanPairing.itMatches")}
                </Button>
                <Button tone="danger" disabled={props.actor.busy()} onClick={() => props.actor.run({ action: "compare", sid: props.s.sid, same: false })}>
                    {t("lanPairing.itDoesNot")}
                </Button>
            </div>
        </div>
    );
}

/** Both computers go by one person id: what that means, and a new id for this computer where it can take one. */
function SharedId(props: { s: PairSession; actor: PairingActor }): JSX.Element {
    const blocked = () => {
        const why = props.s.new_id_blocked;
        if (!why) return undefined;
        if (why.reason === "own") return t("lanPairing.newIdOwnFirst", { names: why.names.join(", ") });
        return t(why.reason === "signed_in" ? "lanPairing.newIdSignedIn" : "lanPairing.newIdUnread");
    };
    return (
        <div class="lan-pair-shared" data-testid="lan-pair-shared-id">
            <div class="lan-pair-note">{t("lanPairing.sharedId")}</div>
            <Show
                when={!blocked()}
                fallback={<div class="lan-pair-note">{blocked()}</div>}
            >
                <Button disabled={props.actor.busy()} onClick={() => props.actor.run({ action: "new_id" })}>
                    {t("lanPairing.useNewId")}
                </Button>
                <div class="lan-pair-note">{t("lanPairing.useNewIdNote")}</div>
            </Show>
        </div>
    );
}

/** "My own machine" or "another person's", with what the other person said when they already did. */
function WhoseMachine(props: { s: PairSession; actor: PairingActor }): JSX.Element {
    // The other computer proved it holds this computer's account (the server checked a proof; the person id it announces is public and proves
    // nothing): "my own computer" is the answer to lead with, and the screen says why. Otherwise neither leads.
    const same = () => props.s.same_account;
    const answer = (relation: Relation) => props.actor.run({ action: "answer", sid: props.s.sid, relation });
    return (
        <div class="lan-pair-step">
            <div class="lan-pair-ask">{t("lanPairing.whoseMachine", { name: sessionLabel(props.s) })}</div>
            <Show when={props.s.their_relation}>
                {(theirs) => (
                    <div class="lan-pair-note">{theirs() === "own" ? t("lanPairing.theySaidOwn") : t("lanPairing.theySaidOther")}</div>
                )}
            </Show>
            <div class="lan-pair-choices">
                <div class="lan-pair-choice">
                    <Button tone={same() ? "accent" : undefined} disabled={props.actor.busy()} data-recommended={same() ? "" : undefined} onClick={() => answer("own")}>
                        {t("lanPairing.myOwn")}
                    </Button>
                    <Show when={same()}>
                        <div class="lan-pair-note" data-testid="lan-pair-recommended">{t("lanPairing.sameAccount")}</div>
                    </Show>
                    <div class="lan-pair-note" data-testid="lan-pair-own-line">{t("lanPairing.myOwnLine")}</div>
                </div>
                <div class="lan-pair-choice">
                    <Button disabled={props.actor.busy() || props.s.shared_id} onClick={() => answer("other")}>
                        {t("lanPairing.anotherPersons")}
                    </Button>
                    <div class="lan-pair-note" data-testid="lan-pair-other-line">{t("lanPairing.anotherPersonsLine")}</div>
                    <Show when={props.s.shared_id}>
                        <SharedId s={props.s} actor={props.actor} />
                    </Show>
                </div>
            </div>
            <div class="lan-pair-note">{t("lanPairing.lowerAnswer")}</div>
        </div>
    );
}

/** A pairing the person is in the middle of. */
export function SessionPanel(props: { s: PairSession; actor: PairingActor }): JSX.Element {
    const cancel = () => props.actor.run({ action: "cancel", sid: props.s.sid });
    const body = (): JSX.Element => {
        const s = props.s;
        switch (s.phase) {
            case "hello":
                return <div class="lan-pair-note">{t("lanPairing.waitingForPair", { name: sessionLabel(s) })}</div>;
            case "exchange":
                return <div class="lan-pair-note">{t("lanPairing.exchanging", { name: sessionLabel(s) })}</div>;
            case "code":
                if (s.role === "asking") {
                    return (
                        <div class="lan-pair-step">
                            <Show when={s.code}>{(code) => <BigCode code={code()} />}</Show>
                            <div class="lan-pair-ask">{t("lanPairing.readItOut", { name: sessionLabel(s) })}</div>
                            <CodeClock endsAt={s.expires_at} />
                        </div>
                    );
                }
                return s.mode === "compare" ? <CompareTheCode s={s} actor={props.actor} /> : <TypeTheCode s={s} actor={props.actor} />;
            case "relation":
                return <WhoseMachine s={s} actor={props.actor} />;
            case "sealing":
                return <div class="lan-pair-note">{t("lanPairing.finishing")}</div>;
            default:
                return <></>;
        }
    };
    return (
        <div class="lan-pair-panel" role="group" aria-label={t("lanPairing.sessionAria", { name: sessionLabel(props.s) })} data-testid="lan-pair-session">
            <div class="lan-pair-title">
                <span class="lan-pair-who">{sessionLabel(props.s)}</span>
                <Show when={props.s.host && props.s.host !== props.s.name}>
                    <span class="lan-pair-host">{props.s.host}</span>
                </Show>
            </div>
            {body()}
            <Show when={props.actor.error()}>
                <Notice tone="danger" onDismiss={props.actor.clearError}>
                    {props.actor.error()}
                </Notice>
            </Show>
            <div class="lan-pair-actions">
                <Button variant="link" onClick={cancel}>
                    {t("lanPairing.cancel")}
                </Button>
            </div>
        </div>
    );
}

/** A request from another machine: who claims to ask, from where, and Pair or Ignore. Nothing else happens until the person chooses. */
export function RequestPanel(props: { s: PairSession; actor: PairingActor }): JSX.Element {
    return (
        <div class="lan-pair-panel lan-pair-request" role="group" aria-label={t("lanPairing.requestAria", { name: sessionLabel(props.s) })} data-testid="lan-pair-request">
            <div class="lan-pair-ask">{t("lanPairing.wantsToPair", { name: sessionLabel(props.s), host: props.s.host || props.s.install_id })}</div>
            <div class="lan-pair-note">{t("lanPairing.nameIsAClaim")}</div>
            <Show when={props.actor.error()}>
                <Notice tone="danger" onDismiss={props.actor.clearError}>
                    {props.actor.error()}
                </Notice>
            </Show>
            <div class="lan-pair-actions">
                <Button tone="accent" disabled={props.actor.busy()} onClick={() => props.actor.run({ action: "accept", sid: props.s.sid })}>
                    {t("lanPairing.pair")}
                </Button>
                <Button disabled={props.actor.busy()} onClick={() => props.actor.run({ action: "ignore", sid: props.s.sid })}>
                    {t("lanPairing.ignore")}
                </Button>
            </div>
        </div>
    );
}

/** A pairing that did not complete: one line, so a failed attempt is never silent. */
export function FailedLine(props: { s: PairSession; actor: PairingActor; onNetwork: boolean }): JSX.Element {
    const host = () => props.s.host || sessionLabel(props.s);
    const silent = () => unanswered(props.s.failed ?? "", host());
    const hint = () => unreachableHint(props.s.failed ?? "");
    const compared = () => (
        <Show when={!endedByCancel(props.s)} fallback={t("lanPairing.cancelled", { host: host() })}>
            {t("lanPairing.didNotMatch", { host: host() })}
            <Show when={props.s.failed}>
                <span class="lan-pair-note"> {sentence(props.s.failed ?? "")}</span>
            </Show>
        </Show>
    );
    return (
        <div class="lan-pair-failed" role="status" data-testid="lan-pair-failed">
            <Show
                when={silent()}
                fallback={
                    <Show when={hint()} fallback={compared()}>
                        {t("lanPairing.unreachable", { host: host() })}
                        <span class="lan-pair-note"> {hint()}</span>
                    </Show>
                }
            >
                {(said) => (
                    <>
                        {said().line}
                        <Show when={said().hint}>
                            <span class="lan-pair-note"> {said().hint}</span>
                        </Show>
                        <Show when={props.onNetwork}>
                            <div class="lan-pair-actions">
                                <Button disabled={props.actor.busy()} onClick={() => props.actor.run({ action: "ask", install_id: props.s.install_id })}>
                                    {t("lanPairing.tryAgain")}
                                </Button>
                            </div>
                        </Show>
                    </>
                )}
            </Show>
        </div>
    );
}
