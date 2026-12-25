// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Add one-time code": the person brings the keys of their authenticator into the Vault, as the `totp` part of the logins
// they belong to. A QR code is pasted from the clipboard or dropped as an image and read in this pane (vault-qr.ts); a link
// or a key is pasted as text. srv keeps the keys and answers with the accounts they belong to, never a key; the person
// ticks the accounts and picks the login of each. Nothing here goes through an agent, and the image is never stored.
// A panel in the pane, not a modal.

import { createMemo, createSignal, For, onCleanup, Show, type JSX } from "solid-js";

import { Button, Field, Notice, Select, TextArea, TextInput, type SelectOption } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { keyLabel } from "@/app/keybindings";
import { createAsyncAction } from "./vault-action";
import { isKeyFile, isProtectedBackup, MOST_FILE_BYTES } from "./vault-code-files";
import { readQrCodes } from "./vault-qr";
import { exportProgress } from "./vault-qr-export";
import { MOST_CODES } from "./vault-qr-scan";
import { cancelCodes, commitCodes, inspectCodes, vaultEntries, type CodeAccount, type CodeCommitted, type CodeFound } from "./vault-store";

const nameOf = (a: Pick<CodeAccount, "issuer" | "account">) => [a.issuer, a.account].filter(Boolean).join(" · ");

const isMaster = (tags: string[]) => tags.some((tag) => tag.trim().toLowerCase() === "master");

/** The logins an account may be added to: the ones that fit it first, then the others; a master login is left out. */
function loginOptions(account: CodeAccount): SelectOption[] {
    const logins = (vaultEntries() ?? []).filter((e) => e.kind === "login" && !isMaster(e.tags));
    const fits = new Set(account.matches.filter((m) => !m.master).map((m) => m.entry));
    const name = (label: string, user: string) => (user ? `${label} · ${user}` : label);
    const first = logins.filter((e) => fits.has(e.id));
    const rest = logins.filter((e) => !fits.has(e.id)).sort((a, b) => a.label.localeCompare(b.label));
    return [{ value: "", label: t("vault.code.chooseLogin") }, ...[...first, ...rest].map((e) => ({ value: e.id, label: name(e.label, e.fields["username"] ?? "") }))];
}

function AccountRow(props: {
    account: CodeAccount;
    ticked: boolean;
    target: string;
    onTick: (on: boolean) => void;
    onTarget: (entry: string) => void;
}): JSX.Element {
    const a = () => props.account;
    const who = () => nameOf(a()) || t("vault.code.unnamed");
    // Read from the login the person chose, whether or not it was a suggestion.
    const replaces = () => !!props.target && (vaultEntries() ?? []).some((e) => e.id === props.target && e.parts_set.includes("totp"));
    return (
        <li class="vault-code__row" data-account={a().id}>
            <Show
                when={!a().skipped}
                fallback={
                    <div class="vault-code__skipped">
                        <span>{who()}</span>
                        <span class="warden-manager-dim">{t("vault.code.skipped", { why: a().skipped })}</span>
                    </div>
                }
            >
                <label class="vault-code__pick">
                    <input type="checkbox" checked={props.ticked} onChange={(e) => props.onTick(e.currentTarget.checked)} aria-label={t("vault.code.tick", { who: who() })} />
                    <span>{who()}</span>
                </label>
                <Select density="compact" ariaLabel={t("vault.code.loginFor", { who: who() })} options={loginOptions(a())} value={props.target} onChange={props.onTarget} />
                <Show when={replaces()}>
                    <span class="warden-manager-dim">{t("vault.code.replaces")}</span>
                </Show>
            </Show>
        </li>
    );
}

/** The error line of a step. */
function Problem(props: { text: string | null }): JSX.Element {
    return (
        <Show when={props.text}>
            <div class="warden-manager-error" role="alert">
                {props.text}
            </div>
        </Show>
    );
}

