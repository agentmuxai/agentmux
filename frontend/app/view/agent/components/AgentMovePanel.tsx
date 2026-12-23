// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentMovePanel: the "Move to computer…" view of My Agents' row panel (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md
 * §6). Two cases of one panel. An agent that is here: the computers on the LAN to choose from, and one button that asks the person at
 * that computer to allow it (the call waits for their answer, then carries the agent). An agent that was handed over or moved: where it
 * went, and the button that brings it back, which for an agent that may be running elsewhere says so in the button.
 * The calls are the window's own (`agent.move-to-computer`, `agent.bring-back`): the person names the agent, srv acts through its leader.
 */

import { createSignal, For, Match, onCleanup, Show, Switch, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { lanInstancesAtom, pushNotification } from "@/app/store/global";
import { getHostName } from "@/app/store/misc-utils";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { HandoverSummary } from "@/types/rpc/HandoverSummary";
import { bringBackKind, broughtBackLine, computerChoices, MOVE_TIMEOUT_MS, movedLine, type ComputerChoice } from "./my-agents-move";
import { watchMove } from "./my-agents-move-watch";
import "./AgentPrimitiveModal.scss";

const BRING_BACK_TIMEOUT_MS = 2 * 60 * 1000;

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

function tell(title: string, message: string, type: "error" | "info", agent: string): void {
    pushNotification({
        icon: type === "error" ? "fa-triangle-exclamation" : "fa-circle-check",
        title,
        message,
        timestamp: new Date().toISOString(),
        type,
        expiration: Date.now() + 10_000,
        // A move the person asked for says nothing they did not just see; a failure is kept.
        history: type === "error",
        debug: { agentName: agent, code: "agent-move", detail: { message } },
    });
}

/** The panel's state: which computer is chosen, whether a call is out, and what it came to. */
function createMove(props: AgentMovePanelProps) {
    const [chosen, setChosen] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [done, setDone] = createSignal<string | null>(null);
    // Where a move that is out stands.
    const [stands, setStands] = createSignal("");
    // Only a refused plain Bring back offers to force it: the error of the move that stopped does not.
    const [backRefused, setBackRefused] = createSignal(false);
    let unwatch = (): void => {};
    onCleanup(() => unwatch());

    const choices = (): ComputerChoice[] => computerChoices(lanInstancesAtom(), getHostName());
    const choice = (): ComputerChoice | undefined => choices().find((c) => c.host === chosen());

    const run = async (call: () => Promise<string>, failed: string): Promise<void> => {
        setBusy(true);
        setError(null);
        setDone(null);
        try {
            const line = await call();
            setDone(line);
            tell(props.agentName, line, "info", props.agentName);
        } catch (e) {
            setError(errorText(e));
            tell(failed, errorText(e), "error", props.agentName);
        } finally {
            setBusy(false);
        }
    };
    const carry = (host: string, label: string, resume: boolean): Promise<void> => {
        unwatch = watchMove(props.agentId, props.agentName, label, setStands);
        return run(async () => {
            const asked = { agent: props.agentId, host, ...(resume ? { resume: true } : {}) };
            const r = await RpcApi.AgentMoveToComputerCommand(TabRpcClient, asked, { timeout: MOVE_TIMEOUT_MS }).finally(unwatch);
            return movedLine(r.answer, label);
        }, t("agentMove.failed", { name: props.agentName }));
    };
    const move = (): Promise<void> => {
        const to = choice();
        return to ? carry(to.host, to.label, false) : Promise.resolve();
    };
    const resume = (computer: string): Promise<void> => carry(computer, computer, true);
    const bringBack = (force: boolean): Promise<void> => {
        setStands("");
        return run(async () => {
            try {
                const r = await RpcApi.AgentBringBackCommand(TabRpcClient, { agent: props.agentId, force }, { timeout: BRING_BACK_TIMEOUT_MS });
                return broughtBackLine(r.answer);
            } catch (e) {
                if (!force) setBackRefused(true);
                throw e;
            }
        }, t("agentMove.bringBackFailed", { name: props.agentName }));
    };
    return { chosen, setChosen, choices, choice, busy, error, done, stands, move, resume, bringBack, backRefused };
}
type Move = ReturnType<typeof createMove>;

/** The computers to choose from, and what the choice does. */
function ChooseComputer(props: { m: Move; agentName: string }): JSX.Element {
    const { m } = props;
    return (
        <>
            <p class="agent-primitive-modal-global-note">{t("agentMove.intro", { name: props.agentName })}</p>
            <Show
                when={m.choices().length > 0}
                fallback={
                    <p class="agent-primitive-modal-global-note" data-testid="agent-move-none">
                        {t("agentMove.noComputers")}
                    </p>
                }
            >
                <div class="agent-row-panel-actions" role="group" aria-label={t("agentMove.computers")} data-testid="agent-move-computers">
                    <For each={m.choices()}>
                        {(c) => (
                            <Button
                                icon="desktop"
                                tone={m.chosen() === c.host ? "accent" : undefined}
                                aria-pressed={m.chosen() === c.host}
                                title={c.os || undefined}
                                disabled={m.busy()}
                                data-testid="agent-move-computer"
                                onClick={() => m.setChosen(c.host)}
                            >
                                {c.label}
                            </Button>
                        )}
                    </For>
                </div>
            </Show>
            <Show when={m.choice()}>
                {(c) => (
                    <p class="agent-primitive-modal-global-note" data-testid="agent-move-consent-note">
                        {t("agentMove.asks", { computer: c().label })}
                    </p>
                )}
            </Show>
        </>
    );
}

/** The computer a stopped move can be resumed to: a hand-over to a computer, not to a file, and not one that arrived. */
function resumeTo(handover: HandoverSummary | null | undefined): string {
    if (!handover || bringBackKind(handover.state) !== "handed_over") return "";
    const to = handover.to.trim();
    return to === "a file" ? "" : to;
}

/** What a handed-over or moved agent is, and the way back. */
function BringBack(props: { m: Move; agentName: string; handover: HandoverSummary }): JSX.Element {
    const { m } = props;
    const kind = () => bringBackKind(props.handover.state);
    const computer = () => props.handover.to.trim() || t("agentCard.anotherComputer");
    return (
        <>
            <p class="agent-primitive-modal-global-note" data-testid="agent-move-bring-back-note">
                {kind() === "moved"
                    ? t("agentMove.movedNote", { name: props.agentName, computer: computer() })
                    : t("agentMove.handedOverNote", { name: props.agentName })}
            </p>
            <Show when={kind() === "moved"}>
                <p class="agent-primitive-modal-global-note">{t("agentMove.forceNote", { computer: computer() })}</p>
            </Show>
            <Show when={resumeTo(props.handover)}>
                {(to) => <p class="agent-primitive-modal-global-note">{t("agentMove.resumeNote", { computer: to() })}</p>}
            </Show>
            <Show when={kind() === "handed_over" && m.backRefused()}>
                <p class="agent-primitive-modal-global-note" data-testid="agent-move-force-note">
                    {t("agentMove.forceNoteHandedOver")}
                </p>
            </Show>
        </>
    );
}

interface AgentMovePanelProps {
    agentId: string;
    agentName: string;
    /** The agent's hand-over mark, when it has one: the panel then brings it back instead of moving it. */
    handover?: HandoverSummary | null;
    /** Closes the panel. Absent where the panel is the pane's own content (a moved agent's pane), which has nothing to close. */
    onClose?: () => void;
}

export const AgentMovePanel = (props: AgentMovePanelProps): JSX.Element => {
    const m = createMove(props);
    return (
        <div class="agent-primitive-modal-detail agent-move-panel" data-testid="agent-move-panel" data-operator-only="">
            <div class="agent-primitive-modal-readonly">
                <Show when={!m.done()}>
                    <Show
                        when={props.handover}
                        fallback={<ChooseComputer m={m} agentName={props.agentName} />}
                    >
                        {(h) => <BringBack m={m} agentName={props.agentName} handover={h()} />}
                    </Show>
                </Show>
                <Show when={m.busy()}>
                    <p class="agent-primitive-modal-global-note" role="status" data-testid="agent-move-busy">
                        {m.stands() || t("agentMove.bringingBack")}
                    </p>
                </Show>
                <Show when={m.error()}>
                    <div class="agent-primitive-modal-error" role="alert" data-testid="agent-move-error">
                        {m.error()}
                    </div>
                </Show>
                <Show when={m.done()}>
                    <p class="agent-primitive-modal-global-note" role="status" data-testid="agent-move-done">
                        {m.done()}
                    </p>
                </Show>
                <div class="agent-primitive-modal-actions">
                    <Show when={props.onClose}>
                        {(close) => (
                            <Button disabled={m.busy()} onClick={close()} data-testid="agent-move-close">
                                {t("agentMove.close")}
                            </Button>
                        )}
                    </Show>
                    <Show when={!m.done()}>
                        <Switch>
                            <Match when={props.handover?.state === "moved"}>
                                <Button
                                    tone="danger"
                                    icon="rotate-left"
                                    busy={m.busy()}
                                    disabled={m.busy()}
                                    data-testid="agent-move-bring-back-force"
                                    onClick={() => m.bringBack(true)}
                                >
                                    {t("agentMove.bringBackAnyway")}
                                </Button>
                            </Match>
                            <Match when={props.handover}>
                                <Show when={m.backRefused()}>
                                    <Button
                                        tone="danger"
                                        icon="rotate-left"
                                        busy={m.busy()}
                                        disabled={m.busy()}
                                        data-testid="agent-move-bring-back-force"
                                        onClick={() => m.bringBack(true)}
                                    >
                                        {t("agentMove.bringBackAnyway")}
                                    </Button>
                                </Show>
                                <Button
                                    tone={resumeTo(props.handover) ? undefined : "accent"}
                                    icon="rotate-left"
                                    busy={m.busy()}
                                    disabled={m.busy()}
                                    data-testid="agent-move-bring-back"
                                    onClick={() => m.bringBack(false)}
                                >
                                    {t("agentMove.bringBack")}
                                </Button>
                                <Show when={resumeTo(props.handover)}>
                                    {(to) => (
                                        <Button
                                            tone="accent"
                                            icon="arrow-right-arrow-left"
                                            busy={m.busy()}
                                            disabled={m.busy()}
                                            data-testid="agent-move-resume"
                                            onClick={() => m.resume(to())}
                                        >
                                            {t("agentMove.resume")}
                                        </Button>
                                    )}
                                </Show>
                            </Match>
                            <Match when={true}>
                                <Button
                                    tone="accent"
                                    icon="arrow-right-arrow-left"
                                    busy={m.busy()}
                                    disabled={m.busy() || !m.choice()}
                                    data-testid="agent-move-ask"
                                    onClick={() => m.move()}
                                >
                                    {m.choice() ? t("agentMove.ask", { computer: m.choice()!.label }) : t("agentMove.chooseFirst")}
                                </Button>
                            </Match>
                        </Switch>
                    </Show>
                </div>
            </div>
        </div>
    );
};

AgentMovePanel.displayName = "AgentMovePanel";
