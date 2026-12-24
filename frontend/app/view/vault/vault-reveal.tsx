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
import { vaultKind } from "./vault-kinds";
import { AskPanel, askingFrom, useConfirmWay, type Asking } from "./vault-confirm-ask";
import { createRunner } from "./vault-run";
import { beginConfirm, CODE_PART, copyVaultPart, revealVaultCode, revealVaultPart, type ConfirmUse } from "./vault-store";

/** How long a revealed value stays on screen. */
export const REVEAL_SHOWN_MS = 15_000;

/** What confirms the person here, in its own words: the system's prompt, or on Linux the login password or the Vault passphrase. */
function confirmedBy(platform: string, way: string | null): string {
    if (platform === "darwin") return t("vault.reveal.byMac");
    if (platform === "win32") return t("vault.reveal.byWindows");
    if (way === "polkit") return t("vault.reveal.byDesktop");
    return t(way === "password" ? "vault.reveal.byPassword" : "vault.reveal.byPassphrase");
}

/** Whether the Vault is on screen: its pane is in the active tab of a shown window. */
export const VaultShown = createContext<Accessor<boolean>>(() => true);

/** One part of the entry: its label, the value (dots until shown), and Reveal or Hide and Copy. */
function PartRow(props: {
    part: { name: string; label: string };
    /** A short line after the value (a code's seconds left). */
    note?: string;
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
            <Show when={props.note}>
                <span class="warden-manager-dim" role="timer">
                    {props.note}
                </span>
            </Show>
            <span class="vault-reveal-actions">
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
            </span>
        </div>
    );
}

/** The seconds a code is shown for at most, and the least left in its step worth showing it for. */
const CODE_MIN_LEFT_MS = 1_000;

/** Whether a login holds a one-time code key, which Show code makes codes from. */
export const hasCodeKey = (entry: VaultEntryInfo): boolean => entry.kind === "login" && entry.parts_set.includes("totp");

/** The parts a Reveal panel lists: those with a value, and for a login with a code key also "the code it makes now", shown and
 *  copied like a part but never the key itself. */
function revealParts(entry: VaultEntryInfo): { name: string; label: string }[] {
    const held = (vaultKind(entry.kind)?.parts ?? []).filter((p) => entry.parts_set.includes(p.name));
    return hasCodeKey(entry) ? [...held, { name: CODE_PART, label: t("vault.reveal.code") }] : held;
}

/** How long a code is shown: its step's end, at most the usual time. */
const codeShownMs = (left: number | null): number => Math.max(CODE_MIN_LEFT_MS, Math.min(REVEAL_SHOWN_MS, (left ?? REVEAL_SHOWN_MS / 1000) * 1000));

/** The seconds a shown code has left, counted down once a second until it is stopped. */
function createCodeCountdown() {
    const [left, setLeft] = createSignal<number | null>(null);
    let tick: ReturnType<typeof setInterval> | undefined;
    const stop = () => {
        clearInterval(tick);
        setLeft(null);
    };
    const start = (ms: number) => {
        const until = Date.now() + ms;
        clearInterval(tick);
        setLeft(Math.ceil(ms / 1000));
        tick = setInterval(() => setLeft(Math.max(0, Math.ceil((until - Date.now()) / 1000))), 1000);
    };
    return { left, start, stop };
}

export function VaultRevealDialog(props: { entry: VaultEntryInfo; onClose: () => void }): JSX.Element {
    const entry = props.entry;
    const parts = revealParts(entry);
    const countdown = createCodeCountdown();
    const [shown, setShown] = createStore<Record<string, string>>({});
    const { busy, error, notice, setNotice, run } = createRunner();
    const confirmWay = useConfirmWay();
    const timers = new Map<string, ReturnType<typeof setTimeout>>();
    const [asking, setAsking] = createSignal<Asking | null>(null);

    const hide = (part: string) => {
        clearTimeout(timers.get(part));
        timers.delete(part);
        setShown(part, "");
        if (part === CODE_PART) countdown.stop();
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

    const showValue = async (part: string) => {
        const before = closed;
        if (part === CODE_PART) {
            const { value, left } = await revealVaultCode(entry.id, entry.label);
            if (closed !== before) return;
            setShown(part, value);
            // A code stops being shown when its step ends, even before the usual 15 seconds.
            const ms = codeShownMs(left);
            countdown.start(ms);
            timers.set(part, setTimeout(() => hide(part), ms));
            return;
        }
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
        setAsking(askingFrom(part, use, begun));
        return false;
    };

    /** The login password is paused or the system gave no answer: ask the Vault passphrase for the same use. */
    const usePassphrase = (a: Asking) =>
        run(a.part, async () => {
            setAsking(askingFrom(a.part, a.use, await beginConfirm(entry.id, a.part, a.use, entry.label, "passphrase")));
        });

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
        <Modal operatorOnly open={true} scope="pane" onClose={props.onClose} size="md" closeOnBackdropClick={false} panelClass="vault-form">
            <ModalHeader
                title={t("vault.reveal.title", { label: entry.label })}
                description={t("vault.reveal.description", { by: confirmedBy(getPlatform(), confirmWay()) })}
            />
            <ModalBody>
                <div class="vault-reveal-parts">
                    <For each={parts}>
                        {(p) => (
                            <PartRow
                                part={p}
                                note={p.name === CODE_PART && shown[p.name] ? t("vault.reveal.codeLeft", { secs: countdown.left() ?? 0 }) : undefined}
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
                <Show when={asking()} keyed>
                    {(a) => <AskPanel entry={entry} parts={parts} asking={a} onConfirmed={() => confirmed(a)} onCancel={() => setAsking(null)} onSwitch={() => void usePassphrase(a)} />}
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
