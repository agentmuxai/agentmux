// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";

import { Button, CloseButton, Field, IconButton, NumberInput, Switch, TextInput, useField } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { saveResult, trackSave } from "./settings-saved";
import { DESCRIPTION_KEYS } from "./settings-model";
import { placeText } from "@/app/deeplinks/place-markup";
import { PlaceText } from "@/app/element/PlaceLink";
import { hasSettingMarkup, plainSettingText, SettingText } from "./settings-markup";

// Settings' controls, built on the shared line-style set in element/ui/
// (SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md §8, PR 2). The names
// stay so the sections didn't need rewriting.

// ── Helpers ───────────────────────────────────────────────────────────────────

/** Write several settings in one command; the result goes to settings-saved.ts for each row that names one of them. */
export function setMany(values: Record<string, unknown>): Promise<boolean> {
    let write: Promise<unknown>;
    try {
        write = Promise.resolve(RpcApi.SetConfigCommand(TabRpcClient, values as any));
    } catch (err) {
        write = Promise.reject(err);
    }
    trackSave(Object.keys(values), write);
    return write.then(
        () => true,
        () => false,
    );
}

/** Write one setting. The result goes to settings-saved.ts, which the rows that name their setting show. */
export function set(key: string, value: unknown): Promise<boolean> {
    return setMany({ [key]: value });
}

/** "Saved", on a row's label line, for the moment after its setting was written; announced politely, then gone. */
function SavedFlag(p: { settingKey: string }): JSX.Element {
    return (
        <span class="setting-saved" role="status" aria-live="polite">
            <Show when={saveResult(p.settingKey)} keyed>
                {(result) => (result.kind === "saved" ? <span class="setting-saved-flag">{t("settings.saved")}</span> : null)}
            </Show>
        </span>
    );
}

// ── SettingRow primitive ──────────────────────────────────────────────────────

/** A setting's own description with its place links drawn (R17), when it is the one its index entry gives. */
function linkedDescription(id: string | undefined, description: string | undefined): JSX.Element | undefined {
    const key = id ? DESCRIPTION_KEYS.get(id) : undefined;
    if (!key || description === undefined) return description;
    // Its marked values and cautions (settings-markup.tsx), drawn as such; the plain text is what the index holds.
    if (hasSettingMarkup(t(key))) return description === plainSettingText(placeText(key)) ? <SettingText text={t(key)} /> : description;
    if (!t(key).includes("<place")) return description;
    return description === placeText(key) ? <PlaceText k={key} /> : description;
}

/**
 * One setting: a `Field` (label, description, control) inside the row the
 * search scrolls to and highlights, by its `setting-<id>` id.
 */
export function SettingRow(p: {
    id?: string;
    label: string;
    description?: string;
    control: JSX.Element;
    indent?: boolean;
    stacked?: boolean;
    /** The setting the control writes: the row then shows "Saved" after a write, or that it was not saved. */
    settingKey?: string;
}): JSX.Element {
    const failed = () => (p.settingKey ? saveResult(p.settingKey)?.kind === "error" : false);
    return (
        <div id={p.id ? `setting-${p.id}` : undefined} class="setting-row" classList={{ "setting-row--indent": p.indent }}>
            <Field
                label={p.label}
                description={linkedDescription(p.id, p.description)}
                layout={p.stacked ? "stacked" : "compact"}
                info="heading"
                adornment={p.settingKey ? <SavedFlag settingKey={p.settingKey} /> : undefined}
                error={failed() ? t("settings.saveFailed") : undefined}
            >
                {p.control}
            </Field>
        </div>
    );
}

export function SectionHeader(p: { label: string }): JSX.Element {
    return <div class="settings-subheader">{p.label}</div>;
}

export function ToggleControl(p: { checked: boolean; onChange: (v: boolean) => void }): JSX.Element {
    return <Switch checked={p.checked} onChange={p.onChange} />;
}

