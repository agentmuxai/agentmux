// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { createMemo, createSignal, type Accessor } from "solid-js";
import { chromeZoomAtom } from "@/app/store/chrome-zoom";
import { readZoom } from "@/app/store/zoom-factor";
import { hasSection } from "@/app/store/pane-sections";
import { VAULT_SECTIONS, type VaultPaneSection } from "./vault-kinds";

/**
 * Below this many pixels of pane width (at chrome zoom 1) the header cannot hold the title and the
 * Import, Export and note buttons without scrolling sideways, so the buttons move into the pane.
 */
export const NARROW_PX = 500;

/** The Vault's state behind its native pane tab (vault.tsx). */
export class VaultViewModel {
    viewType = "vault";
    blockId: string;
    setMeta: (patch: Record<string, unknown>) => void;
    zoomAtom: Accessor<number>;
    /** The section the pane was asked to open and scroll to (vault-list.tsx): the meta's own value, not the pane's default
     *  when it names none, so asking for the default section is a request like any other. */
    sectionAsked: Accessor<VaultPaneSection | undefined>;
    /** The Vault the lists are narrowed to (its id), meta-backed; empty for all of them. */
    vaultAtom: Accessor<string>;
    /** An agent's request to fill in, set when the request's prompt opens the Vault. */
    requestAtom: Accessor<string>;
    /** A pending use or ask to show in the Requests list, set by openVaultAt. */
    focusAtom: Accessor<string>;
    /** An entry to show, by its opaque link id: set by a deep link (`agentmux://vault/entry/<link id>`). */
    entryLinkAtom: Accessor<string>;
    /** An entry the list should make room for (a linked entry's reveal): switching to its Vault and
     *  clearing the filter and Expiring-soon narrowing, so its row can be shown and marked. The nonce
     *  makes asking twice for the same entry show it twice. */
    revealAtom: Accessor<{ entryId: string; at: number } | null>;
    askReveal: (entryId: string) => void;
    /** The time a link from another program opened the pane: it shows nothing selected (deep links G4e). One-shot. */
    resetAtom: Accessor<number | undefined>;
    /** The person's own click asked for the linked entry, so its row takes focus (G13). */
    entryLinkFocusAtom: Accessor<boolean>;
    /** Whether the pane is on screen (its tab active, its window shown). */
    shown: Accessor<boolean>;
    /** The note on what may ask the person: open until they dismiss it. */
    promptsOpen: Accessor<boolean>;
    /** The export or import dialog, opened from the header. */
    transfer: Accessor<"export" | "import" | null>;
    openTransfer: (which: "export" | "import" | null) => void;
    /** The "Add one-time code" panel, opened from the header. */
    codes: Accessor<boolean>;
    openCodes: (open: boolean) => void;
    /** The pane's width as the view last saw it, for the header's fit (the header is drawn at the chrome zoom, the pane is not). */
    setWidth: (px: number) => void;
    /** The header has no room for its own buttons: they sit in the pane instead. */
    narrow: Accessor<boolean>;

    constructor(ctx: PaneTabHostContext) {
        this.blockId = ctx.blockId;
        this.shown = createMemo(() => (ctx.visibility?.() ?? "active") === "active");
        this.setMeta = (patch) => void ctx.setMeta(patch);
        const meta = ctx.meta;
        this.zoomAtom = createMemo<number>(() => readZoom(meta()));
        this.sectionAsked = createMemo<VaultPaneSection | undefined>(() => {
            const s = meta()?.["vault:section"];
            // Review is data-dependent and intentionally absent from static section navigation, but notices may still ask
            // the Vault to reveal it after its async review load.
            return hasSection(VAULT_SECTIONS, s) || s === "review" ? (s as VaultPaneSection) : undefined;
        });
        this.vaultAtom = createMemo<string>(() => {
            const v = meta()?.["vault:vault"];
            return typeof v === "string" ? v : "";
        });
        this.requestAtom = createMemo<string>(() => {
            const r = meta()?.["vault:request"];
            return typeof r === "string" ? r : "";
        });
        this.focusAtom = createMemo<string>(() => {
            const f = meta()?.["vault:focus"];
            return typeof f === "string" ? f : "";
        });
        this.entryLinkFocusAtom = createMemo<boolean>(() => meta()?.["deeplink:focus"] === true);
        this.resetAtom = createMemo<number | undefined>(() => {
            const r = meta()?.["deeplink:reset"];
            return typeof r === "number" ? r : undefined;
        });
        this.entryLinkAtom = createMemo<string>(() => {
            const l = meta()?.["vault:entry-link"];
            return typeof l === "string" ? l : "";
        });
        const [reveal, setReveal] = createSignal<{ entryId: string; at: number } | null>(null);
        this.revealAtom = reveal;
        let revealCount = 0;
        this.askReveal = (entryId) => setReveal({ entryId, at: ++revealCount });
        this.promptsOpen = createMemo<boolean>(() => meta()?.["vault:prompts-read"] !== true);
        const [transfer, setTransfer] = createSignal<"export" | "import" | null>(null);
        this.transfer = transfer;
        this.openTransfer = setTransfer;
        const [codes, setCodes] = createSignal(false);
        this.codes = codes;
        this.openCodes = setCodes;
        // Unknown until the view has been laid out: the full header, as before.
        const [width, setWidth] = createSignal(Infinity);
        this.setWidth = setWidth;
        this.narrow = createMemo(() => width() < NARROW_PX * chromeZoomAtom());
    }
}
