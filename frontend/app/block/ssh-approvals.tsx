// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An SSH question, drawn in the pane that asked: an agent's access to a host, ssh's own prompt (password, passphrase,
 * new host key, notice) for an agent's ssh or a durable pane's, or a confirmation of the host's
 * (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §6).
 *
 * The host keeps each question and takes the answer (`ssh_approval`); a window only draws it. The panel is
 * operator-only and agent-hidden, so an agent's UI query, click, keys and captures leave it alone. The message is
 * plain text. A pane is never covered whole, and nothing is answered by an Enter meant for something else: only a
 * typed secret is sent by Enter.
 */

import { createRoot, createSignal, For, onMount, Show, type JSX } from "solid-js";

import { ConfirmPanel, Switch, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { parseSshApprovalMeta, sshApprovalAnswer, type SshApprovalMeta } from "@/app/view/ssh-approval/SshApprovalWindow";
import { getApi } from "@/util/app-api";
import { focusOnOpen } from "@/util/focusutil";

import "./ssh-approvals.scss";

type Ask = SshApprovalMeta & { blockId: string };

const store = createRoot(() => {
    const [asks, setAsks] = createSignal<Ask[]>([]);
    return { asks, setAsks };
});

function readAsk(value: unknown): Ask | null {
    if (!value || typeof value !== "object") return null;
    const blockId = (value as { block_id?: unknown }).block_id;
    const meta = parseSshApprovalMeta(JSON.stringify(value));
    return meta && typeof blockId === "string" && blockId ? { ...meta, blockId } : null;
}

function add(raw: unknown): void {
    const ask = readAsk(raw);
    if (!ask) return;
    store.setAsks((cur) => (cur.some((a) => a.approvalId === ask.approvalId) ? cur : [...cur, ask]));
}

function drop(approvalId: unknown): void {
    store.setAsks((cur) => cur.filter((a) => a.approvalId !== approvalId));
}

let started = false;

/** Follows the host's questions, once per window; a window that loads while one waits asks for it. */
function start(): void {
    if (started) return;
    const api = getApi();
    if (!api?.approvals?.pendingSsh) return;
    started = true;
    void api.listen("ssh-approval-ask", add).catch(() => {});
    void api.listen("ssh-approval-clear", (payload) => drop((payload as { approval_id?: unknown } | null)?.approval_id)).catch(() => {});
    void api.approvals
        .pendingSsh()
        .then((rows) => {
            if (Array.isArray(rows)) for (const row of rows) add(row);
        })
        .catch(() => {});
}

function SshAsk(props: { ask: Ask }): JSX.Element {
    const q = props.ask;
    const [checked, setChecked] = createSignal(false);
    const [failed, setFailed] = createSignal("");
    // Where the person was typing before this appeared. A terminal's own hidden textarea doesn't count: a pane's ssh
    // asking for its password is the answer that terminal waits for.
    const before = document.activeElement as HTMLElement | null;
    const typing =
        !!before && (before instanceof HTMLInputElement || before instanceof HTMLTextAreaElement || before.isContentEditable) && !before.classList.contains("xterm-helper-textarea");
    let input: HTMLInputElement | undefined;

    const answer = async (approve: boolean) => {
        const { text, checkbox } = sshApprovalAnswer(q.kind, approve, input?.value ?? "", checked());
        if (input) input.value = "";
        try {
            await getApi().approvals.decideSsh(q.approvalId, approve, text, checkbox);
            drop(q.approvalId);
        } catch (e) {
            // The question stays: the host still waits, and the person can answer again.
            setFailed(e instanceof Error ? e.message : String(e));
        }
    };

    // A line being typed keeps the caret (the panel has just taken focus): a password box must not appear under the
    // hands. Otherwise the secret's box takes it.
    onMount(() => {
        const target = typing ? before : input;
        if (target) focusOnOpen(target);
    });

    const boxId = `ssh-approval-box-${q.approvalId}`;
    return (
        <ConfirmPanel
            class="ssh-approval-panel"
            title={q.title}
            confirmLabel={q.okLabel}
            cancelLabel={q.cancelLabel}
            destructive={q.destructive}
            onConfirm={() => answer(true)}
            onCancel={() => void answer(false)}
        >
            <p class="ssh-approval-panel__message">{q.message}</p>
            <Show when={q.kind === "secret" || q.kind === "yesno"}>
                <p class="ssh-approval-panel__note">{t("sshApproval.relayNote")}</p>
            </Show>
            <Show when={q.kind === "secret"}>
                <TextInput
                    ref={input}
                    type="password"
                    autocomplete="off"
                    spellcheck={false}
                    maxLength={1024}
                    aria-label={q.title}
                    detached
                    onKeyDown={(e) => {
                        if (e.key === "Enter") {
                            e.preventDefault();
                            void answer(true);
                        }
                    }}
                />
            </Show>
            <Show when={q.checkbox}>
                <div class="ssh-approval-panel__box">
                    <Switch id={boxId} checked={checked()} onChange={setChecked} density="compact" />
                    <label for={boxId}>{q.checkbox}</label>
                </div>
            </Show>
            <Show when={failed()}>
                <p role="alert">{failed()}</p>
            </Show>
        </ConfirmPanel>
    );
}

/** The SSH questions of pane `blockId`, at its top. Nothing, until one is open. */
export function SshApprovalPanels(props: { blockId: string }): JSX.Element {
    start();
    const mine = () => store.asks().filter((a) => a.blockId === props.blockId);
    return (
        <Show when={mine().length > 0}>
            <div class="ssh-approvals" data-operator-only="" data-agent-hidden="ssh-approval">
                <For each={mine()}>{(ask) => <SshAsk ask={ask} />}</For>
            </div>
        </Show>
    );
}

/** Tests only. */
export function __resetSshApprovals(): void {
    started = false;
    store.setAsks([]);
}