export function SliderControl(p: {
    min: number;
    max: number;
    step: number;
    value: number;
    onChange: (v: number) => void;
    /** See NumberInput: show `value` again, in place, when it did not change (a dragged value that was corrected). */
    resyncKey?: unknown;
}): JSX.Element {
    const field = useField();
    const [local, setLocal] = createSignal(p.value);
    createEffect(() => setLocal(p.value));
    let input: HTMLInputElement | undefined;
    createEffect(
        on(
            () => p.resyncKey,
            () => {
                setLocal(p.value);
                if (input) input.value = String(p.value);
            },
            { defer: true }
        )
    );
    let timer: ReturnType<typeof setTimeout> | null = null;
    onCleanup(() => { if (timer != null) clearTimeout(timer); });
    return (
        <div class="setting-slider">
            <input
                ref={input}
                id={field?.id}
                aria-describedby={field?.describedBy()}
                type="range"
                min={p.min} max={p.max} step={p.step}
                value={local()}
                onInput={(e) => {
                    const v = parseFloat(e.currentTarget.value);
                    setLocal(v);
                    if (timer != null) clearTimeout(timer);
                    timer = setTimeout(() => { timer = null; p.onChange(v); }, 180);
                }}
            />
            <span class="setting-slider-val">{Math.round(local() * 100) / 100}</span>
        </div>
    );
}

/**
 * Debounced numeric settings input — every hand-rolled `<input
 * type="number" onBlur={...}>` in this directory committed only on blur,
 * so a setting never took effect until the user clicked away from the
 * field entirely (confirmed live: typing a new value and waiting, still
 * focused, left the setting unchanged; tabbing away committed it
 * instantly). Reported as "I need to select the terminal pane for the
 * update to take place" — the click on the terminal pane was just the
 * nearest thing to click, not a meaningful "select". See
 * SPEC_SETTINGS_LIVE_COMMIT_AND_TERMINAL_APPLY_GAPS_2026_09_22.md.
 *
 * Copies `SliderControl`'s own debounce shape verbatim (`local` signal
 * for the displayed value, debounced commit timer, cleared and restarted
 * on every keystroke) — that component already solved this correctly, it
 * just never got extended to a plain number field. `onBlur` additionally
 * flushes immediately rather than waiting out the debounce — the one case
 * `SliderControl` doesn't need an equivalent for, since a range input has
 * no "half-typed" state a user can tab away from mid-debounce.
 *
 * Uses a LONGER debounce than `SliderControl`'s 180ms — 400ms, not copied
 * verbatim. Confirmed live (not assumed) that 180ms is too short for
 * typing specifically: a drag gesture's every intermediate tick is a
 * legitimate value (that's the whole point of a slider), but a number
 * field's intermediate typed states are usually NOT — pausing mid-entry
 * (e.g. typing "7700" of an intended "77000" and hesitating before the
 * final digit) committed the incomplete value with 180ms, since "7700"
 * alone is already in-range for `term:scrollback`. 400ms sits inside the
 * normal range for "debounce after typing" UI conventions and comfortably
 * covers ordinary inter-keystroke gaps while still committing well within
 * half a second of the user stopping — "as reactive as possible with the
 * least additional user effort" without firing mid-word.
 *
 * `min`/`max`/`parse` intentionally mirror each existing site's own
 * validation exactly (`v >= min && (max == null || v <= max)`,
 * `parseInt` vs `parseFloat`) — an invalid or out-of-range value is
 * silently dropped, same as every current `onBlur` guard; this component
 * changes WHEN a value commits, not what is accepted.
 */
export function NumberControl(p: {
    min: number;
    max?: number;
    step: number;
    /** Must match what the setting itself stores — silently defaulting an
     *  integer setting to float parsing would let a fractional value
     *  through where the consumer expects a whole number (e.g.
     *  `term:scrollback`, in xterm.js display rows). Default "float". */
    parse?: "int" | "float";
    value: number;
    onChange: (v: number) => void;
    class?: string;
    /** For a second input in one row: its own id and name (see NumberInput). */
    id?: string;
    ariaLabel?: string;
    /** See NumberInput: show `value` again, in place, when it did not change. */
    resyncKey?: unknown;
}): JSX.Element {
    // The debounce itself now lives in element/ui's NumberInput, unchanged.
    return (
        <NumberInput
            class={p.class ?? "setting-number"}
            min={p.min}
            max={p.max}
            step={p.step}
            parse={p.parse}
            value={p.value}
            onChange={p.onChange}
            id={p.id}
            ariaLabel={p.ariaLabel}
            resyncKey={p.resyncKey}
        />
    );
}

/**
 * Masked credential input — at-rest shows a fixed-width dot mask with a
 * "Replace" button (no partial/tail hint: this is a flat settings.json
 * string, not keychain-backed like the Connectors → Accounts form, so there's no
 * separate masked_tail metadata to show); clicking Replace reveals a
 * password-type entry field with Save/Cancel. Modeled on
 * `identity-account-form.tsx`'s masked-key UX without its keychain
 * lifecycle. See docs/specs/SPEC_SETTINGS_RECORDING_INPUT_SECTION_2026_08_19.md §2
 * (designed for `voice:groqApiKey`; also intended for messaging-bridge bot
 * tokens per that spec's Open Question 1 — keep this generic, no
 * voice-specific naming).
 */