/** The first step: images and text go in. */
function BringStep(props: {
    notes: string[];
    typed: string;
    count: number;
    error: string | null;
    busy: boolean;
    /** A backup that needs its password was added: the password is asked for before anything is sent. */
    needsPassword: boolean;
    password: string;
    onPassword: (text: string) => void;
    onFiles: (files: File[]) => void;
    onTyped: (text: string) => void;
    onContinue: () => void;
    onCancel: () => void;
}): JSX.Element {
    let picker: HTMLInputElement | undefined;
    return (
        <>
            <p class="warden-manager-dim">{t("vault.code.about")}</p>
            <div class="vault-code__drop" tabindex="0" role="group" aria-label={t("vault.code.dropAria")}>
                {t("vault.code.drop", { count: MOST_CODES, paste: keyLabel("mod+v") })}
                {/* The browser's own file control takes no theme: it is hidden, and the button opens it. */}
                <input ref={picker} type="file" hidden accept="image/*,.json,.txt,.csv,application/json,text/plain" multiple onChange={(e) => props.onFiles([...(e.currentTarget.files ?? [])])} />
                <div class="vault-code__file">
                    <Button density="compact" onClick={() => picker?.click()}>
                        {t("vault.code.choose")}
                    </Button>
                </div>
            </div>
            <For each={props.notes}>{(n) => <p class="warden-manager-dim">{n}</p>}</For>
            <Field label={t("vault.code.textLabel")} layout="stacked" description={t("vault.code.textHelp")}>
                <TextArea density="compact" mono rows={3} value={props.typed} onInput={(e) => props.onTyped(e.currentTarget.value)} autocomplete="off" spellcheck={false} />
            </Field>
            <Show when={props.needsPassword}>
                <Field label={t("vault.code.password")} layout="stacked" description={t("vault.code.passwordHelp")}>
                    <TextInput type="password" autocomplete="new-password" spellcheck={false} value={props.password} onInput={(e) => props.onPassword(e.currentTarget.value)} />
                </Field>
            </Show>
            <Problem text={props.error} />
            <div class="vault-editor-actions">
                <Button density="compact" onClick={props.onCancel} disabled={props.busy}>
                    {t("vault.code.cancel")}
                </Button>
                <Button density="compact" tone="accent" busy={props.busy} disabled={props.count === 0 || (props.needsPassword && !props.password)} onClick={props.onContinue}>
                    {t("vault.code.continue", { count: props.count })}
                </Button>
            </div>
        </>
    );
}

/** The second step: the accounts found, each ticked or not and given its login. */
function PickStep(props: {
    found: CodeFound;
    ticked: Record<string, boolean>;
    target: Record<string, string>;
    count: number;
    /** Accounts of an earlier try that were not kept, with why: the person changes the login and tries again. */
    left: { who: string; why: string }[];
    /** How many were added by earlier tries of this batch. */
    kept: number;
    error: string | null;
    busy: boolean;
    onTick: (id: string, on: boolean) => void;
    onTarget: (id: string, entry: string) => void;
    onAdd: () => void;
    onCancel: () => void;
}): JSX.Element {
    return (
        <>
            <Show when={props.kept > 0}>
                <Notice tone="success" title={t("vault.code.added", { count: props.kept })} />
            </Show>
            <For each={props.left}>{(r) => <Notice tone="danger">{t("vault.code.refused", { who: r.who, why: r.why })}</Notice>}</For>
            <p class="warden-manager-dim">{t("vault.code.pick")}</p>
            <ul class="vault-code__list">
                <For each={props.found.accounts}>
                    {(a) => (
                        <AccountRow
                            account={a}
                            ticked={!!props.ticked[a.id]}
                            target={props.target[a.id] ?? ""}
                            onTick={(on) => props.onTick(a.id, on)}
                            onTarget={(entry) => props.onTarget(a.id, entry)}
                        />
                    )}
                </For>
            </ul>
            <Problem text={props.error} />
            <div class="vault-editor-actions">
                <Button density="compact" onClick={props.onCancel} disabled={props.busy}>
                    {t("vault.code.cancel")}
                </Button>
                <Button density="compact" tone="accent" busy={props.busy} disabled={props.count === 0} onClick={props.onAdd}>
                    {t("vault.code.add", { count: props.count })}
                </Button>
            </div>
        </>
    );
}

