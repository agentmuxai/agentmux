// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Reveal and Copy (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.3).
// Each confirms the person first, through the host: the system's own prompt (Windows Hello, Touch ID), or
// on Linux a panel of ours in this card (vault-confirm-panel.tsx). Copy never
// brings the value into the page: the host puts it on the clipboard and clears
// it 30 seconds later. Reveal shows the value for a few seconds, and hides it
// when the dialog closes or the window loses focus.

import { createContext, createEffect, createSignal, For, on, onCleanup, onMount, Show, useContext, type Accessor, type JSX } from "solid-js";
import { createStore } from "solid-js/store";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { getPlatform } from "@/util/platformutil";
import { errorText } from "./vault-action";
import { vaultKind } from "./vault-kinds";
import { VaultConfirmPanel } from "./vault-confirm-panel";
import { answerConfirm, beginConfirm, copyVaultPart, revealVaultPart, type ConfirmUse } from "./vault-store";

/** How long a revealed value stays on screen. */
export const REVEAL_SHOWN_MS = 15_000;

/** What confirms the person on this OS, in its own words: the system's prompt, or on Linux the Vault passphrase. */
function confirmedBy(platform: string): string {
    if (platform === "darwin") return t("vault.reveal.byMac");
    return platform === "win32" ? t("vault.reveal.byWindows") : t("vault.reveal.byPassphrase");
}

/** The panel that asks inside the card: which part and use it is for, and what it asks. */
interface Asking {
    part: string;
    use: ConfirmUse;
    setting: boolean;
    waitSecs: number;
}

/** Whether the Vault is on screen: its pane is in the active tab of a shown window. */
export const VaultShown = createContext<Accessor<boolean>>(() => true);

/** One part of the entry: its label, the value (dots until shown), and Reveal or Hide and Copy. */
function PartRow(props: {
    part: { name: string; label: string };
    value: string | undefined;
    revealing: boolean;
    copying: boolean;
    onReveal: () => void;
    onHide: () => void;
    onCopy: () => void;
}): JSX.Element {
    return (
        <div class="vault-reveal-part" data-part={props.part.name}>
            <span class="vault-reveal-label">{props.part.label}</span>
            <span class="warden-manager-mono vault-reveal-value" data-revealed={props.value ? "" : undefined}>
                {props.value || "••••••••"}
            </span>
            <Show
                when={props.value}
                fallback={
                    <Button density="compact" icon="eye" busy={props.revealing} onClick={props.onReveal}>
                        {t("vault.reveal.reveal")}
                    </Button>
                }
            >
                <Button density="compact" icon="eye-slash" onClick={props.onHide}>
                    {t("vault.reveal.hide")}
                </Button>
            </Show>
            <Button density="compact" icon="copy" busy={props.copying} onClick={props.onCopy}>
                {t("vault.reveal.copy")}
            </Button>
        </div>
    );
}

/** The panel that asks inside the card, for the part and use that were pressed. */
function AskPanel(props: {
    entry: VaultEntryInfo;
    parts: { name: string; label: string }[];
    asking: Asking;
    onConfirmed: () => void;
    onCancel: () => void;
}): JSX.Element {
    const a = props.asking;
    return (
        <VaultConfirmPanel
            what={`${props.entry.label} (${props.parts.find((p) => p.name === a.part)?.label ?? a.part})`}
            use={a.use}
            setting={a.setting}
            waitSecs={a.waitSecs}
            answer={(passphrase, repeat) => answerConfirm(props.entry.id, a.part, a.use, passphrase, repeat)}
            onConfirmed={props.onConfirmed}
            onCancel={props.onCancel}
        />
    );
}

