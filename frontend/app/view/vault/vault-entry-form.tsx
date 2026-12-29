// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Adding and changing a Vault entry. Secret parts are typed hidden and never
// shown back: on a change, an empty part keeps its value, and Clear empties
// one. The form lives inside the pane (scope "pane"), so the pane's own
// protections cover it.

import { type Accessor, createMemo, createSignal, For, type JSX, onCleanup, type Setter, Show } from "solid-js";
import { createStore, type SetStoreFunction } from "solid-js/store";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button, Field, TextArea as KitTextArea, Pill, Select, Switch, TextInput } from "@/app/element/ui";
import { browserProfiles, ensureBrowserProfiles } from "@/app/view/browser/browser-profiles";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import type { VaultSection } from "@/types/rpc/VaultSection";
import { getPlatform } from "@/util/platformutil";
import clsx from "clsx";
import {
    CARD_BRANDS,
    cardBrand,
    cardCvcLength,
    cardDigits,
    cardGroup,
    cardLuhn,
    expiryParts,
} from "./vault-card";
import { createAsyncAction, type AsyncAction } from "./vault-action";
import { ExpirySelects } from "./vault-expiry";
import { kindsIn, type VaultInput, vaultKind, type VaultKind } from "./vault-kinds";
import { AskedSite } from "./vault-request-details";
import { firstSaveNotice } from "./vault-prompts";
import { MachineCopyFields, offersSource, sourceFields } from "./vault-source";
import { isBacked, isLinked, LinkedFields, linkFields } from "./vault-linked";
import { t } from "@/app/i18n/i18n";
import { createEntry, deepSeekKeyRequestIds, loadMoveInSecret, saveDeepSeekKey, updateEntry, vaultAvailable, vaultEntries } from "./vault-store";
import { VaultField } from "./vault-vaults";
// Loaded with the form, which an agent's pane opens without a Vault pane: a
// secret note is masked as it is typed (`.vault-secret-text`).
import "@/app/view/warden-shared/warden-manager-chrome.scss";
import "./vault-view.scss";

export type VaultFormTarget =
    | { mode: "new"; section: VaultSection; request?: VaultRequest; vault?: string }
    | { mode: "edit"; entry: VaultEntryInfo };

function TextArea(props: {
    value: string;
    onInput: (v: string) => void;
    secret?: boolean;
    placeholder?: string;
    label: string;
}): JSX.Element {
    return (
        <KitTextArea
            variant="plain"
            class={clsx("ui-input vault-textarea", props.secret && "vault-secret-text")}
            rows={4}
            value={props.value}
            placeholder={props.placeholder}
            aria-label={props.label}
            spellcheck={false}
            autocomplete="off"
            onInput={(e) => props.onInput(e.currentTarget.value)}
        />
    );
}

/** Personal, and the named profiles; a deleted one still shows while an entry names it (`current`). */
function profileChoices(current: string | undefined) {
    const named = browserProfiles().map((p) => ({ value: `profile:${p.id}`, label: p.name }));
    const gone =
        current && current !== "personal" && !named.some((o) => o.value === current)
            ? [{ value: current, label: t("vault.form.deletedProfile") }]
            : [];
    return [{ value: "personal", label: t("vault.form.personal") }, ...named, ...gone];
}

interface FormProps {
    target: VaultFormTarget;
    onClose: (savedId?: string) => void;
}

interface FormState extends AsyncAction {
    props: FormProps;
    t: VaultFormTarget;
    editing: VaultEntryInfo | null;
    /** The edited entry's `updated_at` as the form opened: what is typed and kept here is of that state. */
    openedAt: number | undefined;
    request: VaultRequest | undefined;
    kindName: Accessor<string>;
    setKindName: Setter<string>;
    kind: Accessor<VaultKind | undefined>;
    label: Accessor<string>;
    setLabel: Setter<string>;
    fields: Record<string, string>;
    setFields: SetStoreFunction<Record<string, string>>;
    parts: Record<string, string>;
    setParts: SetStoreFunction<Record<string, string>>;
    clear: Record<string, boolean>;
    setClear: SetStoreFunction<Record<string, boolean>>;
    vault: Accessor<string>;
    setVault: Setter<string>;
    kindOptions: () => { value: string; label: string }[];
    isSet: (part: string) => boolean;
    main: () => string;
}

