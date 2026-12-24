// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Export to a password-protected `.vault` file
// (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §8.2).
// The person picks which entries and a passphrase, typed twice; the host asks
// where to save it, and srv writes the encrypted file. The file is an age file:
// `age -d backup.vault` opens it without AgentMux.

import { createMemo, createSignal, For, Show, type Accessor, type JSX, type Setter } from "solid-js";
import { createStore, type SetStoreFunction } from "solid-js/store";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button, Field, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultSection } from "@/types/rpc/VaultSection";
import { createAsyncAction, errorText, type AsyncAction } from "./vault-action";
import { howAsked, type HowAsked } from "./vault-confirm-ask";
import { VaultConfirmPanel } from "./vault-confirm-panel";
import { SECTION_LABELS } from "./vault-kinds";
import { isLinked } from "./vault-linked";
import {
    answerConfirm,
    beginConfirm,
    canAskToConfirm,
    cancelPlainPlace,
    choosePlainPlace,
    exportPlain,
    exportVault,
    suggestPassphrase,
    vaultEntries,
    type ConfirmStart,
    type PlainFormat,
    type PlainPlace,
} from "./vault-store";

export const MIN_PASSPHRASE = 8;

/** The word typed to confirm an unencrypted export. */
export const PLAIN_CONFIRM_WORD = "export";

export type Strength = { level: 0 | 1 | 2 | 3; label: string };

/** A rough strength for the meter: length matters most; mixed kinds of characters, or
 *  several words, add a little. It only helps the person choose: srv enforces the minimum. */
export function passphraseStrength(p: string): Strength {
    if (p.length < MIN_PASSPHRASE) return { level: 0, label: p ? t("vault.export.strength.short") : "" };
    const kinds = [/[a-z]/, /[A-Z]/, /\d/, /[^A-Za-z0-9]/].filter((r) => r.test(p)).length;
    const words = p.split(/[\s-]+/).filter(Boolean).length;
    const score = p.length + (kinds - 1) * 3 + (words >= 4 ? 8 : 0);
    if (score < 16) return { level: 1, label: t("vault.export.strength.weak") };
    if (score < 24) return { level: 2, label: t("vault.export.strength.fair") };
    return { level: 3, label: t("vault.export.strength.strong") };
}

const ORDER: VaultSection[] = ["personal", "cards", "api-keys", "logins", "notes"];

// `links` is a `.vault` file of the linked entries only: no value is in it.
type Format = "vault" | "links" | "kdbx" | PlainFormat;

type Group = { section: VaultSection; entries: VaultEntryInfo[] };

/** What was saved. `whole`: the links alone were asked for and a whole export was written, values and all. */
type Saved = { count: number; file_name: string; whole?: boolean };

/** The dialog's signals and the entries it can export: which are chosen, the passphrase typed twice, the format, and for an unencrypted file the place and the word. */
interface ExportState extends AsyncAction {
    onClose: () => void;
    entries: () => VaultEntryInfo[];
    /** How many passkeys the Vault holds: they leave it in no file, so none is listed. */
    passkeys: () => number;
    /** The entries the chosen format can hold: the linked ones for a file of links only, else all but passkeys. */
    held: () => VaultEntryInfo[];
    chosen: Record<string, boolean>;
    setChosen: SetStoreFunction<Record<string, boolean>>;
    pass: Accessor<string>;
    setPass: Setter<string>;
    again: Accessor<string>;
    setAgain: Setter<string>;
    show: Accessor<boolean>;
    setShow: Setter<boolean>;
    done: Accessor<Saved | null>;
    setDone: Setter<Saved | null>;
    // An AgentMux `.vault` file, or a KeePass database to take to another manager.
    format: Accessor<Format>;
    setFormat: Setter<Format>;
    place: Accessor<PlainPlace | null>;
    setPlace: Setter<PlainPlace | null>;
    typed: Accessor<string>;
    setTyped: Setter<string>;
    /** The panel that asks before an unencrypted file is written, where the system has no prompt of its own. */
    asking: Accessor<HowAsked | null>;
    setAsking: Setter<HowAsked | null>;
    /** The button an unencrypted export is asked from. */
    opener?: HTMLButtonElement;
    groups: Accessor<Group[]>;
    strength: Accessor<Strength>;
}