export function MaskedKeyField(p: {
    value: string | undefined;
    onSave: (key: string) => void;
    placeholder?: string;
    disabled?: boolean;
}): JSX.Element {
    const [replacing, setReplacing] = createSignal(false);
    const [draft, setDraft] = createSignal("");
    const hasValue = () => !!p.value;

    const save = () => {
        const v = draft().trim();
        if (!v) return;
        p.onSave(v);
        setDraft("");
        setReplacing(false);
    };
    const cancel = () => {
        setDraft("");
        setReplacing(false);
    };

    return (
        <Show
            when={hasValue() && !replacing()}
            fallback={
                <div class="setting-masked-key setting-masked-key--entry">
                    <TextInput
                        class="setting-text"
                        type="password"
                        autocomplete="off"
                        spellcheck={false}
                        value={draft()}
                        placeholder={p.placeholder}
                        disabled={p.disabled}
                        onInput={(e) => setDraft(e.currentTarget.value)}
                        onKeyDown={(e) => {
                            if (e.key === "Enter") save();
                            if (e.key === "Escape") cancel();
                        }}
                    />
                    <div class="setting-masked-key-actions">
                        <Show when={hasValue()}>
                            <Button onClick={cancel}>{t("settingsControls.cancel")}</Button>
                        </Show>
                        <Button tone="accent" disabled={p.disabled || !draft().trim()} onClick={save}>
                            {t("settingsControls.save")}
                        </Button>
                    </div>
                </div>
            }
        >
            <div class="setting-masked-key setting-masked-key--locked">
                <span class="setting-masked-key-dots">••••••••</span>
                <Button disabled={p.disabled} onClick={() => setReplacing(true)}>
                    {t("settingsControls.replace")}
                </Button>
            </div>
        </Show>
    );
}

/** A local edit/removal sent to srv: kept until its write finishes, or (no promise) until srv sends that value. */
type PendingEnvEdit = { value: string | null; writeId: number | null };
type PendingEnvEdits = Record<string, PendingEnvEdit>;
type EnvSetter = (updater: (prev: Record<string, string>) => Record<string, string>) => void;

function withoutKey(keys: Set<string>, key: string): Set<string> {
    if (!keys.has(key)) return keys;
    const next = new Set(keys);
    next.delete(key);
    return next;
}

/** Merge srv's map into the working copy, keeping a field being typed and pending edits whose writes are still open. */
function mergeEnvFromServer(
    prev: Record<string, string>,
    incoming: Record<string, string>,
    active: Set<string>,
    pending: PendingEnvEdits,
): Record<string, string> {
    const next: Record<string, string> = {};
    for (const [key, serverValue] of Object.entries(incoming)) {
        if (active.has(key)) {
            next[key] = prev[key] ?? serverValue;
            continue;
        }
        const edit = pending[key];
        if (!edit) {
            next[key] = serverValue;
            continue;
        }
        if (edit.value === null) continue;
        if (edit.writeId === null && edit.value === serverValue) {
            delete pending[key];
            next[key] = serverValue;
        } else {
            next[key] = prev[key] ?? edit.value;
        }
    }
    for (const [key, localValue] of Object.entries(prev)) {
        if (key in next) continue;
        if (active.has(key)) {
            next[key] = localValue;
            continue;
        }
        const edit = pending[key];
        if (!edit) continue;
        if (edit.value === null) {
            if (edit.writeId === null) delete pending[key];
        } else {
            next[key] = edit.value;
        }
    }
    return next;
}

/** A write ended (either way): drop what it sent, then show srv's current map unless a field is being typed or a newer write is open. */
function settleEnvWrite(
    writeId: number,
    pending: PendingEnvEdits,
    server: Record<string, string>,
    active: Set<string>,
    setWorking: EnvSetter,
): void {
    for (const key of Object.keys(pending)) {
        if (pending[key].writeId === writeId) delete pending[key];
    }
    setWorking((prev) => mergeEnvFromServer(prev, server, active, pending));
}