function createFormState(props: FormProps): FormState {
    const t = props.target;
    const editing = t.mode === "edit" ? t.entry : null;
    const request = t.mode === "new" ? t.request : undefined;
    const initialKind = editing?.kind ?? request?.kind ?? (t.mode === "new" ? kindsIn(t.section)[0]?.name : "") ?? "";
    const [kindName, setKindName] = createSignal(initialKind);
    const kind = createMemo(() => vaultKind(kindName()));
    const [label, setLabel] = createSignal(editing?.label ?? request?.label ?? "");
    const [fields, setFields] = createStore<Record<string, string>>({ ...(editing?.fields ?? request?.fields ?? {}) });
    const [parts, setParts] = createStore<Record<string, string>>({});
    const [clear, setClear] = createStore<Record<string, boolean>>({});
    // Where a new entry goes: the Vault the lists are on, the one an agent asked for, or Personal.
    const [vault, setVault] = createSignal((t.mode === "new" && (t.vault || t.request?.vault)) || "personal");

    ensureBrowserProfiles();
    const kindOptions = () =>
        (t.mode === "new" ? kindsIn(kind()?.section ?? t.section) : []).map((k) => ({ value: k.name, label: k.label }));
    const isSet = (part: string) => editing?.parts_set.includes(part) ?? false;
    const main = () => kind()?.parts[0]?.name ?? "";
    // A Move in request starts with the value the pre-ingest scan withheld (host-only, never in the request list).
    if (request?.id.startsWith("move-in:")) {
        void loadMoveInSecret(request.id)
            .then((answer) => {
                const name = main();
                if (name && answer?.value) setParts(name, answer.value);
            })
            .catch(() => {});
    }
    return {
        props,
        t,
        editing,
        openedAt: editing?.updated_at,
        request,
        kindName,
        setKindName,
        kind,
        label,
        setLabel,
        fields,
        setFields,
        parts,
        setParts,
        clear,
        setClear,
        ...createAsyncAction(),
        vault,
        setVault,
        kindOptions,
        isSet,
        main,
    };
}

/** The plain fields as they are saved: the kind's own, where a machine copy is, and what a link says of its key. */
function savedFields(s: FormState, k: VaultKind): Record<string, string> {
    return { ...pick(s.fields, k.fields), ...sourceFields(s.fields), ...linkFields(s.fields) };
}

/** The secret parts as they are saved: a linked entry holds none, whatever was typed before it was made one. */
function savedParts(s: FormState, k: VaultKind): Record<string, string> {
    return isLinked(s.fields) ? {} : pick(s.parts, k.parts);
}

/** Only this kind's inputs: switching kinds leaves the others' typing behind. */
function pick(src: Record<string, string>, inputs: VaultInput[]): Record<string, string> {
    return Object.fromEntries(inputs.map((i) => [i.name, src[i.name] ?? ""]).filter(([, v]) => v !== ""));
}