function createExportState(props: { onClose: () => void }): ExportState {
    const entries = () => vaultEntries() ?? [];
    const [chosen, setChosen] = createStore<Record<string, boolean>>(
        Object.fromEntries(entries().map((e) => [e.id, true]))
    );
    const [pass, setPass] = createSignal("");
    const [again, setAgain] = createSignal("");
    const [show, setShow] = createSignal(false);
    const [done, setDone] = createSignal<Saved | null>(null);
    const [format, setFormat] = createSignal<Format>("vault");
    const [place, setPlace] = createSignal<PlainPlace | null>(null);
    const [typed, setTyped] = createSignal("");
    const [asking, setAsking] = createSignal<HowAsked | null>(null);
    const portable = () => entries().filter((e) => e.kind !== "passkey");
    const held = () => (format() === "links" ? portable().filter((e) => isLinked(e.fields)) : portable());
    const passkeys = () => entries().length - portable().length;
    const groups = createMemo(() =>
        ORDER.map((section) => ({ section, entries: held().filter((e) => e.section === section) })).filter(
            (g) => g.entries.length > 0
        )
    );
    const strength = createMemo(() => passphraseStrength(pass()));
    return {
        onClose: props.onClose,
        entries,
        passkeys,
        held,
        chosen,
        setChosen,
        pass,
        setPass,
        again,
        setAgain,
        show,
        setShow,
        ...createAsyncAction(),
        done,
        setDone,
        format,
        setFormat,
        place,
        setPlace,
        typed,
        setTyped,
        asking,
        setAsking,
        groups,
        strength,
    };
}

/** An unencrypted CSV or JSON: no passphrase, but the place is chosen first and the person types a word. */
const plainFormat = (s: ExportState): PlainFormat | null =>
    s.format() === "csv" || s.format() === "json" ? (s.format() as PlainFormat) : null;
const selected = (s: ExportState) => s.held().filter((e) => s.chosen[e.id]);
const matches = (s: ExportState) => s.pass() === s.again();
const ready = (s: ExportState) =>
    plainFormat(s) ? selected(s).length > 0 : selected(s).length > 0 && s.pass().length >= MIN_PASSPHRASE && matches(s);
const confirmed = (s: ExportState) => s.typed().trim().toLowerCase() === PLAIN_CONFIRM_WORD;
const today = () => new Date().toISOString().slice(0, 10);
const chosenIds = (s: ExportState) =>
    selected(s).length === s.held().length ? undefined : selected(s).map((e) => e.id);

function pickFormat(s: ExportState, f: Format) {
    // Changing format forgets a place chosen for another.
    const was = plainFormat(s);
    if (was && s.place()) void cancelPlainPlace(was);
    s.setPlace(null);
    s.setTyped("");
    s.setAsking(null);
    s.setFormat(f);
}

async function choosePlace(s: ExportState) {
    const f = plainFormat(s);
    if (!f) return;
    s.setAsking(null);
    await s.run(async () => s.setPlace(await choosePlainPlace({ format: f, defaultName: `agentmux-${today()}` })));
}

/** Has srv write the unencrypted file. It does so only against the pass that confirming the person made. */
async function writePlain(s: ExportState) {
    const f = plainFormat(s);
    const at = s.place();
    if (!f || !at || !confirmed(s)) return;
    s.setDone(await exportPlain({ format: f, pickId: at.pickId, ids: chosenIds(s) }));
    s.setPlace(null);
    s.setTyped("");
}

/** Whether the file can be written now: the system asks as it writes, or has just confirmed. Else the panel asks. */
async function confirmedFirst(s: ExportState, way?: "passphrase"): Promise<boolean> {
    let begun: ConfirmStart;
    try {
        begun = await beginConfirm("", "", "exported", "", way);
    } catch (e) {
        // The person dismissing the desktop's prompt is not an error.
        if (/\bcancelled\b/i.test(errorText(e))) return false;
        throw e;
    }
    if (begun.confirmed || begun.way === "os") return true;
    s.setAsking(howAsked(begun));
    return false;
}

