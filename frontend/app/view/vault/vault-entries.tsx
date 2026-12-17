// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One section of the Vault's list (vault-list.tsx): the entries of one type. A row has the label, the kind,
// the plain details and expiry, the main value's last characters, and Change / Earlier values / Delete.
// Values are never shown.

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { ConfirmModal } from "@/app/element/confirm-modal";
import { Button, IconButton, Pill } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultSection } from "@/types/rpc/VaultSection";
import { errorText } from "./vault-action";
import { VaultEntryForm, type VaultFormTarget } from "./vault-entry-form";
import { VaultHistoryDialog } from "./vault-history";
import { VaultRevealDialog } from "./vault-reveal";
import { VaultVersionsDialog } from "./vault-versions";
import { EXPIRING_SOON_DAYS, expiryOf, formatWhen } from "./vault-format";
import { CARD_BRANDS } from "./vault-card";
import { kindsIn, SECTION_LABELS, vaultKind } from "./vault-kinds";
import { kindIcon } from "./vault-kind-style";
import { CodeMark, StatusPills } from "./vault-status-pills";
import { createDetailsCard, DetailsButton, DetailsPanel, newPanelId, type DetailsCard } from "./vault-details-card";
import { entrySubtitle } from "./vault-subtitle";
import { groupPasskeys } from "./vault-passkey-groups";
import { copyCheck, machineCopy, MachineCopyLine } from "./vault-source";
import { CopyPlaceButton, isBacked, isLinked, LinkedBadges, LinkedDetails } from "./vault-linked";
import { ensureBrowserProfiles, profileById } from "@/app/view/browser/browser-profiles";
import { EntryGrants } from "./vault-entry-grants";
import { canShare, VaultShareDialog } from "./vault-share";
import { checkSource, deleteEntry, revokeGrant, vaultEntries, vaultList } from "./vault-store";
import { VaultSectionBox } from "./vault-section";
import { vaultNameOf, VaultMoveDialog } from "./vault-vaults";

import "@/app/view/warden-shared/warden-manager-chrome.scss";
import { tip } from "@/app/element/tip";

/** The plain details worth a glance, in the order a person reads them. The expiry
 *  date has its own line (`expiryOf`). */
const DETAIL_FIELDS = ["owner", "service", "site", "realm", "username", "bank", "env_name", "issuer"];

/** A login's profile, when it isn't Personal: the tabs it is offered in. */
function profileDetail(e: VaultEntryInfo): string {
    const p = e.fields.profile;
    if (!p || p === "personal") return "";
    // The names load on first need; the line follows once they have.
    ensureBrowserProfiles();
    const id = p.replace(/^profile:/, "");
    return t("vault.entries.profile", { name: profileById(id)?.name ?? t("vault.entries.deleted") });
}

export function entryDetails(e: VaultEntryInfo): string {
    return [...DETAIL_FIELDS.map((f) => (f === "realm" && e.fields.proxy ? t("vault.entries.proxy", { realm: e.fields[f] ?? "" }).trim() : e.fields[f])), profileDetail(e)]
        .filter(Boolean)
        .join(" · ");
}

export function entryMatches(e: VaultEntryInfo, filter: string): boolean {
    const q = filter.trim().toLowerCase();
    if (!q) return true;
    const said = [e.fields.readers ?? "", e.fields.copies ?? ""];
    const type = [vaultKind(e.kind)?.label ?? e.kind, SECTION_LABELS[e.section] ?? ""];
    return [e.label, e.id, ...type, entryDetails(e), machineCopy(e.fields), ...said, e.fields.expires ?? "", ...e.tags].some((s) =>
        s.toLowerCase().includes(q),
    );
}

/** Past its date or within `EXPIRING_SOON_DAYS` of it. */
export function expiringSoon(e: VaultEntryInfo, now = new Date()): boolean {
    const x = expiryOf(e.fields.expires, now);
    return x !== null && x.days <= EXPIRING_SOON_DAYS;
}

/** Has srv read the entry's machine copy and compare it with the entry's value; for a linked entry, which holds no
 *  value, has it read the place's description. What it found is the entry's own line once srv has it; only a check
 *  that could not start is an error (`onError`). */
