// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Seat panel's state: the agent as listed, the form (kept by the list across a rebuild), the options the role
 * and lead pickers offer, and the save and clear calls.
 */

import { t } from "@/app/i18n/i18n";
import { createEffect, createMemo, createSignal } from "solid-js";

import type { SelectOption } from "@/app/element/ui";
import { RpcApi, type AgentDefinition } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AgentSeat } from "@/types/rpc/AgentSeat";
import { SEAT_ROLES, type SeatRole } from "../../../agent-model/seat-format";
import { sortByLastUsed } from "../agent-recency";
import { useAgentList } from "../use-agent-list";
import { seatErrorText } from "../seat-roster";

/** Shown when srv refuses a channel-local agent (§2): it has no shared definition to hold a seat. */
export const noSharedDefinitionNote = (): string =>
    t("agentSeatPanel.noSharedDefinition");


/**
 * What the seat form holds. A panel that gets its own from the list keeps its edits when the list rebuilds it
 * (a resize that moves the panel to another row remounts it); one that is given none makes its own.
 */
export const createSeatForm = () => {
    const [role, setRole] = createSignal<SeatRole | "">("");
    const [qualifier, setQualifier] = createSignal("");
    const [lead, setLead] = createSignal("");
    // The further leads, one picker each ("" is a row not yet chosen).
    const [alsoLeads, setAlsoLeads] = createSignal<string[]>([]);
    const [area, setArea] = createSignal("");
    const [steward, setSteward] = createSignal(false);
    const [busy, setBusy] = createSignal<"save" | "clear" | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [saved, setSaved] = createSignal<string | null>(null);
    // The seat the fields were last filled from, so a rebuilt panel does not fill over the edits.
    let filledFrom: string | undefined;
    return {
        role,
        setRole,
        qualifier,
        setQualifier,
        lead,
        setLead,
        alsoLeads,
        setAlsoLeads,
        area,
        setArea,
        steward,
        setSteward,
        busy,
        setBusy,
        error,
        setError,
        saved,
        setSaved,
        filledFrom: () => filledFrom,
        setFilledFrom: (key: string) => {
            filledFrom = key;
        },
    };
};
export type SeatForm = ReturnType<typeof createSeatForm>;

/** The further leads' rows: what each picker offers, and the edits of the list (a row is `""` until an agent is chosen). */
function createAlsoLeads(form: SeatForm, agentId: string, people: () => AgentDefinition[]) {
    const { lead, alsoLeads, setAlsoLeads } = form;
    /** The picker for the further lead in row `index`: the other agents, not itself, the primary lead or a row above or below. */
    const alsoOptions = (index: number): SelectOption[] => {
        const mine = alsoLeads()[index] ?? "";
        const taken = new Set([agentId, lead(), ...alsoLeads().filter((_, i) => i !== index)]);
        const options = sortByLastUsed(
            people().filter((a) => !taken.has(a.id)),
            (a) => a.name
        ).map((a) => ({ value: a.id, label: a.name }));
        if (mine && !options.some((o) => o.value === mine)) {
            // Not an agent of this machine: one on another machine is named as it was set ("Name@host").
            options.unshift({ value: mine, label: mine.includes("@") ? mine : t("agentSeatPanel.leadElsewhere") });
        }
        return [{ value: "", label: t("seatPanel.alsoChoose") }, ...options];
    };
    const setAlsoLead = (index: number, id: string) => setAlsoLeads(alsoLeads().map((v, i) => (i === index ? id : v)));
    const addAlsoLead = () => setAlsoLeads([...alsoLeads(), ""]);
    const removeAlsoLead = (index: number) => setAlsoLeads(alsoLeads().filter((_, i) => i !== index));
    return { alsoOptions, setAlsoLead, addAlsoLead, removeAlsoLead };
}

export interface AgentSeatPanelProps {
    agentId: string;
    agentName: string;
    /** Given when hosted in a modal (My Agents' "Seat…"): shows a Close button. */
    onClose?: () => void;
    /** The list's copy of the form, so a rebuild of the panel keeps the edits. */
    form?: SeatForm;
}

export type AgentSeatState = ReturnType<typeof createAgentSeat>;