// Not `async`: the button that asks stops waiting in the turn the answer is shown, so a press right after a
// refusal is taken. The run's own promise is handed back for that, and the write is a run of its own.
function exportUnencrypted(s: ExportState, way?: "passphrase"): Promise<unknown> {
    if (!plainFormat(s) || !s.place() || !confirmed(s)) return Promise.resolve();
    s.setAsking(null);
    if (!canAskToConfirm()) return s.run(() => writePlain(s));
    let now = false;
    return s
        .run(async () => {
            now = await confirmedFirst(s, way);
        })
        .then(() => now && s.run(() => writePlain(s)));
}

function close(s: ExportState) {
    const f = plainFormat(s);
    if (f && s.place()) void cancelPlainPlace(f);
    s.onClose();
}

const setSection = (s: ExportState, section: VaultSection, on: boolean) =>
    s
        .entries()
        .filter((e) => e.section === section)
        .forEach((e) => s.setChosen(e.id, on));
const allOn = (s: ExportState, list: VaultEntryInfo[]) => list.every((e) => s.chosen[e.id]);

async function suggest(s: ExportState) {
    s.setError(null);
    try {
        const p = await suggestPassphrase();
        s.setPass(p);
        s.setAgain(p);
        s.setShow(true);
    } catch (e) {
        s.setError(errorText(e));
    }
}

async function save(s: ExportState) {
    const links = s.format() === "links";
    await s.run(async () => {
        const res = await exportVault({
            ids: chosenIds(s),
            passphrase: s.pass(),
            defaultName: links ? `agentmux-links-${today()}` : `agentmux-${today()}`,
            format: links ? "vault" : (s.format() as "vault" | "kdbx"),
            linksOnly: links,
        });
        if (res) {
            // "No value is in the file" is said on srv's word that it wrote the links alone, not on what was asked
            // for. Without it the file is a whole export, and the dialog says that.
            const whole = links && !res.links_only;
            if (whole) s.setFormat("vault");
            s.setDone({ count: res.count, file_name: res.file_name, whole });
            s.setPass("");
            s.setAgain("");
        }
    });
}

export function VaultExportDialog(props: { onClose: () => void }): JSX.Element {
    const s = createExportState(props);
    return (
        <Modal
            operatorOnly
            open={true}
            scope="pane"
            onClose={() => close(s)}
            size="md"
            closeOnBackdropClick={false}
            panelClass="vault-form"
        >
            <ModalHeader
                title={t("vault.export.title")}
                description={
                    plainFormat(s)
                        ? t("vault.export.aboutPlain")
                        : s.format() === "links"
                          ? t("vault.export.linksAbout")
                          : t("vault.export.aboutVault")
                }
            />
            <ModalBody>
                <Show when={!s.done()} fallback={<ExportDone s={s} />}>
                    {/* The list is laid out by the dialog's own width (`vault-dialog-scope`), which chrome zoom narrows. */}
                    <div class="vault-dialog-scope">
                        <FormatPicker s={s} />
                    </div>
                    <EntryChoices s={s} />
                    <Show when={!plainFormat(s)}>
                        <PassphraseFields s={s} />
                    </Show>
                    <Show when={plainFormat(s)}>
                        <PlaceChoice s={s} />
                    </Show>
                </Show>
                <Show when={s.error()}>
                    <div class="warden-manager-error" role="alert">
                        {s.error()}
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={() => close(s)} disabled={s.busy()}>
                    {s.done() ? t("vault.export.close") : t("vault.export.cancel")}
                </Button>
                <Show when={!s.done()}>
                    <ExportButton s={s} />
                </Show>
            </ModalFooter>
        </Modal>
    );
}

/** What was saved, and what to do with the file now. */
function ExportDone(props: { s: ExportState }): JSX.Element {
    const s = props.s;
    return (
        <div class="vault-export-done" role="status">
            <p>
                <Rich k="vault.export.saved" params={{ count: s.done()!.count, file: s.done()!.file_name }} />
            </p>
            <PasskeysLeftOut s={s} />
            <Show when={s.done()!.whole}>
                <p class="warden-manager-error" role="alert">
                    {t("vault.export.linksNotWritten")}
                </p>
            </Show>
            <Show when={plainFormat(s)}>
                <p class="warden-manager-error" role="alert">
                    {t("vault.export.plainDone")}
                    {plainFormat(s) === "csv" ? ` ${t("vault.export.csvWarn")}` : ""}
                </p>
            </Show>
            {/* A plain file has no passphrase and isn't an age file: only the warning above applies. */}
            <Show when={!plainFormat(s)}>
                <p class="warden-manager-dim">
                    <Show
                        when={s.format() === "kdbx"}
                        fallback={
                            <>{t("vault.export.ageDone", { file: s.done()!.file_name })}</>
                        }
                    >
                        {t("vault.export.kdbxDone")}
                    </Show>
                </p>
            </Show>
        </div>
    );
}

