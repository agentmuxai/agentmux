// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Import from a `.vault` file
// (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §8.4, §8.5).
// The host asks which file; srv decrypts it into memory and describes it with no
// values; nothing is written until the person presses Import, and then all of it
// is written or none of it.

import { createSignal, For, onCleanup, onMount, Show, type Accessor, type JSX, type Setter } from "solid-js";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button, ConfirmPanel, Field, Pill, SegmentedControl, Select, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { ensureBrowserProfiles } from "@/app/view/browser/browser-profiles";
import type { ImportPreview } from "@/types/rpc/ImportPreview";
import type { ImportResult } from "@/types/rpc/ImportResult";
import { createAsyncAction, errorText, type AsyncAction } from "./vault-action";
import { SECTION_LABELS, VAULT_KINDS, vaultKind } from "./vault-kinds";
import { profileRows } from "./vault-signin-vaults";
import {
    cancelImport,
    commitImport,
    deleteImportFile,
    pickImport,
    signinVaultOf,
    vaultList,
    type CsvMapping,
    type Duplicates,
    type ImportStep,
} from "./vault-store";
import { vaultChoices, VaultField } from "./vault-vaults";

/** Files that are encrypted but can't be a KeePass database, which is the only kind with a key file. The
 *  host recognises a database by its contents, so a renamed one (`backup.bin`) still gets the key-file row. */
const KNOWN_NOT_KEEPASS = /\.(vault|json)$/i;

/** The kinds a row of an unknown CSV can become, each with what its main column is called. */
// Built when drawn, so a change of language shows.
const mappable = () =>
    VAULT_KINDS.filter((k) => k.name !== "card" && k.name !== "bank-account" && !k.madeByBrowser).map((k) => ({
        value: k.name,
        label: k.label,
        main: k.parts[0].label,
    }));

// Built when drawn, so a change of language shows.
const duplicateChoices = (): { value: Duplicates; label: string }[] => [
    { value: "skip", label: t("vault.import.dup.skip") },
    { value: "replace", label: t("vault.import.dup.replace") },
    { value: "keep_both", label: t("vault.import.dup.keepBoth") },
];

/** What makes an entry of the file one the Vault already has. A linked entry has no value to compare: it is the
 *  same when its kind and its place are. */
function duplicatesAbout(count: number, links: number): string {
    if (links <= 0) return t("vault.import.duplicates");
    return links >= count ? t("vault.import.duplicateLinks") : t("vault.import.duplicatesMixed");
}

/** What to do with entries the file shares with the Vault; nothing is asked when there are none. `links` is how
 *  many of them are linked entries. */
function DuplicatesChoice(props: { count: number; links: number; value: Duplicates; onChange: (d: Duplicates) => void }): JSX.Element {
    return (
        <Show when={props.count > 0}>
            <Field
                label={t("vault.import.alreadyCount", { n: props.count })}
                layout="stacked"
                description={duplicatesAbout(props.count, props.links)}
            >
                <SegmentedControl
                    options={duplicateChoices()}
                    value={props.value}
                    onChange={props.onChange}
                    ariaLabel={t("vault.import.dupAria")}
                />
            </Field>
        </Show>
    );
}

type Step<K extends ImportStep["kind"]> = Extract<ImportStep, { kind: K }>;

/** The dialog's signals, the column choices for a CSV no reader knows, and the token srv holds the file by. */
interface ImportState extends AsyncAction {
    onClose: () => void;
    step: Accessor<ImportStep | null>;
    setStep: Setter<ImportStep | null>;
    pass: Accessor<string>;
    setPass: Setter<string>;
    duplicates: Accessor<Duplicates>;
    setDuplicates: Setter<Duplicates>;
    into: Accessor<string>;
    setInto: Setter<string>;
    /** The browser profile a browser export's logins belong to. */
    profile: Accessor<string>;
    setProfile: Setter<string>;
    result: Accessor<ImportResult | null>;
    setResult: Setter<ImportResult | null>;
    deleted: Accessor<boolean>;
    setDeleted: Setter<boolean>;
    mapKind: Accessor<string>;
    setMapKind: Setter<string>;
    mapLabel: Accessor<string>;
    setMapLabel: Setter<string>;
    mapValue: Accessor<string>;
    setMapValue: Setter<string>;
    mapSite: Accessor<string>;
    setMapSite: Setter<string>;
    mapUser: Accessor<string>;
    setMapUser: Setter<string>;
    token: string;
}