export function VaultRevealDialog(props: { entry: VaultEntryInfo; onClose: () => void }): JSX.Element {
    const entry = props.entry;
    const kind = vaultKind(entry.kind);
    const parts = (kind?.parts ?? []).filter((p) => entry.parts_set.includes(p.name));
    const [shown, setShown] = createStore<Record<string, string>>({});
    const [busy, setBusy] = createSignal<string | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [notice, setNotice] = createSignal<string | null>(null);
    const timers = new Map<string, ReturnType<typeof setTimeout>>();
    const [asking, setAsking] = createSignal<Asking | null>(null);

    const hide = (part: string) => {
        clearTimeout(timers.get(part));
        timers.delete(part);
        setShown(part, "");
    };
    // Bumped when the dialog closes: a Reveal still waiting for Windows Hello
    // then finds it changed and shows nothing.
    let closed = 0;
    const hideAll = () => parts.forEach((p) => hide(p.name));
    // Losing focus hides what is shown, including while a Reveal or Copy waits:
    // the Windows Hello prompt takes focus from this window, which must not leave
    // an earlier value on screen. The pending Reveal still shows its own result.
    const onBlur = hideAll;
    onMount(() => window.addEventListener("blur", onBlur));
    // Switching away (another tab) closes it, which hides every value:
    // the section stays mounted, so a value would otherwise wait in a hidden dialog.
    const shownNow = useContext(VaultShown);
    createEffect(on(shownNow, (on) => !on && props.onClose(), { defer: true }));
    onCleanup(() => {
        window.removeEventListener("blur", onBlur);
        closed++;
        hideAll();
    });

    // "cancelled" is the person dismissing the OS prompt: not an error.
    const run = async (key: string, what: () => Promise<void>) => {
        setBusy(key);
        setError(null);
        setNotice(null);
        try {
            await what();
        } catch (e) {
            const m = errorText(e);
            if (!/\bcancelled\b/i.test(m)) setError(m);
        } finally {
            setBusy(null);
        }
    };

    const showValue = async (part: string) => {
        const before = closed;
        const value = await revealVaultPart(entry.id, part, entry.label);
        if (closed !== before) return;
        setShown(part, value);
        timers.set(part, setTimeout(() => hide(part), REVEAL_SHOWN_MS));
    };

    const copyValue = async (part: string) => {
        const secs = await copyVaultPart(entry.id, part, entry.label);
        setNotice(t("vault.reveal.copied", { secs }));
    };

    /** Asks the host to confirm the person. True when they are (the system's prompt said so); false when the panel in the card is to ask. */
    const confirmFirst = async (part: string, use: ConfirmUse): Promise<boolean> => {
        const begun = await beginConfirm(entry.id, part, use, entry.label);
        if (begun.confirmed) return true;
        setAsking({ part, use, setting: begun.set === false, waitSecs: begun.wait_secs ?? 0 });
        return false;
    };

    const reveal = (part: string) =>
        run(part, async () => {
            if (await confirmFirst(part, "revealed")) await showValue(part);
        });

    const copy = (part: string) =>
        run(`copy:${part}`, async () => {
            if (await confirmFirst(part, "copied")) await copyValue(part);
        });

    /** The panel confirmed the person: go on with what they asked. */
    const confirmed = (a: Asking) => {
        setAsking(null);
        void (a.use === "copied" ? run(`copy:${a.part}`, () => copyValue(a.part)) : run(a.part, () => showValue(a.part)));
    };

    return (
        <Modal open={true} scope="pane" onClose={props.onClose} size="md" closeOnBackdropClick={false} panelClass="vault-form">
            <ModalHeader
                title={t("vault.reveal.title", { label: entry.label })}
                description={t("vault.reveal.description", { by: confirmedBy(getPlatform()) })}
            />
            <ModalBody>
                <div class="vault-reveal-parts">
                    <For each={parts}>
                        {(p) => (
                            <PartRow
                                part={p}
                                value={shown[p.name]}
                                revealing={busy() === p.name}
                                copying={busy() === `copy:${p.name}`}
                                onReveal={() => void reveal(p.name)}
                                onHide={() => hide(p.name)}
                                onCopy={() => copy(p.name)}
                            />
                        )}
                    </For>
                </div>
                <Show when={asking()}>
                    {(a) => <AskPanel entry={entry} parts={parts} asking={a()} onConfirmed={() => confirmed(a())} onCancel={() => setAsking(null)} />}
                </Show>
                <Show when={notice()}>
                    <p class="warden-manager-dim" role="status">
                        {notice()}
                    </p>
                </Show>
                <Show when={error()}>
                    <div class="warden-manager-error" role="alert">
                        {error()}
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={props.onClose}>
                    {t("vault.reveal.close")}
                </Button>
            </ModalFooter>
        </Modal>
    );
}