function FormatOption(props: { s: ExportState; value: Format; name: string; hint: string }): JSX.Element {
    return (
        <label class="vault-check">
            <input
                type="radio"
                name="vault-export-format"
                checked={props.s.format() === props.value}
                onChange={() => pickFormat(props.s, props.value)}
            />
            <strong>{props.name}</strong> <span class="warden-manager-dim">({props.hint})</span>
        </label>
    );
}

function FormatPicker(props: { s: ExportState }): JSX.Element {
    return (
        <div class="vault-export-format" role="radiogroup" aria-label={t("vault.export.formatAria")}>
            <FormatOption
                s={props.s}
                value="vault"
                name={t("vault.export.fmt.vault")}
                hint={t("vault.export.fmt.vaultHint")}
            />
            <Show when={props.s.entries().some((e) => isLinked(e.fields))}>
                <FormatOption s={props.s} value="links" name={t("vault.export.linksName")} hint={t("vault.export.linksHint")} />
            </Show>
            <FormatOption
                s={props.s}
                value="kdbx"
                name={t("vault.export.fmt.kdbx")}
                hint={t("vault.export.fmt.kdbxHint")}
            />
            <FormatOption
                s={props.s}
                value="csv"
                name={t("vault.export.fmt.csv")}
                hint={t("vault.export.fmt.csvHint")}
            />
            <FormatOption
                s={props.s}
                value="json"
                name={t("vault.export.fmt.json")}
                hint={t("vault.export.fmt.jsonHint")}
            />
        </div>
    );
}

/** That the Vault's passkeys are not in the file: said before and after, so a backup is not taken for a whole one. */
function PasskeysLeftOut(props: { s: ExportState }): JSX.Element {
    return (
        <Show when={props.s.passkeys() > 0 && props.s.format() !== "links"}>
            <p class="warden-manager-dim">{t("vault.export.passkeysLeft", { count: props.s.passkeys() })}</p>
        </Show>
    );
}

/** The entries to export, by section, each with a box. */
function EntryChoices(props: { s: ExportState }): JSX.Element {
    const s = props.s;
    return (
        <div class="vault-export-entries" role="group" aria-label={t("vault.export.whatAria")}>
            <For each={s.groups()}>
                {(g) => (
                    <div class="vault-export-group">
                        <label class="vault-check">
                            <input
                                type="checkbox"
                                checked={allOn(s, g.entries)}
                                onChange={(e) => setSection(s, g.section, e.currentTarget.checked)}
                            />
                            <strong>{SECTION_LABELS[g.section]}</strong>
                            <span class="warden-manager-dim"> ({g.entries.length})</span>
                        </label>
                        <For each={g.entries}>
                            {(e) => (
                                <label class="vault-check vault-check-entry">
                                    <input
                                        type="checkbox"
                                        checked={!!s.chosen[e.id]}
                                        onChange={(ev) => s.setChosen(e.id, ev.currentTarget.checked)}
                                    />
                                    {e.label}
                                </label>
                            )}
                        </For>
                    </div>
                )}
            </For>
            <Show when={s.entries().length === 0}>
                <p class="warden-manager-dim">{t("vault.export.empty")}</p>
            </Show>
            <PasskeysLeftOut s={s} />
        </div>
    );
}