/** Call onChange and remember which keys this write carries; a returned promise ends their pending state when it settles. */
function sendEnvWrite(
    next: Record<string, string>,
    changes: PendingEnvEdits,
    pending: PendingEnvEdits,
    seq: { current: number },
    onChange: (v: Record<string, string>) => void | Promise<unknown>,
    settle: (writeId: number) => void,
): void {
    const write = onChange(next);
    if (write && typeof (write as Promise<unknown>).then === "function") {
        const writeId = ++seq.current;
        for (const [key, edit] of Object.entries(changes)) pending[key] = { value: edit.value, writeId };
        Promise.resolve(write).then(
            () => settle(writeId),
            () => settle(writeId),
        );
    } else {
        for (const [key, edit] of Object.entries(changes)) pending[key] = { value: edit.value, writeId: null };
    }
}

export function KeyValueEditor(p: {
    value: Record<string, string>;
    onChange: (v: Record<string, string>) => void | Promise<unknown>;
}): JSX.Element {
    const [working, setWorking] = createSignal<Record<string, string>>({ ...(p.value ?? {}) });
    const [editing, setEditing] = createSignal<Set<string>>(new Set());
    const pending: PendingEnvEdits = {};
    const seq = { current: 0 };
    const [newKey, setNewKey] = createSignal("");
    const [newVal, setNewVal] = createSignal("");

    createEffect(
        on(
            () => p.value,
            (nextValue) => setWorking((prev) => mergeEnvFromServer(prev, nextValue ?? {}, editing(), pending)),
            { defer: true },
        ),
    );

    const keys = () => Object.keys(working());
    const send = (next: Record<string, string>, changes: PendingEnvEdits) =>
        sendEnvWrite(next, changes, pending, seq, (v) => p.onChange(v), (writeId) =>
            settleEnvWrite(writeId, pending, p.value ?? {}, editing(), setWorking),
        );
    const updateEntry = (key: string, val: string) => {
        setWorking((prev) => ({ ...prev, [key]: val }));
        setEditing((prev) => {
            if (prev.has(key)) return prev;
            const next = new Set(prev);
            next.add(key);
            return next;
        });
    };
    const finishEdit = (key: string, val: string) => {
        setEditing((prev) => withoutKey(prev, key));
        const next = { ...working(), [key]: val };
        setWorking(next);
        send(next, val === (p.value ?? {})[key] ? {} : { [key]: { value: val, writeId: null } });
    };
    const removeEntry = (key: string) => {
        setEditing((prev) => withoutKey(prev, key));
        const next = { ...working() };
        delete next[key];
        setWorking(next);
        send(next, { [key]: { value: null, writeId: null } });
    };
    const addEntry = () => {
        const k = newKey().trim();
        if (!k) return;
        const value = newVal();
        const next = { ...working(), [k]: value };
        setWorking(next);
        setNewKey("");
        setNewVal("");
        send(next, { [k]: { value, writeId: null } });
    };

    return (
        <div class="setting-kv-editor">
            <For each={keys()}>
                {(k) => (
                    <div class="setting-kv-row">
                        <TextInput detached class="setting-kv-key" aria-label={t("settingsControls.envName")} value={k} disabled />
                        <TextInput
                            detached
                            class="setting-kv-val"
                            aria-label={t("settingsControls.envValueOf", { name: k })}
                            value={working()[k] ?? ""}
                            onInput={(e) => updateEntry(k, e.currentTarget.value)}
                            onBlur={(e) => finishEdit(k, e.currentTarget.value)}
                        />
                        <CloseButton label={t("settingsControls.envRemove", { name: k })} tooltip={false} onClick={() => removeEntry(k)} />
                    </div>
                )}
            </For>
            <div class="setting-kv-row setting-kv-row--new">
                <TextInput
                    detached
                    class="setting-kv-key"
                    aria-label={t("settingsControls.envNewName")}
                    placeholder="KEY"
                    value={newKey()}
                    onInput={(e) => setNewKey(e.currentTarget.value)}
                />
                <TextInput
                    detached
                    class="setting-kv-val"
                    aria-label={t("settingsControls.envNewValue")}
                    placeholder={t("settingsControls.envValuePlaceholder")}
                    value={newVal()}
                    onInput={(e) => setNewVal(e.currentTarget.value)}
                    onKeyDown={(e) => { if (e.key === "Enter") addEntry(); }}
                />
                <IconButton icon="plus" tone="accent" label={t("settingsControls.envAdd")} tooltip={false} onClick={addEntry} />
            </div>
        </div>
    );
}
