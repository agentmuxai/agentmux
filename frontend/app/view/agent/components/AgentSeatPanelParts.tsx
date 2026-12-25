// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Seat panel's views, over a state from AgentSeatPanelState.ts: the notes, the form and the roster import. */

import { Index, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel, Field, Select, Switch, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { MAX_ALSO_LEADS, MAX_AREA_CHARS, MAX_QUALIFIER_CHARS, type SeatRole } from "../../../agent-model/seat-format";
import type { AgentSeatState } from "./AgentSeatPanelState";
import { SeatRosterImport } from "./SeatRosterImport";

export function SeatIntro(props: { s: AgentSeatState; agentName: string }): JSX.Element {
    const s = props.s;
    return (
        <>
            <p class="agent-primitive-modal-global-note">
                {t("seatPanel.intro", { name: props.agentName })}
            </p>
            <Show when={s.loadError()}>
                <div class="agent-primitive-modal-error">{s.loadError()}</div>
            </Show>
            <Show when={s.agents() !== undefined && !s.self()}>
                <p class="agent-primitive-modal-global-note">{t("seatPanel.noAgent")}</p>
            </Show>
        </>
    );
}

function SeatFields(props: { s: AgentSeatState }): JSX.Element {
    const s = props.s;
    const f = s.form;
    return (
        <div class="agent-seat-panel-form">
            <Field label={t("seatPanel.role")} layout="stacked">
                <Select options={s.roleOptions()} value={f.role()} onChange={(v) => f.setRole(v as SeatRole)} />
            </Field>
            <Field label={t("seatPanel.qualifier")} layout="stacked" hint={t("seatPanel.qualifierHint")}>
                <TextInput
                    value={f.qualifier()}
                    maxLength={MAX_QUALIFIER_CHARS}
                    placeholder={t("seatPanel.qualifierPlaceholder")}
                    onInput={(e) => f.setQualifier(e.currentTarget.value)}
                />
            </Field>
            <Field label={t("seatPanel.reportsTo")} layout="stacked">
                <Select options={s.leadOptions()} value={f.lead()} onChange={f.setLead} />
            </Field>
            <Field label={t("seatPanel.alsoReportsTo")} layout="stacked" hint={t("seatPanel.alsoReportsToHint")}>
                <div class="agent-seat-also" data-testid="agent-seat-also">
                    <Index each={f.alsoLeads()}>
                        {(id, index) => (
                            <div class="agent-seat-also__row">
                                <Select options={s.alsoOptions(index)} value={id()} onChange={(v) => s.setAlsoLead(index, v)} />
                                <Button onClick={() => s.removeAlsoLead(index)}>{t("seatPanel.alsoRemove")}</Button>
                            </div>
                        )}
                    </Index>
                    <Show when={f.alsoLeads().length < MAX_ALSO_LEADS}>
                        <Button onClick={s.addAlsoLead}>{t("seatPanel.alsoAdd")}</Button>
                    </Show>
                </div>
            </Field>
            <Field label={t("seatPanel.area")} layout="stacked" hint={t("seatPanel.areaHint")}>
                <TextInput
                    value={f.area()}
                    maxLength={MAX_AREA_CHARS}
                    placeholder={t("seatPanel.areaPlaceholder")}
                    onInput={(e) => f.setArea(e.currentTarget.value)}
                />
            </Field>
            <Field
                label={t("seatPanel.steward")}
                description={t("seatPanel.stewardAbout")}
                hint={f.steward() ? t("seatPanel.stewardOn") : undefined}
                layout="compact"
            >
                <Switch checked={f.steward()} onChange={f.setSteward} />
            </Field>
        </div>
    );
}

function SeatActions(props: { s: AgentSeatState }): JSX.Element {
    const s = props.s;
    const f = s.form;
    return (
        <div class="agent-primitive-modal-actions">
            <Button
                tone="danger"
                busy={f.busy() === "clear"}
                disabled={f.busy() !== null || !s.seat()}
                onClick={() => s.run("clear")}
            >
                {t("seatPanel.clear")}
            </Button>
            <Button
                tone="accent"
                busy={f.busy() === "save"}
                disabled={f.busy() !== null || f.role() === ""}
                onClick={() => s.run("save")}
            >
                {t("seatPanel.save")}
            </Button>
        </div>
    );
}

/** In place of Save while another agent is the foreman: one answer changes both seats. */
function MoveForeman(props: { s: AgentSeatState; holder: string }): JSX.Element {
    const s = props.s;
    return (
        <ConfirmPanel
            title={t("seatPanel.moveForeman", { holder: props.holder, name: s.self()?.name ?? "" })}
            confirmLabel={t("seatPanel.moveForemanConfirm")}
            cancelLabel={t("seatPanel.moveForemanCancel")}
            onConfirm={() => s.run("save")}
            onCancel={s.keepForeman}
        >
            {t("seatPanel.moveForemanBody", { holder: props.holder })}
        </ConfirmPanel>
    );
}

/** The form for an agent that is listed: the seat's state, the fields, what srv answered, and the buttons. */
export function SeatEditor(props: { s: AgentSeatState }): JSX.Element {
    const s = props.s;
    return (
        <>
            <Show when={s.seat()?.set_at_ms === 0}>
                <p class="agent-seat-panel-from-spawn" data-testid="agent-seat-from-spawn">
                    {t("seatPanel.fromSpawn")}
                </p>
            </Show>
            <Show when={!s.seat()}>
                <p class="agent-primitive-modal-global-note">{t("seatPanel.noSeat")}</p>
            </Show>
            <SeatFields s={s} />
            <Show when={s.form.error()}>
                <div class="agent-primitive-modal-error" role="alert">
                    {s.form.error()}
                </div>
            </Show>
            <Show when={s.form.saved()}>
                <p class="agent-primitive-modal-global-note" role="status">
                    {s.form.saved()}
                </p>
            </Show>
            <Show when={s.foremanNow()?.name} keyed fallback={<SeatActions s={s} />}>
                {(holder) => <MoveForeman s={s} holder={holder} />}
            </Show>
        </>
    );
}

export function RosterRow(props: { s: AgentSeatState }): JSX.Element {
    const s = props.s;
    return (
        <div class="agent-seat-panel-roster">
            <Show
                when={s.importing()}
                fallback={
                    <Button icon="file-import" onClick={() => s.setImporting(true)}>
                        {t("seatPanel.importRoster")}
                    </Button>
                }
            >
                <SeatRosterImport
                    agents={s.people().map((a) => ({ id: a.id, name: a.name }))}
                    onDone={() => s.setImporting(false)}
                />
            </Show>
        </div>
    );
}
