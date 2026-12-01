// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An entry's earlier values, kept 7 days after they were replaced, and Restore
// (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.4).
// No value is shown: when, by whom, and the last characters, as the list does.

import { createResource, createSignal, For, Show, type JSX } from "solid-js";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { errorText } from "./vault-action";
import { formatWhen } from "./vault-format";
import { loadVersions, restoreVersion } from "./vault-store";

/** What a version that isn't a plain earlier value is: a rotation's new value. */
export function stateNote(state: string): string | undefined {
    if (state === "pending") return t("vault.versions.pending");
    if (state === "rotation interrupted") return t("vault.versions.interrupted");
    if (state.startsWith("rotation failed at step 3")) return t("vault.versions.step3");
    if (state.startsWith("rotation failed at step 2")) return t("vault.versions.step2");
    if (state.startsWith("rotation")) return t("vault.versions.unfinished");
    return undefined;
}

export function VaultVersionsDialog(props: { entry: VaultEntryInfo; onClose: () => void }): JSX.Element {
    const [versions, { refetch }] = createResource(() => props.entry.id, loadVersions);
    const [busy, setBusy] = createSignal<number | null>(null);
    const [error, setError] = createSignal<string | null>(null);

    const restore = async (seq: number) => {
        setBusy(seq);
        try {
            await restoreVersion(props.entry.id, seq);
            setError(null);
            await refetch();
        } catch (err) {
            setError(errorText(err));
        } finally {
            setBusy(null);
        }
    };

    return (
        <Modal open={true} scope="pane" onClose={props.onClose} size="md" panelClass="vault-form">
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
                <Show when={(versions() ?? []).length > 0} fallback={<div class="warden-section-stub">{versions.loading ? t("vault.versions.loading") : t("vault.versions.none")}</div>}>
                    <div class="vault-versions">
                        <For each={versions()}>
                            {(v) => (
                                <div class="vault-version" data-seq={v.seq}>
                                    <span class="warden-manager-mono">{v.tail ? `•••• ${v.tail}` : "••••"}</span>
                                    <span class="warden-manager-dim">
                                        {t("vault.versions.how", { how: v.how, by: v.replaced_by, when: formatWhen(v.replaced_at) })}
                                    </span>
                                    <Show when={stateNote(v.state)}>{(note) => <span class="warden-manager-dim">{note()}</span>}</Show>
                                    <Show when={v.state !== "pending"}>
                                        <Button density="compact" icon="rotate-left" busy={busy() === v.seq} onClick={() => restore(v.seq)}>
                                            {t("vault.versions.restore")}
                                        </Button>
                                    </Show>
                                </div>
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