/** The passphrase typed twice, with its meter. */
function PassphraseFields(props: { s: ExportState }): JSX.Element {
    const s = props.s;
    return (
        <>
            <Field
                label={t("vault.export.passphrase")}
                layout="stacked"
                hint={s.strength().label ? t("vault.export.strengthIs", { label: s.strength().label }) : t("vault.export.atLeast", { min: MIN_PASSPHRASE })}
            >
                <div class="vault-part">
                    <TextInput
                        type={s.show() ? "text" : "password"}
                        autocomplete="new-password"
                        spellcheck={false}
                        value={s.pass()}
                        onInput={(e) => s.setPass(e.currentTarget.value)}
                    />
                    <Button density="compact" tone="quiet" icon="wand-magic-sparkles" onClick={() => suggest(s)}>
                        {t("vault.export.suggest")}
                    </Button>
                </div>
                <meter
                    class="vault-strength"
                    min={0}
                    max={3}
                    value={s.strength().level}
                    aria-label={t("vault.export.strengthAria")}
                />
            </Field>
            <Field
                label={t("vault.export.again")}
                layout="stacked"
                error={s.again() && !matches(s) ? t("vault.export.noMatch") : undefined}
            >
                <TextInput
                    type={s.show() ? "text" : "password"}
                    autocomplete="new-password"
                    spellcheck={false}
                    value={s.again()}
                    onInput={(e) => s.setAgain(e.currentTarget.value)}
                />
            </Field>
            <label class="vault-check">
                <input type="checkbox" checked={s.show()} onChange={(e) => s.setShow(e.currentTarget.checked)} />{" "}
                {t("vault.export.show")}
            </label>
        </>
    );
}

/** Where an unencrypted file will be saved, and the word that confirms it. */
function PlaceChoice(props: { s: ExportState }): JSX.Element {
    const s = props.s;
    return (
        <Show when={s.place()}>
            {(at) => (
                <div class="vault-export-place" role="group" aria-label={t("vault.export.placeAria")}>
                    <p>
                        <Rich k="vault.export.willSave" params={{ file: at().fileName, folder: at().folder }} />{" "}
                        <Button density="compact" tone="quiet" disabled={s.busy()} onClick={() => void choosePlace(s)}>
                            {t("vault.export.otherPlace")}
                        </Button>
                    </p>
                    <Show when={at().syncedFolder}>
                        {(service) => (
                            <p class="warden-manager-error" role="alert">
                                {t("vault.export.synced", { service: service() })}
                            </p>
                        )}
                    </Show>
                    <Field
                        label={t("vault.export.typeWord", { word: PLAIN_CONFIRM_WORD })}
                        layout="stacked"
                        description={t("vault.export.thenConfirm")}
                    >
                        <TextInput
                            autocomplete="off"
                            spellcheck={false}
                            value={s.typed()}
                            onInput={(e) => s.setTyped(e.currentTarget.value)}
                        />
                    </Field>
                    <AskBeforeExport s={s} />
                </div>
            )}
        </Show>
    );
}

/** "Confirm it's you", inside the panel that asked for the export. */
function AskBeforeExport(props: { s: ExportState }): JSX.Element {
    const s = props.s;
    return (
        <Show when={s.asking()} keyed>
            {(a) => (
                <VaultConfirmPanel
                    way={a.way}
                    what=""
                    use="exported"
                    setting={a.setting}
                    waitSecs={a.waitSecs}
                    answer={(passphrase, repeat) => answerConfirm("", "", "exported", a.way, passphrase, repeat)}
                    onConfirmed={() => {
                        s.setAsking(null);
                        void s.run(() => writePlain(s));
                    }}
                    onCancel={() => {
                        s.setAsking(null);
                        // Back to the button that asked, which takes presses again now.
                        s.opener?.focus();
                    }}
                    onUsePassphrase={a.canSwitch ? () => void exportUnencrypted(s, "passphrase") : undefined}
                    onUnavailable={() => void exportUnencrypted(s, "passphrase")}
                />
            )}
        </Show>
    );
}

/** The button that goes on: choose where to save, or for an unencrypted file with its place chosen, write it. */
function ExportButton(props: { s: ExportState }): JSX.Element {
    const s = props.s;
    return (
        <Show
            when={plainFormat(s) && s.place()}
            fallback={
                <Button
                    tone="accent"
                    busy={s.busy()}
                    disabled={!ready(s)}
                    onClick={() => void (plainFormat(s) ? choosePlace(s) : save(s))}
                >
                    {t("vault.export.chooseWhere")}
                </Button>
            }
        >
            <Button
                ref={(el: HTMLButtonElement) => (s.opener = el)}
                tone="danger"
                busy={s.busy()}
                disabled={!ready(s) || !confirmed(s) || s.asking() !== null}
                onClick={() => exportUnencrypted(s)}
            >
                {t("vault.export.unencrypted")}
            </Button>
        </Show>
    );
}
