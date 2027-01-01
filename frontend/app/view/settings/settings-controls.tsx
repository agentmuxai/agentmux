// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { nearestStep } from "@/app/store/window-opacity/steps";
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
    const key = id ? DESCRIPTION_KEYS.get(id)?.() : undefined;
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
    /** An inline error from the control, or why a row that isn't a setting had its last change refused; shown instead of the save failure. */
    error?: string;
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
                error={p.error ?? (failed() ? t("settings.saveFailed") : undefined)}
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
    min?: number;
    max?: number;
    step?: number;
    /** The only values offered, ascending, evenly spaced or not. Takes the place of `min`, `max` and `step`. */
    stops?: readonly number[];
    /** How the value is written beside the slider and read out; the number itself without it. */
    format?: (v: number) => string;
    value: number;
    onChange: (v: number) => void;
    /** See NumberInput: show `value` again, in place, when it did not change (a dragged value that was corrected). */
    resyncKey?: unknown;
}): JSX.Element {
    const field = useField();
    const [local, setLocal] = createSignal(p.value);
    // A write comes back late: while the slider is being moved, it must not pull the thumb back.
    let timer: ReturnType<typeof setTimeout> | null = null;
    let settling: ReturnType<typeof setTimeout> | null = null;
    createEffect(on(() => p.value, (v) => { if (timer == null && settling == null) setLocal(v); }));
    const stopTimers = () => {
        if (timer != null) clearTimeout(timer);
        if (settling != null) clearTimeout(settling);
        timer = settling = null;
    };
    onCleanup(stopTimers);
    const commit = (v: number) => {
        timer = null;
        settling = setTimeout(() => { settling = null; setLocal(p.value); }, 1000);
        p.onChange(v);
    };
    // Where the thumb sits for a value: with `stops`, at the nearest one.
    const at = (v: number) => (p.stops ? p.stops.indexOf(nearestStep(v, p.stops)) : v);
    const shown = () => p.format?.(local()) ?? String(Math.round(local() * 100) / 100);
    let input: HTMLInputElement | undefined;
    createEffect(
        on(
            () => p.resyncKey,
            () => {
                setLocal(p.value);
                if (input) input.value = String(at(p.value));
            },
            { defer: true }
        )
    );
    return (
        <div class="setting-slider">
            <input
                ref={input}
                id={field?.id}
                aria-describedby={field?.describedBy()}
                type="range"
                min={p.stops ? 0 : p.min} max={p.stops ? p.stops.length - 1 : p.max} step={p.stops ? 1 : p.step}
                value={at(local())}
                aria-valuetext={p.stops ? shown() : undefined}
                onInput={(e) => {
                    const raw = parseFloat(e.currentTarget.value);
                    const v = p.stops ? p.stops[raw] : raw;
                    setLocal(v);
                    stopTimers();
                    timer = setTimeout(() => commit(v), 180);
                }}
            />
            <span class="setting-slider-val">{shown()}</span>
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

function sameEnvMap(a: Record<string, string>, b: Record<string, string>): boolean {
    const keys = Object.keys(a);
    if (keys.length !== Object.keys(b).length) return false;
    return keys.every((key) => Object.prototype.hasOwnProperty.call(b, key) && a[key] === b[key]);
}

/** A failed write (false or rejected) clears `sent` only when no newer write has been sent since. */
function watchEnvWrite(write: unknown, seq: { current: number }, writeId: number, failed: () => void): void {
    if (typeof (write as Promise<unknown> | undefined)?.then !== "function") return;
    Promise.resolve(write).then(
        (ok) => {
            if (ok === false && seq.current === writeId) failed();
        },
        () => {
            if (seq.current === writeId) failed();
        },
    );
}

function ownEntry(map: Record<string, string>, key: string): string | undefined {
    return Object.prototype.hasOwnProperty.call(map, key) ? map[key] : undefined;
}

function withoutDraft(drafts: Record<string, string>, key: string): Record<string, string> {
    if (!Object.prototype.hasOwnProperty.call(drafts, key)) return drafts;
    const next = { ...drafts };
    delete next[key];
    return next;
}

/** Match a server map against writes still in flight; an older echo drops only itself and older maps. */
function syncEnvServer(
    server: Record<string, string>,
    mine: Record<string, string>[],
    lastServer: Record<string, string>,
): { mine: Record<string, string>[]; lastServer: Record<string, string>; forget: boolean } {
    for (let i = mine.length - 1; i >= 0; i--) {
        if (!sameEnvMap(mine[i], server)) continue;
        const latest = i === mine.length - 1;
        return { mine: latest ? [] : mine.slice(i + 1), lastServer: { ...server }, forget: latest };
    }
    if (sameEnvMap(lastServer, server)) return { mine, lastServer, forget: false };
    return { mine: [], lastServer: { ...server }, forget: true };
}

export function KeyValueEditor(p: {
    value: Record<string, string>;
    onChange: (v: Record<string, string>) => void | Promise<unknown>;
}): JSX.Element {
    const [sent, setSent] = createSignal<Record<string, string> | null>(null);
    const [drafts, setDrafts] = createSignal<Record<string, string>>({});
    const [newKey, setNewKey] = createSignal("");
    const [newVal, setNewVal] = createSignal("");
    const seq = { current: 0 };
    let mine: Record<string, string>[] = [];
    let lastServer: Record<string, string> = { ...(p.value ?? {}) };
    const forget = () => {
        mine = [];
        setSent(null);
    };

    createEffect(
        on(
            () => p.value,
            (nextValue) => {
                const synced = syncEnvServer(nextValue ?? {}, mine, lastServer);
                mine = synced.mine;
                lastServer = synced.lastServer;
                if (synced.forget) forget();
            },
            { defer: true },
        ),
    );

    const base = () => sent() ?? p.value ?? {};
    const keys = () => Object.keys(base());
    const clearDraft = (key: string) => setDrafts((prev) => withoutDraft(prev, key));
    const send = (next: Record<string, string>) => {
        mine.push(next);
        setSent(next);
        const writeId = ++seq.current;
        watchEnvWrite(p.onChange(next), seq, writeId, forget);
    };
    const finishEdit = (key: string, val: string) => {
        clearDraft(key);
        send({ ...base(), [key]: val });
    };
    const removeEntry = (key: string) => {
        clearDraft(key);
        const next = { ...base() };
        delete next[key];
        send(next);
    };
    const addEntry = () => {
        const k = newKey().trim();
        if (!k) return;
        const next = { ...base(), [k]: newVal() };
        setNewKey("");
        setNewVal("");
        send(next);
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
                            value={ownEntry(drafts(), k) ?? ownEntry(base(), k) ?? ""}
                            onInput={(e) => setDrafts((prev) => ({ ...prev, [k]: e.currentTarget.value }))}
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
