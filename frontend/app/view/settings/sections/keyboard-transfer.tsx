// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Import and export in Settings → Keyboard shortcuts (docs/specs/SPEC_KEYBOARD_SHORTCUTS_SETTINGS_2026_11_06.md §9):
// Export copies the `keybindings` array; Import takes pasted text, says what it would change, and merges it or
// replaces the setting with it. The rules are in keyboard-transfer-state.ts.

import { t } from "@/app/i18n/i18n";
import { createEffect, createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button, TextArea } from "@/app/element/ui";
import { writeText } from "@/util/clipboard";
import { isLinux } from "@/util/platformutil";
import type { KeyboardEdit } from "./keyboard-section-parts";
import { exportText, mergeImport, parseImport, previewImport, previewText } from "./keyboard-transfer-state";

/** The pasted text and what importing it would do, with the buttons that do it. */
function ImportPanel(p: { edit: KeyboardEdit; onDone: (note: string) => void; onCancel: () => void }): JSX.Element {
    const [text, setText] = createSignal("");
    const [confirming, setConfirming] = createSignal(false);
    const parsed = createMemo(() => (text().trim() ? parseImport(text()) : null));
    const preview = createMemo(() => {
        const r = parsed();
        return r && "entries" in r ? previewImport(p.edit.entries(), r.entries) : null;
    });
    const imported = (usable: unknown[], next: unknown[]) => {
        p.edit.save(next);
        p.onDone(t("settingsTransfer.imported", { count: usable.length }));
    };
    return (
        <div class="kb-import" role="group" aria-label={t("settingsTransfer.importAria")}>
            <TextArea
                mono
                rows={6}
                aria-label={t("settingsTransfer.importFieldAria")}
                placeholder={t("settingsTransfer.importPlaceholder")}
                value={text()}
                onInput={(e) => {
                    setConfirming(false);
                    setText(e.currentTarget.value);
                }}
            />
            <p class="kb-import-preview" role="status" aria-live="polite">
                <Show when={parsed()}>{(parsed() as { error?: string }).error ?? (preview() ? previewText(preview()!) : "")}</Show>
            </p>
            <Show when={preview() && preview()!.unusable.length > 0}>
                <ul class="kb-import-unusable" role="list">
                    <For each={preview()!.unusable.slice(0, 5)}>{(u) => <li>{t("settingsTransfer.entryIssue", { n: String(u.index + 1), message: u.message })}</li>}</For>
                </ul>
            </Show>
            <div class="kb-import-actions">
                <Button tone="accent" disabled={!preview() || preview()!.usable.length === 0} onClick={() => imported(preview()!.usable, mergeImport(p.edit.entries(), preview()!.usable))}>
                    {t("settingsTransfer.merge")}
                </Button>
                <Button
                    tone={confirming() ? "danger" : undefined}
                    disabled={!preview() || preview()!.usable.length === 0}
                    onClick={() => (confirming() ? imported(preview()!.usable, preview()!.usable) : setConfirming(true))}
                    onBlur={() => setConfirming(false)}
                >
                    {confirming() ? t("settingsTransfer.replaceAllConfirm") : t("settingsTransfer.replaceAll")}
                </Button>
                <Button onClick={p.onCancel}>{t("settingsTransfer.cancel")}</Button>
            </div>
        </div>
    );
}

/** Export and Import, and what they last did. */
export function KeyboardTransfer(p: { edit: KeyboardEdit }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const [note, setNote] = createSignal("");
    // The text itself, when the clipboard did not take it (Linux with none of wl-copy, xclip or xsel, and no copy the page
    // may make): shown selected so the person can copy it by hand, which needs no tool.
    const [manual, setManual] = createSignal<string | null>(null);
    let manualBox: HTMLTextAreaElement | undefined;
    createEffect(() => {
        if (manual() == null) return;
        manualBox?.focus();
        manualBox?.select();
    });
    const exportNow = () => {
        const entries = p.edit.entries();
        setManual(null);
        if (entries.length === 0) return setNote(t("settingsTransfer.nothingToExport"));
        const text = exportText(entries);
        void writeText(text).then(
            () => setNote(t("settingsTransfer.copied", { count: entries.length })),
            () => {
                setManual(text);
                // The clipboard is the page's computer's; only Linux needs a tool installed for it.
                const failed = isLinux() ? "settingsTransfer.copyFailed.linux" : "settingsTransfer.copyFailed";
                setNote(t(failed, { count: entries.length }));
            }
        );
    };
    return (
        <>
            <Button onClick={exportNow}>{t("settingsTransfer.export")}</Button>
            <Button
                aria-expanded={open()}
                onClick={() => {
                    setNote("");
                    setOpen(!open());
                }}
            >
                {t("settingsTransfer.import")}
            </Button>
            <span class="kb-transfer-note" role="status" aria-live="polite">
                {note()}
            </span>
            <Show when={manual() != null}>
                <TextArea ref={manualBox} mono readOnly rows={6} aria-label={t("settingsTransfer.exportedAria")} value={manual() ?? ""} />
            </Show>
            <Show when={open()}>
                <ImportPanel
                    edit={p.edit}
                    onDone={(n) => {
                        setOpen(false);
                        setNote(n);
                    }}
                    onCancel={() => setOpen(false)}
                />
            </Show>
        </>
    );
}