function CheckCopyButton(props: { entry: VaultEntryInfo; onError: (message: string | null) => void }): JSX.Element {
    const [busy, setBusy] = createSignal(false);
    const check = async () => {
        setBusy(true);
        try {
            await checkSource(props.entry.id);
            props.onError(null);
        } catch (err) {
            props.onError(errorText(err));
        }
        setBusy(false);
    };
    const label = () => (isLinked(props.entry.fields) ? t("vault.linked.check") : t("vault.machineCopy.check"));
    return <IconButton icon="arrows-rotate" label={label()} density="compact" disabled={busy()} onClick={() => check()} />;
}

/** An entry's plain details, the Vault it is in (when the list shows more than one), its expiry and its machine copy. */
function EntryDetails(props: { entry: VaultEntryInfo; showVault: boolean; onError: (message: string | null) => void }): JSX.Element {
    return (
        <>
            {entryDetails(props.entry)}
            <Show when={props.showVault && vaultList().length > 1}>
                <div class="vault-in-vault">{t("vault.entries.inVault", { vault: vaultNameOf(props.entry.vault_id) })}</div>
            </Show>
            <Show when={expiryOf(props.entry.fields.expires)}>
                {(x) => (
                    <div class={x().warn ? "vault-expiry vault-expiry-warn" : "vault-expiry"} {...tip(props.entry.fields.expires)}>
                        {x().text}
                    </div>
                )}
            </Show>
            <MachineCopyLine entry={props.entry}>
                <CheckCopyButton entry={props.entry} onError={props.onError} />
            </MachineCopyLine>
            <LinkedDetails entry={props.entry} copyNote={(line) => copyCheck(props.entry, line)} />
        </>
    );
}

/** A row's first line: the entry's kind chip (in its section's colour, with the kind's icon) and its label. The chip is decoration:
 *  the kind is in the details panel, or the section's name. */
function EntryLabel(props: { entry: VaultEntryInfo }): JSX.Element {
    return (
        <span class="vault-entry-title">
            <span class="vault-kind-chip" aria-hidden="true" {...tip(vaultKind(props.entry.kind)?.label)}>
                <i class={`fa-solid fa-${kindIcon(props.entry.kind)}`} />
            </span>
            <span class="vault-entry-label">{props.entry.label}</span>
        </span>
    );
}

/** The main value's last characters, a card's brand before them, and how many standing grants the entry has: the one place a
 *  grant shows on the row (each one is in the panel). A linked entry has no value to show. */
function EntryValue(props: { entry: VaultEntryInfo }): JSX.Element {
    const grants = () => props.entry.grants.length;
    return (
        <td class={isLinked(props.entry.fields) ? "warden-manager-dim vault-value" : "warden-manager-mono vault-value"}>
            <Show
                when={!isLinked(props.entry.fields)}
                fallback={isBacked(props.entry.fields) ? t("vault.backed.noValue") : t("vault.linked.noValue")}
            >
                <Show when={props.entry.kind === "card" && CARD_BRANDS[props.entry.fields.brand ?? ""]}>
                    {(brand) => <Pill>{brand()}</Pill>}
                </Show>{" "}
                <span class="vault-last-four">{props.entry.tail ? `•••• ${props.entry.tail}` : "••••"}</span>
            </Show>
            <Show when={grants() > 0}>
                <span class="vault-agents-count" {...tip(t("vault.agents.count", { count: grants() }))}>
                    <i class="fa-solid fa-robot" aria-hidden="true" />
                    <span class="vault-sr-only">{t("vault.agents.count", { count: grants() })}</span>
                    <span aria-hidden="true">{grants()}</span>
                </span>
            </Show>
        </td>
    );
}

type RowAction = "reveal" | "change" | "move" | "history" | "versions" | "delete" | "share";

/** What a row keeps: show or copy its value (a linked entry has none: its place is copied instead), change it, and the Details
 *  button that opens the rest. */
function RowButtons(props: { entry: VaultEntryInfo; card: DetailsCard; panelId: string; on: (what: RowAction) => void; onError: (message: string | null) => void }): JSX.Element {
    return (
        <td class="vault-actions">
            {/* A passkey's key is shown to no one: only the browser uses it. */}
            <Show when={props.entry.kind !== "passkey"}>
                <Show when={!isLinked(props.entry.fields)} fallback={<CopyPlaceButton entry={props.entry} onError={props.onError} />}>
                    <IconButton icon="eye" label={t("vault.entries.showCopy")} density="compact" onClick={() => props.on("reveal")} />
                </Show>
            </Show>
            <IconButton icon="pen" label={t("vault.entries.change")} density="compact" onClick={() => props.on("change")} />
            <DetailsButton label={props.entry.label} card={props.card} panelId={props.panelId} />
        </td>
    );
}

