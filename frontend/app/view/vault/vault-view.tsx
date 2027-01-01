// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault pane (vault.tsx): the person's secrets, which agents use by name without
// seeing them (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5).
// Agents' requests for new entries on top, then the list (vault-list.tsx).

import { createEffect, createSignal, For, on, onCleanup, Show, type Accessor, type JSX } from "solid-js";

import { useOnResize } from "@/app/hook/useDimensions";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { OwnDetailsPin } from "./vault-details-card";
import { VaultList } from "./vault-list";
import { VaultBodyActions } from "./vault-body-actions";
import { VaultPicker } from "./vault-picker";
import { ALL_VAULTS } from "./vault-vaults";
import { VaultRequestsList } from "./vault-requests-list";
import { VaultShown } from "./vault-reveal";
import { VaultExportDialog } from "./vault-export";
import { VaultImportDialog } from "./vault-import";
import { VaultCodeAdd } from "./vault-code-add";
import { VaultEntryForm, type VaultFormTarget } from "./vault-entry-form";
import { vaultKind, type VaultPaneSection } from "./vault-kinds";
import { vaultPromptNotes } from "./vault-prompts";
import { VaultPassphraseRow } from "./vault-passphrase-row";
import { getPlatform } from "@/util/platformutil";
import type { VaultViewModel } from "./vault-model";
import {
    followVault,
    holdVaultShown,
    setVaultOnScreen,
    vaultAvailable,
    vaultError,
    vaultProblem,
    vaultEntries,
    vaultList,
    vaultRequests,
} from "./vault-store";

import "@/app/view/warden-shared/warden-manager-chrome.scss";
import "./vault-view.scss";
import { LINK_FOCUS_HOLD_MS, releasePaneFocus } from "@/util/link-focus";
import { markPlace } from "@/app/deeplinks/place-mark";
import { DiskEncryptionLine } from "@/app/element/disk-encryption-notice";

/** What may ask the person while they use the Vault, said before it does. */
function VaultPromptsNote(props: { onClose: () => void }): JSX.Element {
    return (
        <div class="vault-prompts" role="note" aria-label={t("vaultView.promptsLabel")}>
            <div class="vault-prompts-text">
                <strong>{t("vaultView.promptsLabel")}</strong>
                <ul>
                    <For each={vaultPromptNotes(getPlatform())}>{(line) => <li>{line}</li>}</For>
                    {/* Where credentials are stored, and what protects the provider sign-ins kept
                        outside the Vault: one line, the same state Settings > Devices shows. */}
                    <DiskEncryptionLine />
                </ul>
                <VaultPassphraseRow />
            </div>
            <Button tone="accent" density="compact" onClick={props.onClose}>
                {t("vaultView.gotIt")}
            </Button>
        </div>
    );
}

/** The request the Vault was opened on (from a parked agent row or the status bar), to mark in the
 *  list; the meta is cleared so a later reopen does not scroll back to it. */
/** The pending use or ask the Requests list marks: the one `openVaultAt` asked for, until a link from another program
 *  opens the pane, which shows nothing selected (deep links G4e). An entry form that is open stays. */
export function focusedRequest(model: Pick<VaultViewModel, "focusAtom" | "resetAtom" | "setMeta">): Accessor<string> {
    const [focused, setFocused] = createSignal("");
    createEffect(
        on(model.focusAtom, (id) => {
            if (!id) return;
            setFocused(id);
            model.setMeta({ "vault:focus": null });
        })
    );
    createEffect(
        on(model.resetAtom, (at) => {
            if (at === undefined) return;
            setFocused("");
            model.setMeta({ "deeplink:reset": null });
        })
    );
    return focused;
}

/** How often a shown Vault pane renews srv's note that it is on screen. The note lasts 30 s (`ON_SCREEN_MS` in
 *  srv's vault handlers), so this leaves a third of that for a slow call before the note lapses. */
export const ON_SCREEN_RENEW_MS = 20_000;

/** While shown, renews srv's note that a Vault pane is on screen every `ON_SCREEN_RENEW_MS` and clears
 *  it when hidden or closed. Notes go one at a time, so a quick hide and show can't land as show-then-clear. */
function keepOnScreenNoted(model: VaultViewModel): void {
    let sending: Promise<unknown> = Promise.resolve();
    const note = (on: boolean) => {
        sending = sending
            .then(() => setVaultOnScreen(model.blockId, on))
            .catch((e) => console.log("vault: on-screen note failed", e));
    };
    createEffect(() => {
        if (!vaultAvailable() || !model.shown()) return;
        note(true);
        const timer = setInterval(() => note(true), ON_SCREEN_RENEW_MS);
        onCleanup(() => {
            clearInterval(timer);
            note(false);
        });
    });
}

/** Opened on an entry by its link id (a deep link): its section, then its row scrolled into view. The list the pane
 *  first sees may be from before the entry was made, so an id not found there is looked for again in the list the
 *  pane's own refresh brings; the meta is cleared once the entry is found, or once that list does not have it either
 *  (the Vault then stays as it is, and the opener says the entry is gone). */