// Not `async`: the Save button stops waiting in the turn the answer is shown, so a press right after a failure is
// taken. The run's own promise is handed back for that.
function save(s: FormState): Promise<unknown> {
    const k = s.kind();
    if (!k) return Promise.resolve();
    if (k.name === "card" && !!s.parts.exp_month !== !!s.parts.exp_year) {
        s.setError(t("vault.form.chooseExpiry"));
        return Promise.resolve();
    }
    // Typed values don't outlive a save that was taken. A refused one keeps them, so the next press carries them.
    const saved = (id: string) => {
        s.props.onClose(id);
        wipeParts(s);
    };
    return s.run(async () => {
        if (s.editing) {
            await updateEntry({
                id: s.editing.id,
                opened_at: s.openedAt,
                label: s.label(),
                fields: savedFields(s, k),
                tags: s.editing.tags,
                parts: savedParts(s, k),
                clear: isLinked(s.fields) ? [] : k.parts.filter((p) => s.clear[p.name]).map((p) => p.name),
            });
            saved(s.editing.id);
        } else if (s.request && !vaultAvailable()) {
            // A page with no host (a Headless instance) can answer the DeepSeek key's request and no other: its own
            // route creates that one entry, so another kind's value never leaves this form.
            if (k.name !== "api-key" || !deepSeekKeyRequestIds().includes(s.request.id)) throw new Error(t("vault.form.needsDesktop"));
            await saveDeepSeekKey(String(savedParts(s, k).value ?? ""), s.request.id);
            saved("");
        } else {
            const res = await createEntry({
                kind: k.name,
                label: s.label(),
                fields: savedFields(s, k),
                parts: savedParts(s, k),
                request_id: s.request?.id,
                vault: s.vault(),
            });
            saved(res.id);
        }
    });
}

function wipeParts(s: FormState): void {
    for (const p of Object.keys(s.parts)) s.setParts(p, "");
}

export function VaultEntryForm(props: FormProps): JSX.Element {
    const s = createFormState(props);
    const { editing, request } = s;
    // Nor do they outlive the form itself.
    onCleanup(() => wipeParts(s));
    const title = editing
        ? t("vault.form.titleChange", { label: editing.label })
        : request
          ? t("vault.form.titleAsks", { agent: request.agent, label: request.label })
          : t("vault.form.titleAdd");

    return (
        <Modal
            operatorOnly
            open={true}
            scope="pane"
            onClose={() => props.onClose()}
            size="md"
            closeOnBackdropClick={false}
            panelClass="vault-form"
        >
            <ModalHeader
                title={title}
                description={
                    request?.why
                        ? t("vault.form.why", { why: request.why })
                        : editing && isLinked(editing.fields)
                          ? t(isBacked(editing.fields) ? "vault.backed.editDescription" : "vault.linked.editDescription")
                          : editing
                            ? t("vault.form.valuesHidden")
                            : undefined
                }
            />
            <ModalBody>
                <FormFields s={s} />
                <FirstSaveNote s={s} />
                <Show when={s.error()}>
                    <div class="warden-manager-error" role="alert">
                        {s.error()}
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={() => props.onClose()} disabled={s.busy()}>
                    {t("vault.form.cancel")}
                </Button>
                <Button tone="accent" busy={s.busy()} onClick={() => save(s)}>
                    {editing ? t("vault.form.saveChanges") : t("vault.form.save")}
                </Button>
            </ModalFooter>
        </Modal>
    );
}

function FormFields({ s }: { s: FormState }) {
    return (
        <form
            class="vault-form-fields"
            autocomplete="off"
            onSubmit={(e) => {
                e.preventDefault();
                void save(s);
            }}
        >
            <Show when={!s.editing && s.kindOptions().length > 1}>
                <Field label={t("vault.form.kind")} layout="compact">
                    <Select value={s.kindName()} onChange={s.setKindName} options={s.kindOptions()} />
                </Field>
            </Show>
            <Show when={!s.editing}>
                <VaultField
                    value={s.vault()}
                    onChange={s.setVault}
                    description={t("vault.form.vaultHelp")}
                />
            </Show>
            <Field
                label={t("vault.form.label")}
                layout="compact"
                description={t("vault.form.labelHelp")}
            >
                <TextInput
                    value={s.label()}
                    onInput={(e) => s.setLabel(e.currentTarget.value)}
                    autofocus={!s.request}
                    maxLength={200}
                />
            </Field>
            <Show when={!isLinked(s.fields)}>
                <For each={(s.kind()?.parts ?? []).filter((p) => !p.legacy && p.name !== "exp_year")}>
                    {(p) => <PartRow s={s} p={p} />}
                </For>
            </Show>
            <For each={(s.kind()?.fields ?? []).filter((f) => !f.kept && (!f.profile || !!s.fields.site?.trim()))}>
                {(f) => <FieldRow s={s} f={f} />}
            </For>
            <FormSite s={s} />
            <Show when={s.kind()?.name === "login"}>
                <AdvancedLoginFields s={s} />
            </Show>
            <Show when={offersSource(s.kind()?.section, s.fields)}>
                <MachineCopyFields fields={s.fields} setFields={s.setFields} />
                <LinkedFields fields={s.fields} setFields={s.setFields} isNew={!s.editing && !s.request} />
            </Show>
            {/* Enter in a field saves. */}
            <input type="submit" hidden />
        </form>
    );
}