/** What the panel offers besides the details: move it, share it, read its history, put an earlier value back, delete it. Each
 *  closes the panel first, since its dialog belongs to the list, not to the panel. */
function PanelFooter(props: { entry: VaultEntryInfo; on: (what: RowAction) => void }): JSX.Element {
    return (
        <div class="vault-details__footer">
            <Button density="compact" icon="book" onClick={() => props.on("history")}>
                {t("vault.entries.history")}
            </Button>
            <Show when={props.entry.versions > 0}>
                <Button density="compact" icon={props.entry.conflicts ? "triangle-exclamation" : "rotate-left"} onClick={() => props.on("versions")}>
                    {props.entry.conflicts ? t("vault.entries.conflict") : t("vault.entries.earlier")}
                </Button>
            </Show>
            <Show when={vaultList().length > 1}>
                <Button density="compact" icon="folder-open" onClick={() => props.on("move")}>
                    {t("vault.entries.move")}
                </Button>
            </Show>
            <Show when={canShare(props.entry)}>
                <Button density="compact" icon="share" onClick={() => props.on("share")}>
                    {t("vault.share.button")}
                </Button>
            </Show>
            <Button density="compact" tone="danger" icon="trash" onClick={() => props.on("delete")}>
                {t("vault.entries.delete")}
            </Button>
        </div>
    );
}

/** What an entry's panel holds: its facts (id, Vault, dates), its plain details, its standing grants and shares, and the footer. */
function PanelBody(props: { entry: VaultEntryInfo; revoke: (grant: string) => void; on: (what: RowAction) => void; onError: (message: string | null) => void }): JSX.Element {
    const e = () => props.entry;
    return (
        <div class="vault-details">
            <h4 class="vault-details__title">
                {e().label} <Pill>{vaultKind(e().kind)?.label ?? e().kind}</Pill>
            </h4>
            <dl class="vault-details__facts">
                <dt>{t("vault.details.id")}</dt>
                <dd class="warden-manager-mono vault-id">{e().id}</dd>
                <Show when={vaultList().length > 1}>
                    <dt>{t("vault.details.vault")}</dt>
                    <dd>{vaultNameOf(e().vault_id)}</dd>
                </Show>
                <dt>{t("vault.details.created")}</dt>
                <dd>{formatWhen(e().created_at)}</dd>
                <dt>{t("vault.details.changed")}</dt>
                <dd>{formatWhen(e().updated_at)}</dd>
                <dt>{t("vault.details.lastUsed")}</dt>
                <dd>{formatWhen(e().last_used_at)}</dd>
            </dl>
            <div class="warden-manager-dim vault-details__more">
                <EntryDetails entry={e()} showVault={false} onError={props.onError} />
            </div>
            <EntryGrants entry={e()} revoke={props.revoke} />
            <PanelFooter entry={e()} on={props.on} />
        </div>
    );
}

function DeleteEntryConfirm(props: { entry: VaultEntryInfo; onConfirm: () => Promise<void>; onCancel: () => void }): JSX.Element {
    return (
        <ConfirmModal
            open={true}
            scope="pane"
            title={t("vault.entries.deleteTitle", { label: props.entry.label })}
            description={
                // A link keeps no value: what goes is the record of where the key lives.
                isLinked(props.entry.fields)
                    ? t("vault.linked.deleteAbout")
                    : t("vault.entries.deleteAbout")
            }
            confirmLabel={t("vault.entries.delete")}
            destructive
            onConfirm={props.onConfirm}
            onCancel={props.onCancel}
        />
    );
}


/** The entries of one section, in one Vault (its id) or, with none named, in all of them. */
export function entriesOf(all: VaultEntryInfo[] | null, section: VaultSection, vault?: string): VaultEntryInfo[] {
    return (all ?? []).filter((e) => e.section === section && (!vault || e.vault_id === vault));
}

/** Whether the list is narrowed: a filter is typed, or only what expires soon is asked for. */
export const isNarrowing = (filter: string, soonOnly: boolean): boolean => filter.trim() !== "" || soonOnly;

