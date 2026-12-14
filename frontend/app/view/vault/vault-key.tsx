// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Back up and restore the Vault key
// (docs/specs/SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md).
//
// Back up writes a passphrase-protected `.vaultkey` file holding only the Vault key; Restore checks a
// backup against this machine's sealed data before writing the key into the same secret store entry.
// Both are the person's, through the host; no agent can reach them, and nothing here offers or
// performs a reset.

import { createMemo, createSignal, Show, type JSX } from "solid-js";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button, Field, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction, errorText, type AsyncAction } from "./vault-action";
import { MIN_PASSPHRASE, passphraseStrength } from "./vault-export";
import {
    cancelKeyBackup,
    cancelKeyRestore,
    chooseKeyBackupPlace,
    chooseKeyRestoreFile,
    restoreVaultKey,
    suggestPassphrase,
    writeKeyBackup,
    type KeyBackupPlace,
    type KeyRestoreFile,
} from "./vault-store";

const today = () => new Date().toISOString().slice(0, 10);

function KeyPassphrase(props: {
    pass: () => string;
    setPass: (v: string) => void;
    again: () => string;
    setAgain: (v: string) => void;
    show: () => boolean;
    setShow: (v: boolean) => void;
    busy: () => boolean;
    onSuggest: () => void;
}): JSX.Element {
    const strength = createMemo(() => passphraseStrength(props.pass()));
    const matches = () => props.pass() === props.again();
    return (
        <>
            <Field
                label={t("vault.export.passphrase")}
                layout="stacked"
                hint={strength().label ? t("vault.export.strengthIs", { label: strength().label }) : t("vault.export.atLeast", { min: MIN_PASSPHRASE })}
            >
                <div class="vault-part">
                    <TextInput
                        type={props.show() ? "text" : "password"}
                        autocomplete="new-password"
                        spellcheck={false}
                        value={props.pass()}
                        onInput={(e) => props.setPass(e.currentTarget.value)}
                    />
                    <Button density="compact" tone="quiet" icon="wand-magic-sparkles" disabled={props.busy()} onClick={() => props.onSuggest()}>
                        {t("vault.export.suggest")}
                    </Button>
                </div>
                <meter class="vault-strength" min={0} max={3} value={strength().level} aria-label={t("vault.export.strengthAria")} />
            </Field>
            <Field
                label={t("vault.export.again")}
                layout="stacked"
                error={props.again() && !matches() ? t("vault.export.noMatch") : undefined}
            >
                <TextInput
                    type={props.show() ? "text" : "password"}
                    autocomplete="new-password"
                    spellcheck={false}
                    value={props.again()}
                    onInput={(e) => props.setAgain(e.currentTarget.value)}
                />
            </Field>
            <label class="vault-check">
                <input type="checkbox" checked={props.show()} onChange={(e) => props.setShow(e.currentTarget.checked)} />{" "}
                {t("vault.export.show")}
            </label>
        </>
    );
}

interface BackupState extends AsyncAction {
    onClose: () => void;
    readable: boolean;
    pass: () => string;
    setPass: (v: string) => void;
    again: () => string;
    setAgain: (v: string) => void;
    show: () => boolean;
    setShow: (v: boolean) => void;
    place: () => KeyBackupPlace | null;
    setPlace: (p: KeyBackupPlace | null) => void;
    done: () => string | null;
    setDone: (s: string | null) => void;
}

function createBackupState(props: { onClose: () => void; readable: boolean }): BackupState {
    const [pass, setPass] = createSignal("");
    const [again, setAgain] = createSignal("");
    const [show, setShow] = createSignal(false);
    const [place, setPlace] = createSignal<KeyBackupPlace | null>(null);
    const [done, setDone] = createSignal<string | null>(null);
    return { onClose: props.onClose, readable: props.readable, pass, setPass, again, setAgain, show, setShow, place, setPlace, done, setDone, ...createAsyncAction() };
}

const backupReady = (s: BackupState) =>
    s.readable && !!s.place() && s.pass().length >= MIN_PASSPHRASE && s.pass() === s.again();

function closeBackup(s: BackupState) {
    if (s.place() && !s.done()) void cancelKeyBackup();
    s.onClose();
}

async function chooseBackupPlace(s: BackupState) {
    await s.run(async () => s.setPlace(await chooseKeyBackupPlace(`agentmux-vault-key-${today()}`)));
}

