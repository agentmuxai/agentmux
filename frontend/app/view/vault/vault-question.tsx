// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which computer leaves a shared Vault, when the computers disagree about which of them are in it: asked on each of them, of its
 * own person, with no answer chosen for them. Afterwards, who has not answered yet and who answered otherwise.
 */

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { QuestionChoice } from "@/types/rpc/QuestionChoice";
import type { QuestionComputer } from "@/types/rpc/QuestionComputer";
import type { QuestionLine } from "@/types/rpc/QuestionLine";
import type { VaultInfo } from "@/types/rpc/VaultInfo";
import type { VaultSharing } from "@/types/rpc/VaultSharing";
import { createAsyncAction } from "./vault-action";
import { formatWhen } from "./vault-format";
import { answerQuestion } from "./vault-store";

/** What a choice's button says: who leaves. */
function choiceLabel(choice: QuestionChoice): string {
    if (choice.names.length > 1) return t("vault.question.leaveAll", { machines: choice.names.join(", ") });
    return t("vault.question.leave", { machine: choice.names[0] });
}

function computerLine(c: QuestionComputer): string {
    const machine = c.here ? t("vault.question.thisComputer", { machine: c.name }) : c.name;
    const by = c.by.join(", ");
    return c.heard_at ? t("vault.question.removedByHeard", { machine, by, when: formatWhen(c.heard_at) }) : t("vault.question.removedBy", { machine, by });
}

function Ask(props: { vault: VaultInfo; role: string; question: QuestionLine }): JSX.Element {
    // The choice being confirmed, by who leaves: the list is read again while the person reads.
    const [picked, setPicked] = createSignal<string | null>(null);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const asking = () => props.question.choices.find((c) => c.out.join() === picked());
    const answer = async (choice: QuestionChoice) => {
        await run(async () => {
            await answerQuestion(props.vault.id, props.question.asked, choice.out);
            setPicked(null);
        });
    };
    return (
        <div class="vault-question" data-operator-only="" data-operator-item="">
            <p class="vault-sync-line">{t("vault.question.title", { name: props.vault.name })}</p>
            <p class="vault-sync-line warden-manager-dim">{t("vault.question.body")}</p>
            <For each={props.question.computers}>{(c) => <p class="vault-sync-line warden-manager-dim">{computerLine(c)}</p>}</For>
            <p class="vault-sync-line">{t("vault.question.keeps")}</p>
            <div class="vault-machine-row">
                <For each={props.question.choices}>
                    {(choice) => (
                        <Button density="compact" disabled={busy() || asking() !== undefined} onClick={() => setPicked(choice.out.join())}>
                            {choiceLabel(choice)}
                        </Button>
                    )}
                </For>
            </div>
            <p class="vault-sync-line warden-manager-dim">{props.role === "replica" ? t("vault.question.outByStopping") : t("vault.question.outByTurningOff")}</p>
            <Show when={asking()}>
                {(choice) => (
                    <ConfirmPanel
                        operatorOnly
                        title={t("vault.question.confirmTitle", { machines: choice().names.join(", "), name: props.vault.name })}
                        confirmLabel={t("vault.sharing.removeConfirm")}
                        cancelLabel={t("vault.sharing.cancel")}
                        destructive
                        onConfirm={() => answer(choice())}
                        onCancel={() => setPicked(null)}
                    >
                        <p>{t("vault.question.keeps")}</p>
                    </ConfirmPanel>
                )}
            </Show>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </div>
    );
}

export function VaultQuestion(props: { vault: VaultInfo; sharing: VaultSharing }): JSX.Element {
    return (
        <>
            <Show when={props.sharing.question}>{(question) => <Ask vault={props.vault} role={props.sharing.role} question={question()} />}</Show>
            <Show when={props.sharing.answered}>
                {(answered) => (
                    <>
                        <Show when={answered().may_ask}>
                            {(other) => (
                                <p class="vault-sync-line">
                                    {other().maker ? t("vault.question.mayAskMaker", { machine: other().machine }) : t("vault.question.mayAsk", { machine: other().machine })}
                                </p>
                            )}
                        </Show>
                        <Show when={answered().waiting.length > 0}>
                            <p class="vault-sync-line warden-manager-dim">{t("vault.question.waiting", { machines: answered().waiting.join(", ") })}</p>
                        </Show>
                        <For each={answered().differing}>
                            {(d) => (
                                <p class="vault-sync-line">
                                    {d.left_here
                                        ? t("vault.question.differingHere", { machine: d.machine, name: props.vault.name })
                                        : t("vault.question.differing", { machine: d.machine })}
                                </p>
                            )}
                        </For>
                    </>
                )}
            </Show>
        </>
    );
}