/** The last step: what was added. */
function DoneStep(props: { count: number; onDone: () => void }): JSX.Element {
    return (
        <>
            <Notice tone="success" title={t("vault.code.added", { count: props.count })} />
            <div class="vault-editor-actions">
                <Button density="compact" tone="accent" onClick={props.onDone}>
                    {t("vault.code.done")}
                </Button>
            </div>
        </>
    );
}

/** The images pasted or dropped on the panel, as files. */
function pastedImages(e: ClipboardEvent): File[] {
    return [...(e.clipboardData?.items ?? [])].filter((i) => i.kind === "file" && i.type.startsWith("image/")).map((i) => i.getAsFile()).filter((f): f is File => f !== null);
}

/** Reads each text file or backup: its text goes to `add`, and `say` is told what became of the file. */
async function readKeyFiles(files: File[], add: (text: string) => void, say: (note: string) => void): Promise<void> {
    for (const file of files) {
        if (file.size > MOST_FILE_BYTES) {
            say(t("vault.code.file.tooBig", { name: file.name }));
            continue;
        }
        const text = await file.text();
        add(text);
        say(t(isProtectedBackup(text) ? "vault.code.file.protected" : "vault.code.file.read", { name: file.name }));
    }
}

/** Which codes of an authenticator's export were read so far, and which are still to add. */
function exportNotesOf(texts: string[]): string[] {
    return exportProgress(texts).map((e) =>
        e.missing.length === 0 ? t("vault.code.export.whole", { size: e.size }) : t("vault.code.export.missing", { have: e.have.length, size: e.size, missing: e.missing.join(", ") })
    );
}

/** What the panel holds and does, apart from how it looks. */
function createCodeFlow() {
    // What the page read, until srv has it: the text of each QR code, and the text the person typed or pasted.
    const [texts, setTexts] = createSignal<string[]>([]);
    const [typed, setTyped] = createSignal("");
    // The password of a protected backup: held until the accounts are read, then dropped.
    const [password, setPassword] = createSignal("");
    const [notes, setNotes] = createSignal<string[]>([]);
    const [found, setFound] = createSignal<CodeFound | null>(null);
    const [ticked, setTicked] = createSignal<Record<string, boolean>>({});
    const [target, setTarget] = createSignal<Record<string, string>>({});
    const [result, setResult] = createSignal<CodeCommitted | null>(null);
    const [kept, setKept] = createSignal(0);
    const [left, setLeft] = createSignal<{ who: string; why: string }[]>([]);
    const reading = createAsyncAction({ overlap: true });
    const asking = createAsyncAction();

    // A batch left open is forgotten by srv; closing the panel says so at once.
    onCleanup(() => {
        const open = found();
        if (open && !result()) void cancelCodes(open.token);
    });

    const addImages = (files: Blob[]) =>
        reading.run(async () => {
            for (const file of files) {
                const read = await readQrCodes(file);
                if (read.length === 0) {
                    setNotes((n) => [...n, t("vault.code.noQr")]);
                    continue;
                }
                // One more than the limit means the picture holds more than can be taken: take the limit and say so.
                const codes = read.slice(0, MOST_CODES);
                setTexts((all) => [...all, ...codes]);
                setNotes((n) => [...n, t("vault.code.read", { count: codes.length }), ...(read.length > MOST_CODES ? [t("vault.code.tooMany", { count: MOST_CODES })] : [])]);
            }
        });

    /** Pictures are read as QR codes; text files and backups are read as text and sent to srv, which reads the accounts. */
    const addFiles = (files: File[]) => {
        const images = files.filter((f) => f.type.startsWith("image/"));
        const keyFiles = files.filter((f) => !f.type.startsWith("image/") && isKeyFile(f));
        if (images.length) void addImages(images);
        if (keyFiles.length) void reading.run(() => readKeyFiles(keyFiles, (text) => setTexts((all) => [...all, text]), (note) => setNotes((n) => [...n, note])));
    };

    const onPaste = (e: ClipboardEvent) => {
        const images = pastedImages(e);
        if (images.length === 0) return;
        e.preventDefault();
        void addImages(images);
    };
    const onDrop = (e: DragEvent) => {
        e.preventDefault();
        addFiles([...(e.dataTransfer?.files ?? [])]);
    };

    // Which codes of an authenticator's export were read so far, and which are still to add.
    // The typed text counts too, a link per word: an export read partly from pictures can be finished by pasting.
    const exportNotes = createMemo(() => exportNotesOf([...texts(), ...typed().split(/\s+/)]));
    const have = createMemo(() => texts().length + (typed().trim() ? 1 : 0));
    const needsPassword = createMemo(() => texts().some(isProtectedBackup));
    const look = () =>
        asking.run(async () => {
            const next = await inspectCodes([...texts(), typed()].filter((x) => x.trim()), needsPassword() ? password() : undefined);
            // srv has the keys now: the page keeps none of them.
            setTexts([]);
            setTyped("");
            setPassword("");
            setNotes([]);
            setTicked(Object.fromEntries(next.accounts.map((a) => [a.id, !a.skipped && !!a.suggested])));
            setTarget(Object.fromEntries(next.accounts.map((a) => [a.id, a.suggested])));
            setFound(next);
        });

    const picks = createMemo(() => (found()?.accounts ?? []).filter((a) => !a.skipped && ticked()[a.id] && target()[a.id]).map((a) => ({ id: a.id, entry: target()[a.id] })));
    const add = () =>
        asking.run(async () => {
            const open = found();
            if (!open) return;
            const done = await commitCodes(open.token, picks());
            setKept((k) => k + done.added.length);
            if (done.refused.length === 0) {
                setResult(done);
                return;
            }
            // What was kept stays kept; the accounts that were not stay on screen to be changed and tried again.
            const stays = new Set(done.refused.map((r) => r.id));
            setLeft(done.refused.map((r) => ({ who: nameOf(open.accounts.find((a) => a.id === r.id) ?? { issuer: "", account: r.id }), why: r.why })));
            setFound({ ...open, accounts: open.accounts.filter((a) => stays.has(a.id)) });
        });
    const pickTarget = (id: string, entry: string) => {
        setTarget((m) => ({ ...m, [id]: entry }));
        if (entry) setTicked((m) => ({ ...m, [id]: true }));
    };

    return { notes, exportNotes, typed, setTyped, password, setPassword, needsPassword, addFiles, found, ticked, setTicked, target, result, kept, left, reading, asking, have, picks, addImages, onPaste, onDrop, look, add, pickTarget };
}