/** What a narrowed list shows of `entries`. */
export function narrowedEntries(entries: VaultEntryInfo[], filter: string, soonOnly: boolean): VaultEntryInfo[] {
    return entries.filter((e) => entryMatches(e, filter) && (!soonOnly || expiringSoon(e)));
}

type EntryAction = RowAction;

export interface VaultEntriesProps {
    section: VaultSection;
    /** Narrows the section to one Vault (its id); empty shows every Vault's entries. */
    vault?: string;
    /** The list's one filter and its Expiring soon switch (vault-list.tsx): the section shows what matches. */
    filter?: string;
    soonOnly?: boolean;
    /** Folded when false. A narrowed list shows what it found, folded or not. */
    open?: boolean;
    onToggle?: () => void;
}

/** What one section's rows and dialogs share. */
function createEntriesState(props: VaultEntriesProps) {
    const [form, setForm] = createSignal<VaultFormTarget | null>(null);
    const [deleting, setDeleting] = createSignal<VaultEntryInfo | null>(null);
    const [revealing, setRevealing] = createSignal<VaultEntryInfo | null>(null);
    const [versionsOf, setVersionsOf] = createSignal<VaultEntryInfo | null>(null);
    const [moving, setMoving] = createSignal<VaultEntryInfo | null>(null);
    const [historyOf, setHistoryOf] = createSignal<VaultEntryInfo | null>(null);
    const [sharing, setSharing] = createSignal<VaultEntryInfo | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const inSection = createMemo(() => entriesOf(vaultEntries(), props.section, props.vault));
    const narrowing = () => isNarrowing(props.filter ?? "", !!props.soonOnly);
    // A login's passkeys follow it, each marked as under it.
    const grouped = createMemo(() => groupPasskeys(narrowedEntries(inSection(), props.filter ?? "", !!props.soonOnly)));
    const rows = () => grouped().rows;
    const underOf = (id: string): string | undefined => grouped().under[id];
    const total = () => inSection().length;
    const count = () => (narrowing() ? t("vault.section.countOf", { shown: rows().length, total: total() }) : String(total()));

    const guarded = async (run: () => Promise<unknown>) => {
        try {
            await run();
            setError(null);
        } catch (err) {
            setError(errorText(err));
        }
    };
    const revoke = (id: string, origin: string) => void guarded(() => revokeGrant(id, origin));
    const act = (what: EntryAction, e: VaultEntryInfo) => {
        const open = { reveal: setRevealing, move: setMoving, history: setHistoryOf, versions: setVersionsOf, delete: setDeleting, share: setSharing };
        if (what === "change") setForm({ mode: "edit", entry: e });
        else open[what](e);
    };
    const confirmDelete = async () => {
        const e = deleting();
        if (e) await guarded(() => deleteEntry(e.id));
        setDeleting(null);
    };
    const add = () => setForm({ mode: "new", section: props.section, vault: props.vault });
    return { form, setForm, deleting, setDeleting, revealing, setRevealing, versionsOf, setVersionsOf, moving, setMoving, historyOf, setHistoryOf, sharing, setSharing, error, setError, narrowing, rows, underOf, count, revoke, act, confirmDelete, add };
}

type EntriesState = ReturnType<typeof createEntriesState>;

/** One entry's row: its chip and label on the first line; the subtitle, the status pills (vault-status-pills.tsx), a linked entry's
 *  badges, the masked tail with the agents count and the buttons it keeps on the second. The rest is in the panel that the label,
 *  the subtitle and the Details button open. */
function EntryRow(props: { entry: VaultEntryInfo; under?: string; s: EntriesState; containWithin: () => HTMLElement | null | undefined }): JSX.Element {
    const e = props.entry;
    const s = props.s;
    const card = createDetailsCard(e.id);
    const panelId = newPanelId();
    // Each action opens a dialog the list owns, so the panel is closed first.
    const on = (what: RowAction) => {
        card.dismiss("outside");
        s.act(what, e);
    };
    return (
        <tr data-entry={e.id} classList={{ "vault-entry-under": props.under !== undefined }}>
            <td class="vault-entry-main">
                <div class="vault-entry-zone" onPointerEnter={card.zone.onPointerEnter} onPointerMove={card.zone.onPointerMove} onPointerLeave={card.zone.onPointerLeave}>
                    <EntryLabel entry={e} />
                    <Show when={props.under !== undefined}>
                        <span class="vault-sr-only">{t("vault.entries.passkeyOf", { login: props.under ?? "" })}</span>
                    </Show>
                </div>
            </td>
            <td class="vault-entry-meta">
                <div class="warden-manager-dim vault-entry-subtitle" onPointerEnter={card.zone.onPointerEnter} onPointerMove={card.zone.onPointerMove} onPointerLeave={card.zone.onPointerLeave}>
                    {entrySubtitle(e, entryDetails(e))}
                </div>
                <StatusPills entry={e} />
                <CodeMark entry={e} />
                <LinkedBadges entry={e} />
            </td>
            <EntryValue entry={e} />
            <RowButtons entry={e} card={card} panelId={panelId} on={on} onError={s.setError} />
            <DetailsPanel label={e.label} card={card} panelId={panelId} containWithin={props.containWithin}>
                <PanelBody entry={e} revoke={(grant) => s.revoke(e.id, grant)} on={on} onError={s.setError} />
            </DetailsPanel>
        </tr>
    );
}