function createImportState(props: { onClose: () => void; into?: string }): ImportState {
    const [step, setStep] = createSignal<ImportStep | null>(null);
    const [pass, setPass] = createSignal("");
    const [duplicates, setDuplicates] = createSignal<Duplicates>("skip");
    const [into, setInto] = createSignal(props.into || "personal");
    const [profile, setProfile] = createSignal("personal");
    const [result, setResult] = createSignal<ImportResult | null>(null);
    const [deleted, setDeleted] = createSignal(false);
    // The column choices for a CSV no reader knows.
    const [mapKind, setMapKind] = createSignal("api-key");
    const [mapLabel, setMapLabel] = createSignal("0");
    const [mapValue, setMapValue] = createSignal("1");
    const [mapSite, setMapSite] = createSignal("");
    const [mapUser, setMapUser] = createSignal("");
    return {
        onClose: props.onClose,
        step,
        setStep,
        pass,
        setPass,
        duplicates,
        setDuplicates,
        into,
        setInto,
        profile,
        setProfile,
        // Locked from the start: opening the dialog asks which file.
        ...createAsyncAction({ busy: true }),
        result,
        setResult,
        deleted,
        setDeleted,
        mapKind,
        setMapKind,
        mapLabel,
        setMapLabel,
        mapValue,
        setMapValue,
        mapSite,
        setMapSite,
        mapUser,
        setMapUser,
        token: "",
    };
}

/** The step when it is of this kind. */
function stepOf<K extends ImportStep["kind"]>(s: ImportState, kind: K): Step<K> | null {
    const cur = s.step();
    return cur?.kind === kind ? (cur as Step<K>) : null;
}

function applyStep(s: ImportState, next: ImportStep | null) {
    if (next === null) {
        // The person closed the file dialog.
        s.onClose();
        return;
    }
    s.setStep(next);
    if (next.kind === "preview") s.token = next.preview.token;
}

const run = (s: ImportState, what: () => Promise<ImportStep | null>) => s.run(async () => applyStep(s, await what()));

function unlock(s: ImportState) {
    const cur = stepOf(s, "needs_passphrase");
    if (!cur) return;
    const typed = s.pass();
    s.setPass("");
    return run(s, () => pickImport(cur.pickId, typed));
}

// A KeePass database may need a key file as well as, or instead of, its password: the host
// asks which in its own window, and only the file's name comes back here.
function keyFile(s: ImportState, what: "choose" | "clear") {
    const cur = stepOf(s, "needs_passphrase");
    if (!cur) return;
    return run(s, () => pickImport(cur.pickId, undefined, undefined, what));
}

function map(s: ImportState) {
    const cur = stepOf(s, "needs_mapping");
    if (!cur) return;
    const mapping: CsvMapping = { kind: s.mapKind(), label: Number(s.mapLabel()), value: Number(s.mapValue()) };
    if (s.mapSite() !== "") mapping.site = Number(s.mapSite());
    if (s.mapUser() !== "") mapping.username = Number(s.mapUser());
    return run(s, () => pickImport(cur.pickId, undefined, mapping));
}

async function removeFile(s: ImportState) {
    const cur = s.step();
    if (!cur) return;
    try {
        await deleteImportFile(cur.pickId);
        s.setDeleted(true);
    } catch (e) {
        s.setError(errorText(e));
    }
}

const commit = (s: ImportState, preview: ImportPreview) =>
    s.run(async () =>
        s.setResult(
            await commitImport(
                preview.token,
                s.duplicates(),
                s.into(),
                preview.browser_signins + (preview.passkeys ?? 0) > 0 ? s.profile() : undefined
            )
        )
    );

function title(s: ImportState): string {
    const cur = s.step();
    return cur ? t("vault.import.title", { file: cur.kind === "preview" ? cur.preview.file_name : cur.fileName }) : t("vault.import.titleBlank");
}