/** The input shows an address from its start, so under a form an agent asked for, the site is also written out. */
function FormSite({ s }: { s: FormState }) {
    return (
        <Show when={s.request && s.fields.site?.trim()}>
            {(site) => (
                <div class="vault-form-asked-site">
                    <span class="warden-manager-dim">{t("vault.form.askedSite")}</span> <AskedSite value={site()} label={s.label()} />
                </div>
            )}
        </Show>
    );
}

/**
 * A login's realm, kept out of the form's main rows: AgentMux records it itself the first time a site's sign-in box
 * accepts the login, so a person has no reason to type one. It is here for the two cases that can't be decided for
 * them: several logins for one site that name no realm, and a login that is also used on the site's forms.
 * A realm that is already set starts open, so it is not hidden from the person who has to change it. So do the extra
 * origins the login may also be used on: exact https origins the person lists, or accepts from an agent's proposal;
 * emptied here, the login is used on its site alone again.
 */
function AdvancedLoginFields({ s }: { s: FormState }) {
    const [open, setOpen] = createSignal(!!s.fields.realm?.trim() || !!s.fields.also_sites?.trim());
    return (
        <>
            <div class="vault-advanced-toggle">
                <Button
                    density="compact"
                    tone="quiet"
                    aria-expanded={open()}
                    aria-controls="vault-advanced-login"
                    onClick={() => setOpen(!open())}
                >
                    {t("vault.form.advanced")}
                </Button>
            </div>
            <Show when={open()}>
                <div id="vault-advanced-login" class="vault-advanced">
                    <Field label={t("vault.form.realm")} layout="compact" description={t("vault.form.realmHelp")}>
                        <TextInput
                            value={s.fields.realm ?? ""}
                            spellcheck={false}
                            autocomplete="off"
                            maxLength={200}
                            onInput={(e) => s.setFields("realm", e.currentTarget.value)}
                        />
                    </Field>
                    <Field label={t("vault.form.alsoSites")} layout="compact" description={t("vault.form.alsoSitesHelp")}>
                        <TextInput
                            value={s.fields.also_sites ?? ""}
                            spellcheck={false}
                            autocomplete="off"
                            placeholder={t("vault.form.alsoSitesExample")}
                            maxLength={800}
                            onInput={(e) => s.setFields("also_sites", e.currentTarget.value)}
                        />
                    </Field>
                </div>
            </Show>
        </>
    );
}

/** A part's example, shown as its explanation (a hover) while the part is not set; a set part shows its mask instead. */
function partExample(s: FormState, p: VaultInput): string | undefined {
    return s.editing && s.isSet(p.name) ? undefined : p.placeholder;
}

function partHint(s: FormState, p: VaultInput): string | undefined {
    if (s.editing && s.isSet(p.name)) return s.clear[p.name] ? t("vault.form.willClear") : t("vault.form.partSet");
    // Required until the main part has a value, typed or given (a Move in request starts with its own).
    return p.name === s.main() && !s.parts[p.name] ? t("vault.form.required") : undefined;
}

