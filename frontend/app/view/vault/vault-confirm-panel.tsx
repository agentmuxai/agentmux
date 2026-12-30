// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Confirm it's you", asked inside the Reveal card or the export panel where the system has no prompt of its own
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §3.1): the login
// password, which the system checks, or the Vault passphrase (choosing one the first time). The answer goes to
// the host and nowhere else; the card keeps nothing of it once the panel closes.

import { createSignal, onCleanup, onMount, Show, type Accessor, type JSX } from "solid-js";

import { Button, ConfirmPanel, TextInput } from "@/app/element/ui";
import { revealDetail } from "@/app/element/ui/detail-reveal";
import { t } from "@/app/i18n/i18n";
import { getApi } from "@/util/app-api";
import type { ConfirmAction, ConfirmReply } from "./vault-store";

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

/** The system's own latest line while it checks the login password ("Place your finger on the reader"). */
function useSystemLine(on: boolean): [Accessor<string | null>, () => void] {
    const [line, setLine] = createSignal<string | null>(null);
    onMount(() => {
        if (!on) return;
        const stop = getApi()?.listen?.<{ line: string }>("vault-confirm-line", (p) => setLine(p?.line ?? null));
        onCleanup(() => void stop?.then((off) => off()));
    });
    return [line, () => setLine(null)];
}

export interface VaultConfirmPanelProps {
    /** The login password, checked by the system, or the Vault passphrase. */
    way: "password" | "passphrase";
    /** What is about to be shown or copied, in the person's words: "Intranet (password)". Unused for the export. */
    what: string;
    /** Showing it, copying it, or the unencrypted export. */
    use: ConfirmAction;
    /** No passphrase exists yet: the panel is for choosing one. */
    setting: boolean;
    /** Seconds this way is paused for when the panel opens. */
    waitSecs: number;
    /** Sends the answer to the host. */
    answer: (passphrase: string, repeat?: string) => Promise<ConfirmReply>;
    /** The person is confirmed: the card goes on with what they asked. */
    onConfirmed: () => void;
    onCancel: () => void;
    /** With the login password: ask for the Vault passphrase instead (the person's choice, offered while this way is paused). */
    onUsePassphrase?: () => void;
    /** With the login password: the system gave no answer, so the Vault passphrase is asked instead. */
    onUnavailable?: () => void;
}

/** The line that says what is about to be shown, copied or exported, and what to enter. */
function askKey(use: ConfirmAction, password: boolean): string {
    if (use === "exported") return password ? "vault.confirm.askExportPassword" : "vault.confirm.askExport";
    if (password) return use === "copied" ? "vault.confirm.askCopyPassword" : "vault.confirm.askShowPassword";
    return use === "copied" ? "vault.confirm.askCopy" : "vault.confirm.askShow";
}

/** What choosing a first passphrase is for: an export writes the secrets as soon as it is chosen, and says so. */
function setIntroKey(use: ConfirmAction): string {
    return use === "exported" ? "vault.confirm.setIntroExport" : "vault.confirm.setIntro";
}

/** The panel opens low in a card that scrolls: once it is laid out, the whole of it is brought into view, its top
 *  staying in sight. Answers the ref of an element inside the panel. */
function useBroughtIntoView(): (el: HTMLElement) => void {
    let inside: HTMLElement | undefined;
    onMount(() => {
        const frame = requestAnimationFrame(() => {
            const panel = inside?.closest<HTMLElement>(".ui-confirm-panel");
            if (panel) revealDetail(panel, panel);
        });
        onCleanup(() => cancelAnimationFrame(frame));
    });
    return (el) => (inside = el);
}

export function VaultConfirmPanel(props: VaultConfirmPanelProps): JSX.Element {
    const [typed, setTyped] = createSignal("");
    const [again, setAgain] = createSignal("");
    const [said, setSaid] = createSignal<string | null>(props.waitSecs > 0 ? t("vault.confirm.paused", { time: waitText(props.waitSecs) }) : null);
    const [sending, setSending] = createSignal(false);
    const [waiting, setWaiting] = createSignal(props.waitSecs > 0);
    const password = () => props.way === "password";
    const [systemLine, forgetLine] = useSystemLine(props.way === "password");
    const intro = useBroughtIntoView();

    // Enter sends the answer without the panel's Cancel waiting for it, so the panel can be left while the host is
    // still checking. What comes back then is for a question the person took back.
    let left = false;
    onCleanup(() => (left = true));

    const submit = async () => {
        if (sending()) return;
        if (props.setting) {
            if ([...typed()].length < MIN_PASSPHRASE) return void setSaid(t("vault.confirm.short", { n: MIN_PASSPHRASE }));
            if (typed() !== again()) return void setSaid(t("vault.confirm.mismatch"));
        }
        setSending(true);
        forgetLine();
        try {
            const reply = await props.answer(typed(), props.setting ? again() : undefined);
            // Whatever the answer was, it is not kept here.
            setTyped("");
            setAgain("");
            if (left) return;
            if (reply.confirmed) return props.onConfirmed();
            if (reply.unavailable) return props.onUnavailable?.();
            setWaiting((reply.wait_secs ?? 0) > 0);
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
            operatorOnly
            class="vault-confirm-panel"
            title={t("vault.confirm.title")}
            confirmLabel={t("vault.confirm.confirm")}
            cancelLabel={t("vault.confirm.cancel")}
            onConfirm={submit}
            onCancel={props.onCancel}
        >
            <p ref={intro}>{props.setting ? t(setIntroKey(props.use), { n: MIN_PASSPHRASE }) : t(askKey(props.use, password()), { what: props.what })}</p>
            {field(typed, setTyped, props.setting ? t("vault.confirm.newPassphrase") : t(password() ? "vault.confirm.password" : "vault.confirm.passphrase"), true)}
            <Show when={password() && sending()}>
                <p class="warden-manager-dim" role="status">
                    {systemLine() ?? t("vault.confirm.checking")}
                </p>
            </Show>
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
            <Show when={password() && waiting() && props.onUsePassphrase}>
                <Button density="compact" onClick={() => props.onUsePassphrase?.()}>
                    {t("vault.confirm.usePassphrase")}
                </Button>
            </Show>
        </ConfirmPanel>
    );
}