function revealLinkedEntry(model: VaultViewModel, setSection: (id: VaultPaneSection) => void, root: { current: HTMLElement | null }): void {
    let looked = 0;
    // The row shown, while its mark lasts: a refresh of the list re-creates the rows, and the new one is marked again.
    let shown: { id: string; focus: boolean; row: HTMLElement | null; until: number } | null = null;
    const mark = (at: NonNullable<typeof shown>) =>
        requestAnimationFrame(() => {
            const row = root.current?.querySelector<HTMLElement>(`[data-entry="${CSS.escape(at.id)}"]`) ?? null;
            if (!row || row === at.row) return;
            // The person's open had the row focused: a row re-created under the caret takes it back (link-focus.ts F3).
            const lost = !at.row || document.activeElement === document.body || document.activeElement?.id === `${model.blockId}-dummy-focus`;
            at.row = row;
            markPlace(row, { focus: at.focus && lost });
        });
    // Re-mark when what the list shows changes under the row: a refresh re-creates it, and making
    // room for it (its Vault, its section) reaches this pane as meta that lands a round-trip after
    // the ask — a mark attempted before it lands finds no row, so the landing itself re-marks.
    createEffect(
        on([vaultEntries, model.vaultAtom, model.sectionAsked], () => {
            if (shown && Date.now() < shown.until) mark(shown);
        })
    );
    createEffect(
        on([model.entryLinkAtom, vaultEntries], ([link, entries]) => {
            if (!link) {
                looked = 0;
                return;
            }
            if (!entries) return;
            const entry = entries.find((e) => e.link_id === link);
            if (!entry && ++looked < 2) return;
            looked = 0;
            const focus = model.entryLinkFocusAtom();
            model.setMeta({ "vault:entry-link": null, "deeplink:focus": null });
            // A link to an entry no longer here: the pane's default focus is as before (link-focus.ts F5).
            if (!entry) return releasePaneFocus(model.blockId);
            setSection(entry.section as VaultPaneSection);
            // The list makes room for the row (its Vault, and no narrowing filter), or it is not there to mark.
            model.askReveal(entry.id);
            shown = { id: entry.id, focus, row: null, until: Date.now() + LINK_FOCUS_HOLD_MS };
            mark(shown);
        })
    );
}

export function VaultView(props: { model: VaultViewModel }): JSX.Element {
    const model = props.model;
    // Names the section the list opens and scrolls to (vault-list.tsx).
    const setSection = (id: VaultPaneSection) => model.setMeta({ "vault:section": id });
    const [form, setForm] = createSignal<VaultFormTarget | null>(null);
    // The Vault the lists are narrowed to; all of them when none is chosen or the chosen one is gone.
    const vault = () => (vaultList().some((v) => v.id === model.vaultAtom()) ? model.vaultAtom() : ALL_VAULTS);

    const fill = (r: VaultRequest) => {
        const kind = vaultKind(r.kind);
        if (kind) setSection(kind.section);
        setForm({ mode: "new", section: kind?.section ?? "personal", request: r });
    };

    // Only while shown: the list decrypts every entry, which can make the OS ask for the Vault key,
    // so a Vault that is hidden (another tab) or closed never reads it.
    createEffect(() => {
        if (!vaultAvailable() || !model.shown()) return;
        followVault();
        onCleanup(holdVaultShown());
    });

    keepOnScreenNoted(model);

    // The pane's own width decides whether the header keeps its buttons, never the window's.
    const container: { current: HTMLDivElement | null } = { current: null };
    useOnResize(container, (rect) => model.setWidth(rect.width));
    revealLinkedEntry(model, setSection, container);

    const focused = focusedRequest(model);

    // Opened from an agent's request prompt: open its form once the request is known.
    createEffect(
        on([model.requestAtom, vaultRequests], ([id, list]) => {
            if (!id) return;
            const r = list.find((x) => x.id === id);
            if (!r) return;
            model.setMeta({ "vault:request": null });
            fill(r);
        })
    );

    return (
        // data-agent-hidden: agents' UI captures and queries leave the Vault out. VaultShown
        // lets an open Reveal close when the Vault stops being shown.
        <VaultShown.Provider value={model.shown}>
        <div class="vault-container" data-agent-hidden="vault" ref={(el) => (container.current = el)}>
            <div class="vault-view" style={{ zoom: model.zoomAtom() }}>
                {/* Shown, with everything else hidden, below the smallest width the Vault supports (vault-view.scss). */}
                <div class="vault-too-narrow" role="status">
                    {t("vault.tooNarrow")}
                </div>
                <Show
                    when={vaultAvailable()}
                    fallback={<div class="warden-section-stub vault-unavailable">{t("vaultView.needsDesktop")}</div>}
                >
                    <div class="vault-scroll">
                    {/* First: an agent's request waits for the person, the intro doesn't. */}
                    <VaultRequestsList onFill={fill} focused={focused} />
                    <Show when={model.promptsOpen()}>
                        <VaultPromptsNote onClose={() => model.setMeta({ "vault:prompts-read": true })} />
                    </Show>
                    <VaultPicker
                        value={vault()}
                        onChange={(id) => model.setMeta({ "vault:vault": id || null })}
                        extra={<VaultBodyActions model={model} />}
                    />
                    <Show when={vaultError() ?? vaultProblem()}>
                        <div class="warden-manager-error vault-problem" role="alert">
                            ⚠ {vaultError() ?? vaultProblem()}
                        </div>
                    </Show>
                    <Show when={model.codes()}>
                        <VaultCodeAdd onDone={() => model.openCodes(false)} />
                    </Show>
                    <OwnDetailsPin>
                        <VaultList model={model} vault={vault()} onShowVault={(id) => model.setMeta({ "vault:vault": id || null })} />
                    </OwnDetailsPin>
                    <Show when={form()}>{(target) => <VaultEntryForm target={target()} onClose={() => setForm(null)} />}</Show>
                    <Show when={model.transfer() === "export"}>
                        <VaultExportDialog onClose={() => model.openTransfer(null)} />
                    </Show>
                    <Show when={model.transfer() === "import"}>
                        <VaultImportDialog into={vault() || undefined} onClose={() => model.openTransfer(null)} />
                    </Show>
                    </div>
                </Show>
            </div>
        </div>
        </VaultShown.Provider>
    );
}

VaultView.displayName = "VaultView";