/** The brand the number typed so far belongs to; before anything is typed, the saved card's. */
function cardBrandOf(s: FormState): string {
    const typed = s.parts.number ?? "";
    return typed ? cardBrand(typed) : (s.editing?.fields.brand ?? "");
}

function CardNumberRow({ s, p }: { s: FormState; p: VaultInput }) {
    const digits = () => cardDigits(s.parts.number ?? "");
    return (
        <Field label={p.label} layout="compact" hint={partHint(s, p)} description={partExample(s, p)}>
            <div class="vault-part vault-card-number">
                <TextInput
                    inputmode="numeric"
                    autocomplete="off"
                    spellcheck={false}
                    value={s.parts.number ?? ""}
                    placeholder={s.editing && s.isSet(p.name) ? "•••• •••• •••• ••••" : undefined}
                    autofocus={!!s.request}
                    onInput={(e) => s.setParts("number", cardGroup(e.currentTarget.value))}
                />
                <Show when={cardBrandOf(s)}>
                    <Pill>{CARD_BRANDS[cardBrandOf(s)]}</Pill>
                </Show>
            </div>
            <Show when={digits().length >= 12 && !cardLuhn(digits())}>
                <div class="vault-card-warn" role="note">
                    {t("vault.form.cardWarn")}
                </div>
            </Show>
        </Field>
    );
}

function CardCodeRow({ s, p }: { s: FormState; p: VaultInput }) {
    const length = () => cardCvcLength(cardBrandOf(s));
    return (
        <Field
            label={length() === 4 ? t("vault.form.cid") : t("vault.form.cvc")}
            layout="compact"
            hint={partHint(s, p)}
            description={partExample(s, p)}
        >
            <div class="vault-part">
                <PartControl s={s} p={p} maxLength={length()} numeric />
                <Show when={s.editing && s.isSet(p.name)}>
                    <Button
                        density="compact"
                        tone="quiet"
                        pressed={!!s.clear[p.name]}
                        onClick={() => s.setClear(p.name, !s.clear[p.name])}
                    >
                        {t("vault.form.clear")}
                    </Button>
                </Show>
            </div>
        </Field>
    );
}

/** The parts an expiry is kept in: the month, the year, and the older single one. */
const EXPIRY_PARTS = ["exp_month", "exp_year", "expiry"];

/** A month and a year to choose from. A saved card shows its own, read from the plain expiry date. */
function CardExpiryRow({ s }: { s: FormState }) {
    const saved = () => expiryParts(s.editing?.fields.expires);
    const month = () => s.parts.exp_month || saved()?.month || "";
    const year = () => s.parts.exp_year || saved()?.year || "";
    const choose = (m: string, y: string) => {
        s.setParts("exp_month", m);
        s.setParts("exp_year", y);
    };
    // A saved expiry can be taken off: both parts and the older single one go, and with them the reminders.
    const cleared = () => !!s.clear.exp_month;
    const toggleClear = () => {
        const on = !cleared();
        for (const name of EXPIRY_PARTS) s.setClear(name, on);
        if (on) choose("", "");
    };
    return (
        <Field label={t("vault.form.expiry")} layout="compact" hint={cleared() ? t("vault.form.willClear") : undefined}>
            <div class="vault-part vault-card-expiry">
                <ExpirySelects
                    month={cleared() ? "" : month()}
                    year={cleared() ? "" : year()}
                    disabled={cleared()}
                    words={{ month: t("vault.form.month"), year: t("vault.form.year"), monthName: t("vault.form.expiryMonth"), yearName: t("vault.form.expiryYear") }}
                    keepYear={year()}
                    onMonth={(m) => choose(m, year())}
                    onYear={(y) => choose(month(), y)}
                />
                <Show when={s.editing && EXPIRY_PARTS.some((name) => s.isSet(name))}>
                    <Button density="compact" tone="quiet" pressed={cleared()} onClick={toggleClear}>
                        {t("vault.form.clear")}
                    </Button>
                </Show>
            </div>
        </Field>
    );
}