/** `into` is the Vault the new entries go to when the dialog opens (Personal when left out). */
export function VaultImportDialog(props: { onClose: () => void; into?: string }): JSX.Element {
    const s = createImportState(props);

    // Opening the dialog asks which file.
    onMount(() => void run(s, () => pickImport()));
    // Closing without importing drops what srv holds in memory.
    onCleanup(() => {
        if (s.token && !s.result()) void cancelImport(s.token);
    });

    return (
        <Modal
            operatorOnly
            open={true}
            scope="pane"
            onClose={props.onClose}
            size="md"
            closeOnBackdropClick={false}
            panelClass="vault-form"
        >
            <ModalHeader title={title(s)} description={t("vault.import.description")} />
            <ModalBody>
                <Show when={s.result()}>{(r) => <ImportedView s={s} r={r} />}</Show>
                <Show when={!s.result()}>
                    <Show when={s.busy() && !s.step()}>
                        <p class="warden-manager-dim">{t("vault.import.choosing")}</p>
                    </Show>
                    <Show when={stepOf(s, "needs_passphrase")}>{(cur) => <PassphraseStep s={s} cur={cur} />}</Show>
                    <Show when={stepOf(s, "needs_mapping")}>{(cur) => <MappingStep s={s} cur={cur} />}</Show>
                    <Show when={stepOf(s, "preview")?.preview}>
                        {(preview) => <PreviewStep s={s} preview={preview} />}
                    </Show>
                </Show>
                <Show when={s.error()}>
                    <div class="warden-manager-error" role="alert">
                        {s.error()}
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={props.onClose} disabled={s.busy() && !!s.result()}>
                    {s.result() ? t("vault.import.close") : t("vault.import.cancel")}
                </Button>
                <FooterActions s={s} />
            </ModalFooter>
        </Modal>
    );
}

/** What came of the import, and what to do about a file that holds every secret unencrypted. */
function ImportedView(props: { s: ImportState; r: Accessor<ImportResult> }): JSX.Element {
    const s = props.s;
    const previewStep = () => stepOf(s, "preview");
    // Rows the file holds that are not in the Vault: still named here, beside the offer to delete the file.
    const left = () => previewStep()?.preview.skipped ?? [];
    return (
        <div role="status">
            <p>{t("vault.import.done", { added: props.r().added, replaced: props.r().replaced, skipped: props.r().skipped })}</p>
            <Show when={left().length > 0}>
                <SkippedList skipped={left()} />
            </Show>
            <Show
                when={previewStep()?.preview.plaintext_file}
                fallback={<p class="warden-manager-dim">{t("vault.import.fileStays")}</p>}
            >
                <p class="warden-manager-dim">
                    {t("vault.import.plaintext")}
                </p>
                <Show when={previewStep()?.preview.source === "chrome"}>
                    <p class="warden-manager-dim">{t("vault.import.chromeCopies")}</p>
                </Show>
                <Show when={previewStep()?.syncedFolder}>
                    <p class="warden-manager-error" role="alert">
                        {t("vault.import.syncedFolder", { folder: previewStep()!.syncedFolder })}
                    </p>
                </Show>
                <Show
                    when={!s.deleted()}
                    fallback={
                        <p role="status">{t("vault.import.deleted")}</p>
                    }
                >
                    <DeleteFile s={s} left={left().length} />
                </Show>
            </Show>
        </div>
    );
}

/** The button that deletes the imported file. With rows that weren't imported, it asks first, in place. */
function DeleteFile(props: { s: ImportState; left: number }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    const remove = async () => {
        await removeFile(props.s);
        setAsking(false);
    };
    return (
        <Show
            when={asking()}
            fallback={
                <Button tone="danger" density="compact" icon="trash" onClick={() => (props.left > 0 ? setAsking(true) : void remove())}>
                    {t("vault.import.deleteFile")}
                </Button>
            }
        >
            <ConfirmPanel
                operatorOnly
                title={t("vault.import.deleteUnimportedTitle")}
                confirmLabel={t("vault.import.deleteFile")}
                cancelLabel={t("vault.import.cancel")}
                destructive
                onConfirm={remove}
                onCancel={() => setAsking(false)}
            >
                <p>{t("vault.import.deleteUnimported", { count: props.left })}</p>
            </ConfirmPanel>
        </Show>
    );
}