/** The panel: bring in codes, then pick. `onDone` closes it. */
export function VaultCodeAdd(props: { onDone: () => void }): JSX.Element {
    const f = createCodeFlow();
    return (
        <section class="vault-manage vault-code" aria-label={t("vault.code.title")} onPaste={f.onPaste} onDragOver={(e) => e.preventDefault()} onDrop={f.onDrop}>
            <h4 class="vault-manage-title">{t("vault.code.title")}</h4>
            <Show
                when={f.found()}
                fallback={
                    <BringStep
                        notes={[...f.notes(), ...f.exportNotes()]}
                        typed={f.typed()}
                        count={f.have()}
                        error={f.reading.error() ?? f.asking.error()}
                        busy={f.asking.busy() || f.reading.busy()}
                        needsPassword={f.needsPassword()}
                        password={f.password()}
                        onPassword={f.setPassword}
                        onFiles={f.addFiles}
                        onTyped={f.setTyped}
                        onContinue={() => void f.look()}
                        onCancel={props.onDone}
                    />
                }
            >
                {(open) => (
                    <Show
                        when={f.result()}
                        fallback={
                            <PickStep
                                found={open()}
                                ticked={f.ticked()}
                                target={f.target()}
                                count={f.picks().length}
                                left={f.left()}
                                kept={f.kept()}
                                error={f.asking.error()}
                                busy={f.asking.busy()}
                                onTick={(id, on) => f.setTicked((m) => ({ ...m, [id]: on }))}
                                onTarget={f.pickTarget}
                                onAdd={() => void f.add()}
                                onCancel={props.onDone}
                            />
                        }
                    >
                        <DoneStep count={f.kept()} onDone={props.onDone} />
                    </Show>
                )}
            </Show>
        </section>
    );
}
