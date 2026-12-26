// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An entry's earlier values, kept 7 days after they were replaced, and Restore
// (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.4).
// No value is shown: when, by whom, and the last characters, as the list does.

import { createResource, createSignal, For, Show, type JSX } from "solid-js";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button, ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultVersionInfo } from "@/types/rpc/VaultVersionInfo";
import { errorText } from "./vault-action";
import { formatWhen } from "./vault-format";
import { keepCurrent, loadVersions, restoreVersion } from "./vault-store";

/** What a version that isn't a plain earlier value is: a rotation's new value. */
export function stateNote(state: string): string | undefined {
    if (state === "pending") return t("vault.versions.pending");
    if (state === "sent, not confirmed") return t("vault.versions.sent");
    if (state === "rotation interrupted") return t("vault.versions.interrupted");
    if (state.startsWith("rotation failed at step 3")) return t("vault.versions.step3");
    if (state.startsWith("rotation failed at step 2")) return t("vault.versions.step2");
    if (state.startsWith("rotation")) return t("vault.versions.unfinished");
    return undefined;
}

/** The state a version a sync conflict kept starts with (`versions::KEPT_PREFIX`); what follows is why it was kept. */
const KEPT = "kept: ";

/** Why a conflict kept this value ("Changed on maple-laptop at the same time"), or undefined for any other version. */
export function conflictOf(state: string): string | undefined {
    if (!state.startsWith(KEPT)) return undefined;
    const why = state.slice(KEPT.length);
    return why.charAt(0).toUpperCase() + why.slice(1);
}

/** One value a sync conflict kept: the person keeps what the entry has now, or takes this one. */
function ConflictRow(props: { v: VaultVersionInfo; why: string; busy: boolean; onKeepThis: () => Promise<void>; onKeepThat: () => void }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    return (
        <div class="vault-version vault-version--conflict" data-seq={props.v.seq}>
            <span class="warden-manager-mono">{props.v.restorable ? `•••• ${props.v.tail}` : "••••"}</span>
            <span class="warden-manager-dim">{t("vault.versions.conflict", { why: props.why })}</span>
            <span class="vault-version-answers">
                <Button density="compact" disabled={props.busy || asking()} onClick={() => setAsking(true)}>
                    {t("vault.versions.keepThis")}
                </Button>
                <Show when={props.v.restorable}>
                    <Button density="compact" icon="rotate-left" busy={props.busy} disabled={asking()} onClick={props.onKeepThat}>
                        {t("vault.versions.keepThat")}
                    </Button>
                </Show>
            </span>
            <Show when={asking()}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.versions.keepThisTitle")}
                    confirmLabel={t("vault.versions.keepThis")}
                    cancelLabel={t("vault.versions.cancel")}
                    destructive
                    onConfirm={async () => {
                        await props.onKeepThis();
                        setAsking(false);
                    }}
                    onCancel={() => setAsking(false)}
                >
                    <p>{t("vault.versions.keepThisBody")}</p>
                </ConfirmPanel>
            </Show>
        </div>
    );
}

/** One earlier value: when and by whom it was replaced, and Restore (not while its rotation still runs). */
function PlainRow(props: { v: VaultVersionInfo; busy: boolean; onRestore: () => void }): JSX.Element {
    return (
        <div class="vault-version" data-seq={props.v.seq}>
            <span class="warden-manager-mono">{props.v.tail ? `•••• ${props.v.tail}` : "••••"}</span>
            <span class="warden-manager-dim">{t("vault.versions.how", { how: props.v.how, by: props.v.replaced_by, when: formatWhen(props.v.replaced_at) })}</span>
            <Show when={stateNote(props.v.state)}>{(note) => <span class="warden-manager-dim">{note()}</span>}</Show>
            <Show when={props.v.state !== "pending"}>
                <Button density="compact" icon="rotate-left" busy={props.busy} onClick={props.onRestore}>
                    {t("vault.versions.restore")}
                </Button>
            </Show>
        </div>
    );
}

export function VaultVersionsDialog(props: { entry: VaultEntryInfo; onClose: () => void }): JSX.Element {
    const [versions, { refetch }] = createResource(() => props.entry.id, loadVersions);
    const [busy, setBusy] = createSignal<number | null>(null);
    const [error, setError] = createSignal<string | null>(null);

    const settle = async (seq: number, act: (id: string, seq: number) => Promise<unknown>) => {
        setBusy(seq);
        try {
            await act(props.entry.id, seq);
            setError(null);
            await refetch();
        } catch (err) {
            setError(errorText(err));
        } finally {
            setBusy(null);
        }
    };
    const restore = (seq: number) => settle(seq, restoreVersion);
    // Conflicts first: they are what waits for the person.
    const ordered = () => [...(versions() ?? [])].sort((a, b) => Number(conflictOf(b.state) !== undefined) - Number(conflictOf(a.state) !== undefined));
    const conflicts = () => (versions() ?? []).some((v) => conflictOf(v.state) !== undefined);

    return (
        <Modal operatorOnly open={true} scope="pane" onClose={props.onClose} size="md" panelClass="vault-form">
            <ModalHeader
                title={t("vault.versions.title", { label: props.entry.label })}
                description={t("vault.versions.description")}
            />
            <ModalBody>
                <Show when={error()}>
                    <div class="warden-manager-error" role="alert">
                        ⚠ {error()}
                    </div>
                </Show>
                <Show when={conflicts()}>
                    <p class="warden-manager-dim">{t("vault.versions.conflictHelp")}</p>
                </Show>
                <Show when={(versions() ?? []).length > 0} fallback={<div class="warden-section-stub">{versions.loading ? t("vault.versions.loading") : t("vault.versions.none")}</div>}>
                    <div class="vault-versions">
                        <For each={ordered()}>
                            {(v) => (
                                <Show
                                    when={conflictOf(v.state)}
                                    fallback={<PlainRow v={v} busy={busy() === v.seq} onRestore={() => restore(v.seq)} />}
                                >
                                    {(why) => (
                                        <ConflictRow
                                            v={v}
                                            why={why()}
                                            busy={busy() === v.seq}
                                            onKeepThis={() => settle(v.seq, keepCurrent)}
                                            onKeepThat={() => restore(v.seq)}
                                        />
                                    )}
                                </Show>
                            )}
                        </For>
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={props.onClose}>
                    {t("vault.versions.close")}
                </Button>
            </ModalFooter>
        </Modal>
    );
}