function PassphraseStep(props: { s: ImportState; cur: Accessor<Step<"needs_passphrase">> }): JSX.Element {
    const s = props.s;
    return (
        <>
            <form
                onSubmit={(e) => {
                    e.preventDefault();
                    void unlock(s);
                }}
            >
                <Field
                    label={t("vault.import.passphrase")}
                    layout="stacked"
                    description={t("vault.import.passphraseHelp")}
                >
                    <TextInput
                        type="password"
                        autocomplete="new-password"
                        spellcheck={false}
                        autofocus
                        value={s.pass()}
                        onInput={(e) => s.setPass(e.currentTarget.value)}
                    />
                </Field>
                <input type="submit" hidden />
            </form>
            <Show when={!KNOWN_NOT_KEEPASS.test(props.cur().fileName)}>
                <KeyFileRow s={s} cur={props.cur} />
            </Show>
        </>
    );
}

function KeyFileRow(props: { s: ImportState; cur: Accessor<Step<"needs_passphrase">> }): JSX.Element {
    const s = props.s;
    return (
        <div class="vault-keyfile">
            <span class="warden-manager-dim">{t("vault.import.keyFileNote")}</span>{" "}
            <Show
                when={props.cur().keyFileName}
                fallback={
                    <Button density="compact" disabled={s.busy()} onClick={() => void keyFile(s, "choose")}>
                        {t("vault.import.chooseKeyFile")}
                    </Button>
                }
            >
                {(name) => (
                    <>
                        <span class="warden-manager-mono">{name()}</span>{" "}
                        <Button density="compact" disabled={s.busy()} onClick={() => keyFile(s, "clear")}>
                            {t("vault.import.removeKeyFile")}
                        </Button>
                    </>
                )}
            </Show>
        </div>
    );
}

/** The columns of a CSV as choices, a column with no heading called by its place. */
const columnOptions = (columns: string[]) =>
    columns.map((c, i) => ({ value: String(i), label: c || t("vault.import.column", { n: i + 1 }) }));

function MappingStep(props: { s: ImportState; cur: Accessor<Step<"needs_mapping">> }): JSX.Element {
    const s = props.s;
    const columns = () => columnOptions(props.cur().columns);
    return (
        <div class="vault-import-mapping">
            <p>
                <Rich k="vault.import.mappingIntro" params={{ rows: props.cur().rows }} />
            </p>
            <Field label={t("vault.import.eachRow")} layout="stacked">
                <Select
                    value={s.mapKind()}
                    onChange={s.setMapKind}
                    options={mappable().map((k) => ({ value: k.value, label: k.label }))}
                />
            </Field>
            <Field label={t("vault.import.labelColumn")} layout="stacked">
                <Select value={s.mapLabel()} onChange={s.setMapLabel} options={columns()} />
            </Field>
            <Field label={mappable().find((k) => k.value === s.mapKind())?.main ?? t("vault.import.valueColumn")} layout="stacked">
                <Select value={s.mapValue()} onChange={s.setMapValue} options={columns()} />
            </Field>
            <Show when={s.mapKind() === "login"}>
                <Field label={t("vault.import.siteColumn")} layout="stacked">
                    <Select
                        value={s.mapSite()}
                        onChange={s.setMapSite}
                        options={[{ value: "", label: t("vault.import.noColumn") }, ...columns()]}
                    />
                </Field>
                <Field label={t("vault.import.userColumn")} layout="stacked">
                    <Select
                        value={s.mapUser()}
                        onChange={s.setMapUser}
                        options={[{ value: "", label: t("vault.import.noColumn") }, ...columns()]}
                    />
                </Field>
            </Show>
        </div>
    );
}

function PreviewStep(props: { s: ImportState; preview: Accessor<ImportPreview> }): JSX.Element {
    const s = props.s;
    const preview = props.preview;
    return (
        <div class="vault-import-preview">
            <p>
                <Rich k="vault.import.toImport" params={{ count: preview().total, source: preview().source_label }} />
            </p>
            <For each={preview().sections}>{(section) => <SectionPreview section={section} />}</For>
            <VaultField
                label={t("vault.import.into")}
                value={s.into()}
                onChange={s.setInto}
                description={t("vault.import.intoHelp")}
            />
            <Show when={preview().browser_signins + (preview().passkeys ?? 0) > 0}>
                <BrowserProfileField s={s} count={preview().browser_signins} passkeys={preview().passkeys ?? 0} />
            </Show>
            <DuplicatesChoice
                count={preview().duplicates}
                links={preview().duplicate_links ?? 0}
                value={s.duplicates()}
                onChange={s.setDuplicates}
            />
            <Show when={preview().skipped.length > 0}>
                <SkippedList skipped={preview().skipped} />
            </Show>
        </div>
    );
}