async function suggestBackup(s: BackupState) {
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

async function writeBackup(s: BackupState) {
    const at = s.place();
    if (!at || !backupReady(s)) return;
    await s.run(async () => {
        const res = await writeKeyBackup(at, s.pass());
        s.setDone(res.file_name);
        s.setPass("");
        s.setAgain("");
        s.setPlace(null);
    });
}

export function VaultKeyBackupDialog(props: { onClose: () => void; readable: boolean; home: string }): JSX.Element {
    const s = createBackupState(props);
    return (
        <Modal open={true} scope="pane" onClose={() => closeBackup(s)} size="md" closeOnBackdropClick={false} panelClass="vault-form">
            <ModalHeader title={t("vault.key.backupTitle")} description={t("vault.key.backupAbout", { home: props.home })} />
            <ModalBody>
                <Show
                    when={s.readable}
                    fallback={
                        <p class="warden-manager-dim" role="note">
                            {t("vault.key.noKey")}
                        </p>
                    }
                >
                    <Show when={!s.done()} fallback={<div class="vault-export-done" role="status"><p>{t("vault.key.backupSaved", { file: s.done() ?? "" })}</p></div>}>
                        <div class="vault-export-place" role="group" aria-label={t("vault.export.placeAria")}>
                            <Show
                                when={s.place()}
                                fallback={
                                    <p>
                                        <Button density="compact" tone="quiet" disabled={s.busy()} onClick={() => void chooseBackupPlace(s)}>
                                            {t("vault.key.choosePlace")}
                                        </Button>
                                    </p>
                                }
                            >
                                {(at) => (
                                    <>
                                        <p>
                                            {t("vault.key.willSave", { file: at().fileName, folder: at().folder })}{" "}
                                            <Button density="compact" tone="quiet" disabled={s.busy()} onClick={() => void chooseBackupPlace(s)}>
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
                                    </>
                                )}
                            </Show>
                        </div>
                        <KeyPassphrase
                            pass={s.pass}
                            setPass={s.setPass}
                            again={s.again}
                            setAgain={s.setAgain}
                            show={s.show}
                            setShow={s.setShow}
                            busy={s.busy}
                            onSuggest={() => void suggestBackup(s)}
                        />
                    </Show>
                </Show>
                <Show when={s.error()}>
                    <div class="warden-manager-error" role="alert">
                        {s.error()}
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={() => closeBackup(s)} disabled={s.busy()}>
                    {s.done() ? t("vault.export.close") : t("vault.export.cancel")}
                </Button>
                <Show when={!s.done() && s.readable}>
                    <Button tone="accent" busy={s.busy()} disabled={!backupReady(s)} onClick={() => void writeBackup(s)}>
                        {t("vault.key.backupButton")}
                    </Button>
                </Show>
            </ModalFooter>
        </Modal>
    );
}

interface RestoreState extends AsyncAction {
    onClose: () => void;
    file: () => KeyRestoreFile | null;
    setFile: (f: KeyRestoreFile | null) => void;
    pass: () => string;
    setPass: (v: string) => void;
    show: () => boolean;
    setShow: (v: boolean) => void;
    done: () => { status: "restored" | "already"; replaced?: boolean; checked?: number } | null;
    setDone: (d: { status: "restored" | "already"; replaced?: boolean; checked?: number } | null) => void;
}

function createRestoreState(props: { onClose: () => void }): RestoreState {
    const [file, setFile] = createSignal<KeyRestoreFile | null>(null);
    const [pass, setPass] = createSignal("");
    const [show, setShow] = createSignal(false);
    const [done, setDone] = createSignal<{ status: "restored" | "already"; replaced?: boolean; checked?: number } | null>(null);
    return { onClose: props.onClose, file, setFile, pass, setPass, show, setShow, done, setDone, ...createAsyncAction() };
}

function closeRestore(s: RestoreState) {
    if (s.file() && !s.done()) void cancelKeyRestore();
    s.onClose();
}

async function chooseRestoreFile(s: RestoreState) {
    await s.run(async () => s.setFile(await chooseKeyRestoreFile()));
}

async function runRestore(s: RestoreState) {
    const f = s.file();
    if (!f || !s.pass()) return;
    await s.run(async () => {
        const res = await restoreVaultKey(f, s.pass());
        s.setDone(res);
        s.setPass("");
    });
}

export function VaultKeyRestoreDialog(props: { onClose: () => void }): JSX.Element {
    const s = createRestoreState(props);
    return (
        <Modal open={true} scope="pane" onClose={() => closeRestore(s)} size="md" closeOnBackdropClick={false} panelClass="vault-form">
            <ModalHeader title={t("vault.key.restoreTitle")} description={t("vault.key.restoreAbout")} />
            <ModalBody>
                <Show
                    when={!s.done()}
                    fallback={
                        <div role="status">
                            <p>{s.done()?.status === "already" ? t("vault.key.already") : t("vault.key.restored")}</p>
                        </div>
                    }
                >
                    <Show
                        when={s.file()}
                        fallback={
                            <p>
                                <Button density="compact" tone="quiet" disabled={s.busy()} onClick={() => void chooseRestoreFile(s)}>
                                    {t("vault.key.chooseFile")}
                                </Button>
                            </p>
                        }
                    >
                        {(f) => (
                            <p>
                                {t("vault.key.restoringFile", { file: f().fileName })}{" "}
                                <Button density="compact" tone="quiet" disabled={s.busy()} onClick={() => void chooseRestoreFile(s)}>
                                    {t("vault.key.chooseAnotherFile")}
                                </Button>
                            </p>
                        )}
                    </Show>
                    <Field label={t("vault.export.passphrase")} layout="stacked">
                        <div class="vault-part">
                            <TextInput
                                type={s.show() ? "text" : "password"}
                                autocomplete="off"
                                spellcheck={false}
                                value={s.pass()}
                                onInput={(e) => s.setPass(e.currentTarget.value)}
                            />
                        </div>
                    </Field>
                    <label class="vault-check">
                        <input type="checkbox" checked={s.show()} onChange={(e) => s.setShow(e.currentTarget.checked)} />{" "}
                        {t("vault.export.show")}
                    </label>
                </Show>
                <Show when={s.error()}>
                    <div class="warden-manager-error" role="alert">
                        {s.error()}
                    </div>
                </Show>
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={() => closeRestore(s)} disabled={s.busy()}>
                    {s.done() ? t("vault.export.close") : t("vault.export.cancel")}
                </Button>
                <Show when={!s.done()}>
                    <Button tone="accent" busy={s.busy()} disabled={!s.file() || !s.pass()} onClick={() => void runRestore(s)}>
                        {t("vault.key.restoreButton")}
                    </Button>
                </Show>
            </ModalFooter>
        </Modal>
    );
}
