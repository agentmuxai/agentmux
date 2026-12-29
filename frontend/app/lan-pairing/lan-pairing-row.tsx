// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A machine this one is paired with: what it is called here, whose it is, what is shared with it, and Unpair as a panel inside the row, never
// a modal (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md sections 6.2 and 8).

import { agentRoster } from "@/app/store/agent-names";
import "./lan-pairing.scss";
import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { TextInput } from "@/app/element/ui/inputs";
import { Notice } from "@/app/element/ui/Notice";
import { Pill } from "@/app/element/ui/Pill";
import { t } from "@/app/i18n/i18n";
import { formatRelativeTime } from "@/util/format-time";
import { createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { useTick } from "@/app/hook/useTick";
import { GrantPanel, REREAD_MS, type Computers } from "./lan-computers";
import type { PairingActor } from "./lan-pairing-actor";
import { pairingLabel } from "./lan-pairing-model";
import type { Pairing } from "./lan-pairing-state";

type Open = "none" | "unpair" | "name" | "share" | "grants";

/** An agent of this machine that can be shared: the id it is asked for by, and the name a person reads. */
export type ShareAgent = { id: string; name: string };

/** The agent `entry` of a share means: by id, else by name (a share kept before ids were). */
function agentFor(agents: ShareAgent[], entry: string): ShareAgent | undefined {
    const key = entry.toLowerCase();
    return agents.find((a) => a.id.toLowerCase() === key) ?? agents.find((a) => a.name.toLowerCase() === key);
}

const nameOf = (agents: ShareAgent[], entry: string) => agentFor(agents, entry)?.name ?? entry;

/** This machine's agents as the window knows them: what Share offers, and what a share's entry is called. */
export const rosterAgents = (): ShareAgent[] => agentRoster().map((a) => ({ id: a.slug || a.id, name: a.name?.trim() || a.slug || a.id }));

/** The shares that cover an agent: not one kept under a name that more than one agent now goes by. */
const covering = (p: Pairing) => p.shared.filter((entry) => !p.choose_again?.includes(entry));

/** The agents of this machine to choose from, and Save: what this person's machine may reach. The whole list is sent, so it can also be emptied. */
function SharePanel(props: { p: Pairing; agents: ShareAgent[]; actor: PairingActor; onDone: (notShared: string[]) => void }): JSX.Element {
    const [chosen, setChosen] = createSignal<string[]>(covering(props.p).map((n) => (agentFor(props.agents, n)?.id ?? n).toLowerCase()));
    // What can be ticked: this machine's agents the window shows, and every agent already shared (a stopped one may not be in the list). A share is
    // replaced whole on Save, so an agent already shared is always offered and stays shared unless the person unticks it.
    const offered = createMemo(() => {
        const all = new Map(props.agents.map((a) => [a.id.toLowerCase(), a]));
        for (const shared of covering(props.p)) if (!agentFor(props.agents, shared)) all.set(shared.toLowerCase(), { id: shared, name: shared });
        return [...all.values()];
    });
    /** Two agents of one name are told apart by their ids. */
    const label = (agent: ShareAgent) => (offered().filter((a) => a.name === agent.name).length > 1 ? `${agent.name} (${agent.id})` : agent.name);
    const toggle = (id: string, on: boolean) => {
        const key = id.toLowerCase();
        setChosen((now) => (on ? [...new Set([...now, key])] : now.filter((n) => n !== key)));
    };
    const save = async () => {
        const agents = offered().filter((a) => chosen().includes(a.id.toLowerCase())).map((a) => a.id);
        const done = await props.actor.run<{ not_shared?: string[] }>({ action: "share", install_id: props.p.install_id, agents });
        if (done !== undefined) props.onDone((done.not_shared ?? []).map((id) => nameOf(props.agents, id)));
    };
    return (
        <div class="lan-pair-panel" role="group" aria-label={t("lanPairing.shareAria", { name: pairingLabel(props.p) })}>
            <div class="lan-pair-ask">{t("lanPairing.shareWith", { name: pairingLabel(props.p) })}</div>
            <div class="lan-pair-note">{t("lanPairing.shareNote")}</div>
            <Show when={offered().length > 0} fallback={<div class="lan-pair-note">{t("lanPairing.noAgentsToShare")}</div>}>
                <div class="lan-pair-checks">
                    <For each={offered()}>
                        {(agent) => (
                            <label class="lan-pair-check">
                                <input type="checkbox" checked={chosen().includes(agent.id.toLowerCase())} onChange={(e) => toggle(agent.id, e.currentTarget.checked)} />
                                <span>{label(agent)}</span>
                            </label>
                        )}
                    </For>
                </div>
            </Show>
            <Show when={props.actor.error()}>
                <Notice tone="danger" onDismiss={props.actor.clearError}>
                    {props.actor.error()}
                </Notice>
            </Show>
            <div class="lan-pair-actions">
                <Button onClick={() => props.onDone([])}>{t("lanPairing.cancel")}</Button>
                <Button tone="accent" disabled={props.actor.busy() || offered().length === 0} onClick={() => save()}>
                    {t("lanPairing.save")}
                </Button>
            </div>
        </div>
    );
}

/** The local name for this machine: a note for this person only, never sent. */
function NamePanel(props: { p: Pairing; actor: PairingActor; onDone: () => void }): JSX.Element {
    const [text, setText] = createSignal(props.p.nickname);
    const save = async () => {
        const done = await props.actor.run({ action: "nickname", install_id: props.p.install_id, nickname: text().trim() });
        if (done !== undefined) props.onDone();
    };
    return (
        <div class="lan-pair-panel" role="group" aria-label={t("lanPairing.nameAria")}>
            <div class="lan-pair-entry">
                <TextInput
                    value={text()}
                    maxLength={40}
                    placeholder={t("lanPairing.nicknamePlaceholder")}
                    aria-label={t("lanPairing.nicknameAria")}
                    onInput={(e) => setText(e.currentTarget.value)}
                    onKeyDown={(e) => e.key === "Enter" && void save()}
                />
                <Button tone="accent" disabled={props.actor.busy()} onClick={() => save()}>
                    {t("lanPairing.save")}
                </Button>
                <Button onClick={props.onDone}>{t("lanPairing.cancel")}</Button>
            </div>
            <Show when={props.actor.error()}>
                <Notice tone="danger" onDismiss={props.actor.clearError}>
                    {props.actor.error()}
                </Notice>
            </Show>
        </div>
    );
}

/** What is shared with another person and by them, and which of my shares have to be chosen again. */
function SharedLines(props: { p: Pairing; agents: ShareAgent[] }): JSX.Element {
    /** Two shared agents of one name are told apart by their ids, as in the picker. */
    const mine = () => {
        const shared = covering(props.p).map((entry) => ({ entry, name: nameOf(props.agents, entry) }));
        return shared.map((a) => (shared.filter((b) => b.name === a.name).length > 1 ? `${a.name} (${a.entry})` : a.name));
    };
    const theirs = () => props.p.shared_with_me.map((a) => `${a}@${props.p.handle || pairingLabel(props.p)}`);
    return (
        <>
            <div class="lan-pair-note" data-testid="lan-pair-shared">
                {mine().length > 0 ? t("lanPairing.youShare", { agents: mine().join(", ") }) : t("lanPairing.youShareNone", { name: pairingLabel(props.p) })}
                {theirs().length > 0 ? ` · ${t("lanPairing.theyShare", { agents: theirs().join(", ") })}` : ""}
            </div>
            <Show when={props.p.choose_again?.length}>
                <Notice class="lan-pair-names-notice" tone="warning" label={t("lanPairing.chooseAgainTitle")}>
                    {t("lanPairing.chooseAgain", { agents: (props.p.choose_again ?? []).join(", ") })}
                </Notice>
            </Show>
        </>
    );
}

type PairedRowProps = {
    p: Pairing;
    actor: PairingActor;
    /** This machine's agents, for Share; without them there is no Share. */
    agents?: ShareAgent[];
    /** To say what is shared by name where there is no Share. */
    names?: ShareAgent[];
    /** What my computers may do here; a row of my own computer opens its ticks. */
    computers?: Computers;
};

export function PairedRow(props: PairedRowProps): JSX.Element {
    const [open, setOpen] = createSignal<Open>("none");
    const close = () => setOpen("none");
    const [notShared, setNotShared] = createSignal<string[]>([]);
    const own = () => props.p.relation === "own";
    const tick = useTick(REREAD_MS);
    const seen = () => (tick(), formatRelativeTime(props.p.last_seen_at * 1000, Date.now()));
    return (
        <div class="lan-pair-row" data-testid="lan-pair-row">
            <div class="lan-pair-line">
                <span class="lan-pair-who">{pairingLabel(props.p)}</span>
                <Show when={props.p.host && props.p.host !== pairingLabel(props.p)}>
                    <span class="lan-pair-note" data-testid="lan-pair-row-host">{t("lanPairing.onHost", { host: props.p.host })}</span>
                </Show>
                <Pill class="lan-pair-pill" tone={own() ? "ok" : "accent"}>{own() ? t("lanPairing.myMachine") : t("lanPairing.personsMachine", { name: props.p.name || t("lanPairing.anotherPerson") })}</Pill>
                <Show when={props.p.made === "hand"}>
                    <span class="lan-pair-note" {...tip(t("lanPairing.byHandHint"))}>
                        {t("lanPairing.byHand")}
                    </span>
                </Show>
                <span class="lan-pair-note">{t("lanPairing.lastSeen", { when: seen() })}</span>
                <span class="lan-pair-spacer" />
                <Show when={own() && props.computers?.byInstall(props.p.install_id)}>
                    <Button variant="link" aria-expanded={open() === "grants"} onClick={() => setOpen(open() === "grants" ? "none" : "grants")}>
                        {t("lanComputers.mayDo")} {open() === "grants" ? "▾" : "▸"}
                    </Button>
                </Show>
                <Button variant="link" onClick={() => setOpen(open() === "name" ? "none" : "name")}>
                    {t("lanPairing.rename")}
                </Button>
                <Show when={!own() && props.agents}>
                    <Button variant="link" onClick={() => setOpen(open() === "share" ? "none" : "share")}>
                        {t("lanPairing.share")}
                    </Button>
                </Show>
                <Button variant="link" tone="danger" onClick={() => setOpen("unpair")}>
                    {t("lanPairing.unpair")}
                </Button>
            </div>
            <Show when={!own()}>
                <SharedLines p={props.p} agents={props.agents ?? props.names ?? []} />
            </Show>
            <Show when={open() === "grants" && props.computers?.byInstall(props.p.install_id)}>
                {(c) => <GrantPanel c={c()} computers={props.computers!} />}
            </Show>
            <Show when={open() === "name"}>
                <NamePanel p={props.p} actor={props.actor} onDone={close} />
            </Show>
            <Show when={open() === "share" && props.agents}>
                <SharePanel
                    p={props.p}
                    agents={props.agents ?? []}
                    actor={props.actor}
                    onDone={(failed) => {
                        setNotShared(failed);
                        close();
                    }}
                />
            </Show>
            <Show when={notShared().length > 0}>
                <Notice class="lan-pair-names-notice" tone="danger" label={t("lanPairing.notShared")} onDismiss={() => setNotShared([])}>
                    {notShared().join(", ")}
                </Notice>
            </Show>
            <Show when={open() === "unpair"}>
                <ConfirmPanel
                    title={t("lanPairing.unpairTitle", { name: pairingLabel(props.p) })}
                    confirmLabel={t("lanPairing.unpair")}
                    cancelLabel={t("lanPairing.keep")}
                    destructive
                    onConfirm={async () => {
                        const done = await props.actor.run({ action: "unpair", install_id: props.p.install_id });
                        if (done !== undefined) close();
                    }}
                    onCancel={close}
                >
                    {t("lanPairing.unpairBody")}
                    <Show when={props.actor.error()}>
                        <Notice tone="danger" onDismiss={props.actor.clearError}>
                            {props.actor.error()}
                        </Notice>
                    </Show>
                </ConfirmPanel>
            </Show>
        </div>
    );
}