/** Where a browser export's logins go: one browser profile, in that profile's sign-in Vault. */
function BrowserProfileField(props: { s: ImportState; count: number; passkeys: number }): JSX.Element {
    const s = props.s;
    ensureBrowserProfiles();
    const vaultName = () => {
        const id = signinVaultOf()[s.profile()] ?? "personal";
        return vaultChoices().find((v) => v.value === id)?.label ?? t("vault.import.personal");
    };
    // "Above" points at the Import-into field, which is hidden while there is only one Vault.
    const description = () => {
        const params = { count: props.count, vault: vaultName() };
        const logins = props.count === 0 ? "" : vaultList().length > 1 ? t("vault.import.profileHelpMany", params) : t("vault.import.profileHelpOne", params);
        // A passkey is offered only in a tab of this profile, to an agent that may use the Vault it is in.
        const passkeys = props.passkeys === 0 ? "" : t("vault.import.profilePasskeys", { count: props.passkeys, vault: vaultName() });
        return [logins, passkeys].filter(Boolean).join(" ");
    };
    return (
        <Field label={t("vault.import.profile")} layout="stacked" description={description()}>
            <Select
                value={s.profile()}
                onChange={s.setProfile}
                options={profileRows().map((p) => ({ value: p.key, label: p.label }))}
                ariaLabel={t("vault.import.profile")}
            />
        </Field>
    );
}

function SectionPreview(props: { section: ImportPreview["sections"][number] }): JSX.Element {
    const sec = () => props.section;
    return (
        <div class="vault-import-section">
            <strong>{SECTION_LABELS[sec().section]}</strong>
            <span class="warden-manager-dim"> ({sec().count})</span>
            <ul>
                <For each={sec().first}>
                    {(e) => (
                        <li>
                            {e.label} <span class="warden-manager-dim">{vaultKind(e.kind)?.label ?? e.kind}</span>
                            <Show when={e.linked}>
                                {" "}
                                <Pill tone="accent" icon="link" title={t("vault.linked.badgeTip")}>
                                    {t("vault.linked.badge")}
                                </Pill>
                            </Show>
                            <Show when={e.duplicate}>
                                <span class="vault-dup"> · {t("vault.import.alreadyIn")}</span>
                            </Show>
                        </li>
                    )}
                </For>
                <Show when={sec().count > sec().first.length}>
                    <li class="warden-manager-dim">{t("vault.import.andMore", { n: sec().count - sec().first.length })}</li>
                </Show>
            </ul>
        </div>
    );
}

function SkippedList(props: { skipped: ImportPreview["skipped"] }): JSX.Element {
    return (
        <div class="vault-import-skipped">
            <strong>{t("vault.import.cantImport", { n: props.skipped.length })}</strong>
            <ul>
                <For each={props.skipped}>
                    {(k) => (
                        <li>
                            {k.label} <span class="warden-manager-dim">{k.reason}</span>
                        </li>
                    )}
                </For>
            </ul>
        </div>
    );
}

/** The button that goes on to the next step, for the step the dialog is at. */
function FooterActions(props: { s: ImportState }): JSX.Element {
    const s = props.s;
    return (
        <>
            <Show when={!s.result() && s.step()?.kind === "needs_mapping"}>
                <Button tone="accent" busy={s.busy()} onClick={() => map(s)}>
                    {t("vault.import.continue")}
                </Button>
            </Show>
            <Show when={!s.result() && stepOf(s, "needs_passphrase")}>
                {(cur) => (
                    <Button
                        tone="accent"
                        busy={s.busy()}
                        disabled={!s.pass() && !cur().keyFileName}
                        onClick={() => unlock(s)}
                    >
                        {t("vault.import.openFile")}
                    </Button>
                )}
            </Show>
            <Show when={!s.result() && stepOf(s, "preview")?.preview}>
                {(preview) => (
                    <Button
                        tone="accent"
                        busy={s.busy()}
                        disabled={preview().total === 0}
                        onClick={() => commit(s, preview())}
                    >
                        {t("vault.import.import")}
                    </Button>
                )}
            </Show>
        </>
    );
}