export function createAgentSeat(props: AgentSeatPanelProps) {
    const [agents, loadError] = useAgentList();
    const self = createMemo(() => agents()?.find((a) => a.id === props.agentId));
    /** Agents only, not templates: what a lead or a roster line can name. */
    const people = createMemo(() => (agents() ?? []).filter((a) => a.is_seeded === 0));
    const seat = createMemo<AgentSeat | undefined>(() => self()?.seat);

    const form = props.form ?? createSeatForm();
    const { role, setRole, qualifier, setQualifier, lead, setLead, alsoLeads, setAlsoLeads, area, setArea } = form;
    const { steward, setSteward, setBusy, setError, setSaved, filledFrom, setFilledFrom } = form;
    const [importing, setImporting] = createSignal(false);

    // Fill the form from the seat as listed, and again whenever that seat
    // changes (a save, a clear, a roster import, another window).
    createEffect(() => {
        if (agents() === undefined) return;
        const s = seat();
        const held = self()?.steward === true;
        const key = JSON.stringify([s ?? null, held]);
        if (key === filledFrom()) return;
        setFilledFrom(key);
        setRole(s?.role ?? "");
        setQualifier(s?.qualifier ?? "");
        setLead(s?.lead ?? "");
        setAlsoLeads(s?.also_leads ?? []);
        setArea(s?.area ?? "");
        setSteward(held);
    });

    const roleOptions = (): SelectOption[] => [
        { value: "", label: t("agentSeatPanel.chooseRole"), disabled: true },
        ...SEAT_ROLES.map((r) => ({ value: r.value, label: r.label })),
    ];
    const leadOptions = createMemo((): SelectOption[] => {
        const options = sortByLastUsed(
            people().filter((a) => a.id !== props.agentId),
            (a) => a.name
        ).map((a) => ({ value: a.id, label: a.name }));
        const current = lead();
        if (current && !options.some((o) => o.value === current)) {
            options.unshift({ value: current, label: t("agentSeatPanel.leadElsewhere") });
        }
        return [{ value: "", label: t("agentSeatPanel.operator") }, ...options];
    });

    const also = createAlsoLeads(form, props.agentId, people);

    /** The agent that is the foreman now, when this form would name another: saving then moves the role. */
    const foremanNow = createMemo(() =>
        role() === "foreman" && seat()?.role !== "foreman"
            ? people().find((a) => a.id !== props.agentId && a.seat?.role === "foreman")
            : undefined
    );
    const keepForeman = () => setRole(seat()?.role ?? "");

    const run = async (kind: "save" | "clear"): Promise<void> => {
        setError(null);
        setSaved(null);
        setBusy(kind);
        try {
            const r = role();
            // The list goes only when it changed: absent leaves it as it is, so an edit of another field never touches it.
            const also = alsoLeads().filter((id) => id !== "" && id !== lead());
            const alsoChanged = JSON.stringify(also) !== JSON.stringify(seat()?.also_leads ?? []);
            // The duty too: an edit of another field must not give it or take it.
            const stewardChanged = steward() !== (self()?.steward === true);
            const input =
                kind === "clear" || r === ""
                    ? null
                    : {
                          role: r,
                          qualifier: qualifier().trim(),
                          lead: lead(),
                          area: area().trim(),
                          ...(alsoChanged ? { also_leads: also } : {}),
                          ...(stewardChanged ? { steward: steward() } : {}),
                      };
            const move = input !== null && foremanNow() !== undefined;
            await RpcApi.AgentSetSeatCommand(TabRpcClient, { agent_id: props.agentId, seat: input, ...(move ? { move_foreman: true } : {}) });
            setSaved(kind === "save" ? t("agentSeatPanel.saved") : t("agentSeatPanel.cleared"));
        } catch (e) {
            const text = seatErrorText(e);
            setError(/no shared definition/.test(text) ? noSharedDefinitionNote() : text);
        } finally {
            setBusy(null);
        }
    };

    return {
        agents,
        loadError,
        self,
        people,
        seat,
        form,
        importing,
        setImporting,
        roleOptions,
        leadOptions,
        foremanNow,
        keepForeman,
        ...also,
        run,
    };
}