/** A section's rows. The columns are named for a screen reader only: each section would repeat them, and a row reads without them. */
function EntryTable(props: { s: EntriesState }): JSX.Element {
    let table: HTMLTableElement | undefined;
    // The panel stays inside the Vault pane (at 200% zoom it would otherwise run off a narrow one).
    const pane = () => table?.closest<HTMLElement>(".vault-view");
    return (
        <table class="warden-manager-table vault-table vault-entry-table" ref={table}>
            <thead class="vault-entry-columns">
                <tr>
                    <th>{t("vault.entries.colLabel")}</th>
                    <th>{t("vault.entries.colDetails")}</th>
                    <th>{t("vault.entries.colValue")}</th>
                    <th />
                </tr>
            </thead>
            <tbody>
                <For each={props.s.rows()}>{(e) => <EntryRow entry={e} under={props.s.underOf(e.id)} s={props.s} containWithin={pane} />}</For>
            </tbody>
        </table>
    );
}

/** The dialogs a row opens. They stay mounted when a narrowed list hides the section they were opened from. */
function EntryDialogs(props: { s: EntriesState }): JSX.Element {
    const s = props.s;
    return (
        <>
            <Show when={s.form()}>{(target) => <VaultEntryForm target={target()} onClose={() => s.setForm(null)} />}</Show>
            <Show when={s.revealing()}>{(entry) => <VaultRevealDialog entry={entry()} onClose={() => s.setRevealing(null)} />}</Show>
            <Show when={s.moving()}>{(entry) => <VaultMoveDialog entry={entry()} onClose={() => s.setMoving(null)} />}</Show>
            <Show when={s.versionsOf()}>{(entry) => <VaultVersionsDialog entry={entry()} onClose={() => s.setVersionsOf(null)} />}</Show>
            <Show when={s.sharing()}>{(entry) => <VaultShareDialog entry={entry()} onClose={() => s.setSharing(null)} />}</Show>
            <Show when={s.historyOf()}>{(e) => <VaultHistoryDialog entryId={e().id} label={e().label} onClose={() => s.setHistoryOf(null)} />}</Show>
            <Show when={s.deleting()}>{(e) => <DeleteEntryConfirm entry={e()} onConfirm={s.confirmDelete} onCancel={() => s.setDeleting(null)} />}</Show>
        </>
    );
}

/** One section of the Vault's list: the entries of one type. With nothing in it, it is its head alone; in a
 *  narrowed list a section with no match is not shown. */
export function VaultEntries(props: VaultEntriesProps): JSX.Element {
    const s = createEntriesState(props);
    const label = () => SECTION_LABELS[props.section];
    return (
        <>
            <Show when={!s.narrowing() || s.rows().length > 0}>
                <VaultSectionBox
                    id={props.section}
                    count={s.count()}
                    open={s.narrowing() || (props.open ?? true)}
                    onToggle={() => props.onToggle?.()}
                    empty={s.rows().length === 0}
                    actions={
                        <Button density="compact" icon="plus" aria-label={t("vault.section.addTo", { section: label() })} onClick={s.add}>
                            {t("vault.section.add")}
                        </Button>
                    }
                >
                    <Show when={s.error()}>
                        <div class="warden-manager-error" role="alert">
                            ⚠ {s.error()}
                        </div>
                    </Show>
                    <EntryTable s={s} />
                </VaultSectionBox>
            </Show>
            <EntryDialogs s={s} />
        </>
    );
}
