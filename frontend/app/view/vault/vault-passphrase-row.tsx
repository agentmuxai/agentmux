// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault passphrase, where it is what confirms the person (Linux): whether it is set, which display AgentMux
// runs under, Change passphrase and Forgot it (a 24-hour wait, then a new one)
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §3.2, §4.4).
// Shown in the Vault pane's note on what it may ask; nothing here shows or keeps a typed passphrase once it is sent.

import { createSignal, onMount, Show, type JSX } from "solid-js";

import { Button, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { writeText } from "@/util/clipboard";
import { MIN_PASSPHRASE, replyText, waitText } from "./vault-confirm-panel";
import { confirmStatus, passphraseStep, type ConfirmStatus } from "./vault-store";

type Form = "change" | "reset" | null;

/** After Forgot it: how long is left, then Choose a new passphrase; or I remembered it. */
function ForgotWait(props: { left: number; busy: boolean; onSetNew: () => void; onRemembered: () => void }): JSX.Element {
    return (
        <div>
            {props.left === 0 ? t("vault.passphrase.waitOver") : t("vault.passphrase.waiting", { time: waitText(props.left) })}{" "}
            <Show when={props.left === 0}>
                <Button density="compact" onClick={props.onSetNew}>
                    {t("vault.passphrase.setNew")}
                </Button>
            </Show>
            <Button density="compact" onClick={props.onRemembered} disabled={props.busy}>
                {t("vault.passphrase.remembered")}
            </Button>
        </div>
    );
}

/** Whether the desktop's own password prompt can be used, and where no package installed its policy, the command that does. */
function DesktopPromptNote(props: { status: ConfirmStatus | null; onCopied: () => void }): JSX.Element {
    const copyInstall = async () => {
        await writeText(props.status?.polkit_install_command ?? "");
        props.onCopied();
    };
    return (
        <>
            <div>{props.status?.way === "polkit" ? t("vault.passphrase.desktopReady") : t("vault.passphrase.desktopNot", { why: props.status?.polkit_unavailable ?? "" })}</div>
            <Show when={props.status?.polkit_install_command}>
                <div>
                    {t("vault.passphrase.desktopInstall")}{" "}
                    <Button density="compact" onClick={() => copyInstall()}>
                        {t("vault.passphrase.desktopCopy")}
                    </Button>
                </div>
            </Show>
        </>
    );
}

export function VaultPassphraseRow(): JSX.Element {
    const [status, setStatus] = createSignal<ConfirmStatus | null>(null);
    const [form, setForm] = createSignal<Form>(null);
    const [old, setOld] = createSignal("");
    const [next, setNext] = createSignal("");
    const [again, setAgain] = createSignal("");
    const [said, setSaid] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);

    const load = async () => setStatus(await confirmStatus().catch(() => null));
    onMount(() => void load());

    const clear = () => {
        setOld("");
        setNext("");
        setAgain("");
        setForm(null);
    };
    const run = async (what: () => Promise<void>) => {
        setBusy(true);
        setSaid(null);
        try {
            await what();
        } catch (e) {
            setSaid(e instanceof Error ? e.message : String(e));
        } finally {
            setBusy(false);
        }
    };
    const submit = () =>
        run(async () => {
            if ([...next()].length < MIN_PASSPHRASE) return void setSaid(t("vault.confirm.short", { n: MIN_PASSPHRASE }));
            if (next() !== again()) return void setSaid(t("vault.confirm.mismatch"));
            const reply = await passphraseStep({ op: form() === "reset" ? "reset" : "change", old: old(), new: next(), repeat: again() });
            if (!reply.confirmed) return void setSaid(replyText(reply));
            clear();
            setSaid(t("vault.passphrase.changed"));
            await load();
        });
    const forgot = (op: "forgot" | "forgot_cancel") =>
        run(async () => {
            await passphraseStep({ op });
            await load();
        });

    const field = (value: () => string, set: (v: string) => void, label: string, first = false) => (
        <TextInput type="password" autocomplete="new-password" spellcheck={false} autofocus={first} detached aria-label={label} placeholder={label} value={value()} onInput={(e) => set(e.currentTarget.value)} />
    );
    const left = () => status()?.forgot_left_secs;

    return (
        <Show when={status() && status()?.way !== "os"}>
            <div class="vault-passphrase" data-testid="vault-passphrase">
                <DesktopPromptNote status={status()} onCopied={() => setSaid(t("vault.passphrase.desktopCopied"))} />
                <Show when={status()?.way === "password" || status()?.password_unavailable}>
                    <div>
                        {status()?.way === "password"
                            ? t("vault.passphrase.passwordReady", { service: status()?.password_service ?? "" })
                            : t("vault.passphrase.passwordNot", { why: status()?.password_unavailable ?? "" })}
                    </div>
                </Show>
                <div>
                    {status()?.set ? t("vault.passphrase.set") : t(status()?.way === "password" || status()?.way === "polkit" ? "vault.passphrase.notSetFallback" : "vault.passphrase.notSet")}{" "}
                    {status()?.display ? t(status()?.display === "wayland" ? "vault.passphrase.wayland" : "vault.passphrase.x11") : ""}
                </div>
                <Show when={status()?.set}>
                    <Show
                        when={left() === null || left() === undefined}
                        fallback={<ForgotWait left={left() ?? 0} busy={busy()} onSetNew={() => setForm("reset")} onRemembered={() => forgot("forgot_cancel")} />}
                    >
                        <Show when={form() === null}>
                            <Button density="compact" onClick={() => setForm("change")}>
                                {t("vault.passphrase.change")}
                            </Button>{" "}
                            <Button density="compact" onClick={() => forgot("forgot")} disabled={busy()}>
                                {t("vault.passphrase.forgot")}
                            </Button>
                        </Show>
                    </Show>
                </Show>
                <Show when={form()}>
                    <div class="vault-passphrase-form">
                        <Show when={form() === "change"}>{field(old, setOld, t("vault.passphrase.old"), true)}</Show>
                        {field(next, setNext, t("vault.confirm.newPassphrase"), form() === "reset")}
                        {field(again, setAgain, t("vault.confirm.repeat"))}
                        <Button tone="accent" density="compact" busy={busy()} onClick={() => submit()}>
                            {t("vault.passphrase.save")}
                        </Button>{" "}
                        <Button density="compact" onClick={clear}>
                            {t("vault.confirm.cancel")}
                        </Button>
                    </div>
                </Show>
                <Show when={said()}>
                    <div role="status">{said()}</div>
                </Show>
            </div>
        </Show>
    );
}
