// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Confirm it's you", asked inside the Reveal card where the system has no prompt of its own
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §3.1): the Vault
// passphrase, or choosing one the first time. The answer goes to the host and nowhere else; the card
// keeps nothing of it once the panel closes.

import { createSignal, Show, type JSX } from "solid-js";

import { ConfirmPanel, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { ConfirmReply } from "./vault-store";

/** The shortest passphrase the host takes. */
export const MIN_PASSPHRASE = 8;

/** How long to wait, in the person's words: seconds, then minutes, then hours. */
export function waitText(secs: number): string {
    if (secs < 90) return t("vault.confirm.seconds", { n: Math.max(1, Math.ceil(secs)) });
    return secs < 5400 ? t("vault.confirm.minutes", { n: Math.ceil(secs / 60) }) : t("vault.confirm.hours", { n: Math.ceil(secs / 3600) });
}

/** What to say about an answer that did not confirm the person; null when it did. */
export function replyText(reply: ConfirmReply): string | null {
    if (reply.confirmed) return null;
    const wait = reply.wait_secs ?? 0;
    if (!reply.wrong) return wait > 0 ? t("vault.confirm.paused", { time: waitText(wait) }) : t("vault.confirm.wrong");
    if (wait > 0) return t("vault.confirm.wrongWait", { time: waitText(wait) });
    return (reply.free ?? 0) > 0 ? t("vault.confirm.wrongFree", { n: reply.free }) : t("vault.confirm.wrong");
}

export interface VaultConfirmPanelProps {
    /** What is about to be shown or copied, in the person's words: "Intranet (password)". */
    what: string;
    /** Showing it or copying it. */
    use: "revealed" | "copied";
    /** No passphrase exists yet: the panel is for choosing one. */
    setting: boolean;
    /** Seconds this way is paused for when the panel opens. */
    waitSecs: number;
    /** Sends the answer to the host. */
    answer: (passphrase: string, repeat?: string) => Promise<ConfirmReply>;
    /** The person is confirmed: the card goes on with what they asked. */
    onConfirmed: () => void;
    onCancel: () => void;
}

export function VaultConfirmPanel(props: VaultConfirmPanelProps): JSX.Element {
    const [typed, setTyped] = createSignal("");
    const [again, setAgain] = createSignal("");
    const [said, setSaid] = createSignal<string | null>(props.waitSecs > 0 ? t("vault.confirm.paused", { time: waitText(props.waitSecs) }) : null);
    const [sending, setSending] = createSignal(false);

    const submit = async () => {
        if (sending()) return;
        if (props.setting) {
            if ([...typed()].length < MIN_PASSPHRASE) return void setSaid(t("vault.confirm.short", { n: MIN_PASSPHRASE }));
            if (typed() !== again()) return void setSaid(t("vault.confirm.mismatch"));
        }
        setSending(true);
        try {
            const reply = await props.answer(typed(), props.setting ? again() : undefined);
            // Whatever the answer was, it is not kept here.
            setTyped("");
            setAgain("");
            if (reply.confirmed) return props.onConfirmed();
            setSaid(replyText(reply));
        } catch (e) {
            setSaid(e instanceof Error ? e.message : String(e));
        } finally {
            setSending(false);
        }
    };

    const field = (value: () => string, set: (v: string) => void, label: string, first: boolean) => (
        <TextInput
            type="password"
            autocomplete={props.setting ? "new-password" : "current-password"}
            spellcheck={false}
            aria-label={label}
            placeholder={label}
            value={value()}
            autofocus={first}
            detached
            onInput={(e) => set(e.currentTarget.value)}
            onKeyDown={(e) => {
                if (e.key === "Enter") {
                    e.preventDefault();
                    void submit();
                }
            }}
        />
    );

    return (
        <ConfirmPanel
            class="vault-confirm-panel"
            title={t("vault.confirm.title")}
            confirmLabel={t("vault.confirm.confirm")}
            cancelLabel={t("vault.confirm.cancel")}
            onConfirm={submit}
            onCancel={props.onCancel}
        >
            <p>
                {props.setting
                    ? t("vault.confirm.setIntro")
                    : t(props.use === "copied" ? "vault.confirm.askCopy" : "vault.confirm.askShow", { what: props.what })}
            </p>
            {field(typed, setTyped, props.setting ? t("vault.confirm.newPassphrase", { n: MIN_PASSPHRASE }) : t("vault.confirm.passphrase"), true)}
            <Show when={props.setting}>
                {field(again, setAgain, t("vault.confirm.repeat"), false)}
                <p class="warden-manager-dim">{t("vault.confirm.setNote")}</p>
                <p class="warden-manager-dim">{t("vault.confirm.reuse")}</p>
            </Show>
            <Show when={said()}>
                <div class="warden-manager-error" role="alert">
                    {said()}
                </div>
            </Show>
        </ConfirmPanel>
    );
}
