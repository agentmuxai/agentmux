// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A machine this one is paired with: what it is called here, whose it is, what is shared with it, and Unpair as a panel inside the row, never
// a modal (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md sections 6.2 and 8).

import "./lan-pairing.scss";
import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { TextInput } from "@/app/element/ui/inputs";
import { Pill } from "@/app/element/ui/Pill";
import { t } from "@/app/i18n/i18n";
import { formatRelativeTime } from "@/util/format-time";
import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";
import type { PairingActor } from "./lan-pairing-actor";
import { pairingLabel } from "./lan-pairing-model";
import type { Pairing } from "./lan-pairing-state";

type Open = "none" | "unpair" | "name" | "share";

/** The agents of this machine to choose from, and Save: what this person's machine may reach. The whole list is sent, so it can also be emptied. */
function SharePanel(props: { p: Pairing; agentNames: string[]; actor: PairingActor; onDone: () => void }): JSX.Element {
    // Only what the person ticked or unticked here; every other box follows what is shared now, which can change while this is open.
    const [edits, setEdits] = createSignal<ReadonlyMap<string, boolean>>(new Map());
    const chosen = (name: string): boolean => {
        const key = name.toLowerCase();
        return edits().get(key) ?? props.p.shared.some((n) => n.toLowerCase() === key);
    };
    // What can be ticked: this machine's agents the window shows, and every agent already shared (a stopped one may not be in the list). A share is
    // replaced whole on Save, so an agent already shared is always offered and stays shared unless the person unticks it.
    const offered = createMemo(() => {
        const names = new Map(props.agentNames.map((n) => [n.toLowerCase(), n]));
        for (const shared of props.p.shared) if (!names.has(shared.toLowerCase())) names.set(shared.toLowerCase(), shared);
        return [...names.values()];
    });
    const toggle = (name: string, on: boolean) => setEdits((now) => new Map(now).set(name.toLowerCase(), on));
    const save = async () => {
        const done = await props.actor.run({ action: "share", install_id: props.p.install_id, agents: offered().filter(chosen) });
        if (done !== undefined) props.onDone();
    };
    return (
        <div class="lan-pair-panel" role="group" aria-label={t("lanPairing.shareAria", { name: pairingLabel(props.p) })}>
            <div class="lan-pair-ask">{t("lanPairing.shareWith", { name: pairingLabel(props.p) })}</div>
            <div class="lan-pair-note">{t("lanPairing.shareNote")}</div>
            <Show when={offered().length > 0} fallback={<div class="lan-pair-note">{t("lanPairing.noAgentsToShare")}</div>}>
                <div class="lan-pair-checks">
                    <For each={offered()}>
                        {(name) => (
                            <label class="lan-pair-check">
                                <input type="checkbox" checked={chosen(name)} onChange={(e) => toggle(name, e.currentTarget.checked)} />
                                <span>{name}</span>
                            </label>
                        )}
                    </For>
                </div>
            </Show>
            <div class="lan-pair-actions">
                <Button onClick={props.onDone}>{t("lanPairing.cancel")}</Button>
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
        </div>
    );
}

export function PairedRow(props: { p: Pairing; actor: PairingActor; /** Names of this machine's agents, for Share; without it there is no Share. */ agentNames?: string[] }): JSX.Element {
    const [open, setOpen] = createSignal<Open>("none");
    const close = () => setOpen("none");
    // Paired anew, or now counted as another kind of computer: what was chosen or typed for the old pairing is not carried over.
    createEffect(on([() => props.p.paired_at, () => props.p.relation], close, { defer: true }));
    const own = () => props.p.relation === "own";
    const seen = () => formatRelativeTime(props.p.last_seen_at * 1000, Date.now());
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
                <Button variant="link" onClick={() => setOpen(open() === "name" ? "none" : "name")}>
                    {t("lanPairing.rename")}
                </Button>
                <Show when={!own() && props.agentNames}>
                    <Button variant="link" onClick={() => setOpen(open() === "share" ? "none" : "share")}>
                        {t("lanPairing.share")}
                    </Button>
                </Show>
                <Button variant="link" tone="danger" onClick={() => setOpen("unpair")}>
                    {t("lanPairing.unpair")}
                </Button>
            </div>
            <Show when={!own()}>
                <div class="lan-pair-note" data-testid="lan-pair-shared">
                    {props.p.shared.length > 0
                        ? t("lanPairing.youShare", { agents: props.p.shared.join(", ") })
                        : t("lanPairing.youShareNone", { name: pairingLabel(props.p) })}
                    {props.p.shared_with_me.length > 0 ? ` · ${t("lanPairing.theyShare", { agents: props.p.shared_with_me.map((a) => `${a}@${pairingLabel(props.p)}`).join(", ") })}` : ""}
                </div>
            </Show>
            <Show when={open() === "name"}>
                <NamePanel p={props.p} actor={props.actor} onDone={close} />
            </Show>
            <Show when={open() === "share" && props.agentNames}>
                <SharePanel p={props.p} agentNames={props.agentNames ?? []} actor={props.actor} onDone={close} />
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
                </ConfirmPanel>
            </Show>
        </div>
    );
}