function PartRow({ s, p }: { s: FormState; p: VaultInput }) {
    if (s.kindName() === "card") {
        if (p.name === "number") return <CardNumberRow s={s} p={p} />;
        if (p.name === "exp_month") return <CardExpiryRow s={s} />;
        if (p.name === "cvc") return <CardCodeRow s={s} p={p} />;
    }
    return (
        <Field label={p.label} layout="compact" hint={partHint(s, p)} description={partExample(s, p)}>
            <div class="vault-part">
                <PartControl s={s} p={p} />
                <Show when={s.editing && s.isSet(p.name) && p.name !== s.main()}>
                    <Button
                        density="compact"
                        tone="quiet"
                        pressed={!!s.clear[p.name]}
                        onClick={() => s.setClear(p.name, !s.clear[p.name])}
                    >
                        {t("vault.form.clear")}
                    </Button>
                </Show>
            </div>
        </Field>
    );
}

function PartControl(props: { s: FormState; p: VaultInput; maxLength?: number; numeric?: boolean }) {
    // `maxLength` follows the card's brand as the number is typed, so it is read from props, not taken apart.
    const { s, p } = props;
    return (
        <Show
            when={p.multiline}
            fallback={
                <TextInput
                    type="password"
                    autocomplete="new-password"
                    spellcheck={false}
                    maxLength={props.maxLength}
                    inputmode={props.numeric ? "numeric" : undefined}
                    value={s.parts[p.name] ?? ""}
                    placeholder={s.editing && s.isSet(p.name) ? "••••••••" : undefined}
                    disabled={s.clear[p.name]}
                    autofocus={!!s.request && p.name === s.main()}
                    onInput={(e) => s.setParts(p.name, e.currentTarget.value)}
                />
            }
        >
            <TextArea
                secret
                label={p.label}
                value={s.parts[p.name] ?? ""}
                onInput={(v) => s.setParts(p.name, v)}
                placeholder={s.editing && s.isSet(p.name) ? t("vault.form.partSet") : undefined}
            />
        </Show>
    );
}

function FieldRow({ s, f }: { s: FormState; f: VaultInput }) {
    return (
        <Field
            label={f.label}
            // The profile row says whose tabs are offered a login: that stays written out. The other rows' notes are hovers.
            layout={f.profile ? "stacked" : "compact"}
            description={
                f.profile
                    ? t("vault.form.profileHelp")
                    : f.toggle
                      ? t("vault.form.defaultCardHelp")
                      : f.placeholder
            }
        >
            <Show
                when={!f.toggle}
                fallback={
                    <Switch
                        checked={s.fields[f.name] === "yes"}
                        onChange={(on) => s.setFields(f.name, on ? "yes" : "")}
                    />
                }
            >
                <Show
                    when={!f.profile}
                    fallback={
                        <Select
                            value={s.fields[f.name] || "personal"}
                            onChange={(v) => s.setFields(f.name, v)}
                            options={profileChoices(s.fields.profile)}
                        />
                    }
                >
                    <Show
                        when={f.multiline}
                        fallback={
                            <TextInput
                                value={s.fields[f.name] ?? ""}
                                onInput={(e) => s.setFields(f.name, e.currentTarget.value)}
                            />
                        }
                    >
                        <TextArea
                            label={f.label}
                            value={s.fields[f.name] ?? ""}
                            onInput={(v) => s.setFields(f.name, v)}
                        />
                    </Show>
                </Show>
            </Show>
        </Field>
    );
}

/** The first save creates the Vault key: say what will ask, before it does. */
function FirstSaveNote({ s }: { s: FormState }) {
    return (
        <Show when={!s.editing && (vaultEntries() ?? []).length === 0 && firstSaveNotice(getPlatform())}>
            {(notice) => (
                <p class="vault-prompt-note" role="note">
                    {notice()}
                </p>
            )}
        </Show>
    );
}
