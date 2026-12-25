// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Make <name> your foreman?" (docs/specs/SPEC_FOREMAN_PANE_2026_12_24.md §4): a panel at the top of one agent's pane,
 * answered once. A foreman is only ever offered, never set by itself. It takes no focus, since nobody asked for it.
 */

import { createMemo, createSignal, Show, type JSX } from "solid-js";

import { readSeatMeta } from "@/app/agent-model/seat-format";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { fullConfigAtom } from "@/app/store/config-signals";
import { createDomainStore } from "@/app/store/domain-store";
import { RpcApi, type AgentDefinition } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getSettingPref, setSettingPref } from "@/app/store/ui-pref";

import { seatErrorText } from "../seat-roster";
import "./ForemanOffer.scss";

/**
 * The agent to offer the role to, if any: the one leader with no lead above it, or, with just two agents and no seat
 * between them, the older one. None while there is a foreman, or with one agent.
 */
export function foremanOfferFor(agents: AgentDefinition[]): string | null {
    const people = agents.filter((a) => a.is_seeded === 0);
    if (people.some((a) => a.seat?.role === "foreman")) return null;
    // A spawned worker (its seat is never stored: `set_at_ms` 0) is not an agent the person made.
    const own = people.filter((a) => a.seat?.set_at_ms !== 0);
    if (own.length < 2) return null;
    const leaders = own.filter((a) => a.seat?.role === "leader" && !a.seat.lead);
    if (leaders.length === 1) return leaders[0].id;
    if (own.length > 2 || own.some((a) => a.seat)) return null;
    return (own[0].created_at <= own[1].created_at ? own[0] : own[1]).id;
}

// One roster for all the panes that may show the offer, not one `listagents` each.
const roster = createDomainStore<AgentDefinition[]>({
    initial: [],
    events: ["AgentsChanged"],
    load: async () => (await RpcApi.ListAgentDefinitionsCommand(TabRpcClient)) ?? [],
});

const answered = () => setSettingPref("agent:foremanoffer", "answered");

function OfferPanel(props: { agent: AgentDefinition }): JSX.Element {
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const make = async () => {
        setBusy(true);
        setError(null);
        try {
            const seat = props.agent.seat;
            await RpcApi.AgentSetSeatCommand(TabRpcClient, {
                agent_id: props.agent.id,
                seat: { role: "foreman", qualifier: seat?.qualifier, area: seat?.area, lane: seat?.lane },
            });
            answered();
        } catch (e) {
            setError(seatErrorText(e));
        } finally {
            setBusy(false);
        }
    };
    const question = () => t("foremanOffer.question", { name: props.agent.name });
    return (
        <section
            class="agent-foreman-offer"
            data-testid="foreman-offer"
            aria-label={question()}
            // Naming the foreman is the person's answer; an agent sets a seat through its own API.
            data-operator-only="An agent sets a seat with Agents set_seat."
        >
            <span class="agent-foreman-offer-question">{question()}</span>
            <span class="agent-foreman-offer-actions">
                <Button tone="accent" busy={busy()} onClick={() => make()}>
                    {t("foremanOffer.make")}
                </Button>
                <Button disabled={busy()} onClick={answered}>
                    {t("foremanOffer.notNow")}
                </Button>
            </span>
            <Show when={error()}>
                <p class="agent-foreman-offer-error" role="alert">
                    {error()}
                </p>
            </Show>
        </section>
    );
}

/** The offer, when the roster says it is this agent's. */
export function ForemanOffer(props: { agentId: string }): JSX.Element {
    roster.follow();
    const who = createMemo(() => {
        const list = roster.data();
        return foremanOfferFor(list) === props.agentId ? list.find((a) => a.id === props.agentId) : undefined;
    });
    return <Show when={who()}>{(agent) => <OfferPanel agent={agent()} />}</Show>;
}

/**
 * The offer in an agent's pane, until it is answered. Only a pane whose agent could be offered it (no seat, or a leader
 * with no lead) reads the roster. Not over another computer's agent.
 */
export function ForemanOfferFor(props: { meta: Record<string, unknown> | undefined; remote?: boolean }): JSX.Element {
    const agentId = () => {
        if (props.remote || fullConfigAtom() == null) return undefined;
        if (getSettingPref("agent:foremanoffer", () => undefined) === "answered") return undefined;
        const seat = readSeatMeta(props.meta);
        if (seat && (seat.role !== "leader" || seat.lead)) return undefined;
        return (props.meta?.["agentId"] as string | undefined) || undefined;
    };
    return <Show when={agentId()}>{(id) => <ForemanOffer agentId={id()} />}</Show>;
}
