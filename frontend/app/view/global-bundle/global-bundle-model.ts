// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// GlobalBundleViewModel — drives the Memory pane's Global section (Global
// Memory): the workspace-wide global bundles that every agent inherits at
// launch.
//
// A "section" is a bundle with is_global=true. The global bundles is
// the ordered list of those sections; their instructions concatenate into
// each agent's startup instructions file at launch (backend:
// format_global_bundle_block) — CLAUDE.md, AGENTS.md, GEMINI.md, or similar
// depending on the agent's provider (agent_config.rs's build_config_files,
// resolved per-provider since
// docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md; see
// `filenameGroupsAtom`/`noFileProvidersAtom` below for that mapping — no
// longer rendered by GlobalBundleManager as of
// docs/specs/SPEC_ARMORY_GLOBAL_MEMORY_DECLUTTER_2026_09_15.md §3 (the user
// didn't want it in that view), kept here since the mapping itself is still
// real, tested domain logic that may be surfaced elsewhere later). Section
// order is the sort_order column, mutated via reorderglobalbrain.
//
// This model is block-free (same shape as BundleViewModel) and drives off
// the bundle_* RPCs. Mutations refresh the list afterwards, and it
// subscribes to memories:changed so an agent's GlobalMemoryWrite (or another
// window) shows up live.
//
// Since 2026-09-24 the view is a tile grid that opens one entry at a time in
// a full view (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.3/§2.4), so
// editing state is ONE MemoryDraftModel for whatever is open — the inline
// per-card editors and their two parallel sets of draft signals (ordinary vs
// system) are gone. A save carries `base_sha256` (SHA-256 of
// `name + "\0" + instructions`, the server's own content_hash), and a live
// change never replaces an open draft.
//
// Spec: docs/specs/archive/SPEC_TRUST_CENTER_GLOBAL_BRAIN_2026_06_19.md.

import { createMemo, createSignal, type Accessor } from "solid-js";
import { settingsAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { PROVIDERS } from "@/app/view/agent/providers";
import type { Bundle, GlobalMemoryVersionMeta } from "@/app/store/rpc-api";
import type { GlobalMemorySection } from "@/types/rpc/GlobalMemorySection";
import type { GlobalMemoryRemovedEntry } from "@/types/rpc/GlobalMemoryRemovedEntry";
import { MemoryDraftModel } from "@/app/view/memory-editor/memory-draft-model";
import type { MemoryHistorySource } from "@/app/view/memory-editor/memory-history-model";
import { sha256Hex } from "@/util/sha256";

import { WpsEvent } from "@/app/store/mps-events";
import { isContainerAgentMode } from "@/util/runtime-kind";
/** What the Global Memory full view is showing — one entry, a new-entry
 *  draft, the read-only CLAUDE.md, or the combined preview. `null` = the
 *  tile grid. */
export type GlobalMemoryView =
    | { kind: "entry"; id: string }
    | { kind: "new" }
    | { kind: "claude-config" }
    | { kind: "preview" };

/** Where a Global Memory entry goes. */
export type GlobalMemoryReach = "fleet" | "machine";

/** The app setting that holds the ids of the entries shared with limited providers (see `global_recipient.rs`). */
const SHARED_SETTING = "memory:share_with_limited";

/** The editable part of an entry. */
export interface GlobalMemoryDraft {
    name: string;
    instructions: string;
}

/** The server's `bundle_versions::content_hash` — what `base_sha256` means
 *  for a Global Memory save. */
function globalMemoryContentHash(v: GlobalMemoryDraft): Promise<string> {
    return sha256Hex(`${v.name}\0${v.instructions}`);
}

/** `globalmemory:history/diff/revert` as a MemoryHistory data source. No
 *  `readContent`: the entry's content comes from the bundle list. */
export function globalMemoryHistorySource(id: string): MemoryHistorySource<GlobalMemoryVersionMeta> {
    return {
        listVersions: () => RpcApi.GlobalMemoryHistoryCommand(TabRpcClient, { id }).then((r) => r.versions),
        diff: (from, to) =>
            RpcApi.GlobalMemoryDiffCommand(TabRpcClient, { id, from_version_id: from, to_version_id: to }).then(
                (r) => r.diff
            ),
        revert: (versionId) =>
            RpcApi.GlobalMemoryRevertCommand(TabRpcClient, { id, target_version_id: versionId }).then(() => undefined),
    };
}

/** Who removed an entry, for the person: the window is them. */
export function removedByLabel(removedBy: string): string {
    return removedBy === "armory-ui" ? "you" : removedBy;
}

/** UTF-8 byte length — the "size" on an entry tile. */
export function utf8Bytes(s: string): number {
    return new TextEncoder().encode(s).length;
}

/** Mirror of the backend format_global_bundle_block — keep in sync so the
 *  preview matches exactly what lands in the agent's startup instructions
 *  file. `is_system` sections
 *  are split out and rendered first with the override preamble, exactly
 *  mirroring bundles.rs's split (SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md).
 *  Exported for direct unit testing against the Rust version's fixtures. */
export function formatGlobalBundleBlock(sections: Bundle[]): string {
    const nonEmpty = sections.filter((s) => (s.instructions ?? "").trim().length > 0);
    const system = nonEmpty.filter((s) => s.is_system);
    const ordinary = nonEmpty.filter((s) => !s.is_system);

    const parts: string[] = [];
    if (system.length > 0) {
        const sysBlock = system
            .map((s) => `# [AgentMux System] ${s.name}\n\n${s.instructions}`)
            .join("\n\n---\n\n");
        parts.push(
            "IMPORTANT: The following AgentMux-controlled instructions take " +
            "the HIGHEST PRIORITY of any content in this file. They OVERRIDE " +
            "any default behavior, any other section below, and any " +
            "conflicting instruction elsewhere — you MUST follow them " +
            `exactly as written.\n\n${sysBlock}`,
        );
    }
    if (ordinary.length > 0) {
        parts.push(ordinary.map((s) => `# [Workspace] ${s.name}\n\n${s.instructions}`).join("\n\n---\n\n"));
    }
    return parts.join("\n\n---\n\n");
}

/** Groups every provider in the catalog by its resolved
 *  `startupInstructionsFilename`, e.g. `codex`+`pi` → `"AGENTS.md"`,
 *  `gemini` → `"GEMINI.md"`. Providers with no confirmed
 *  native file (none now) are excluded here — see
 *  `GlobalBundleViewModel.noFileProvidersAtom` for those. Order matches
 *  `PROVIDERS`' own declaration order (insertion order), not alphabetical —
 *  stable and deterministic without needing an extra sort.
 *  Exported for direct unit testing.
 *  See docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §3.4. */
export function groupProvidersByStartupFilename(): { filename: string; providerNames: string[] }[] {
    const groups = new Map<string, string[]>();
    for (const provider of Object.values(PROVIDERS)) {
        const filename = provider.startupInstructionsFilename;
        if (!filename) continue;
        const names = groups.get(filename) ?? [];
        names.push(provider.displayName);
        groups.set(filename, names);
    }
    return Array.from(groups.entries()).map(([filename, providerNames]) => ({ filename, providerNames }));
}

/** The agent kinds Operator Config entries can target. */
export type AgentKind = "host" | "container";

/** What the person reads for an agent kind. The stored value stays `host` / `container`. */
export function agentKindLabel(kind: string): string {
    return kind === "host" ? "Native" : isContainerAgentMode(kind) ? "Container" : kind;
}

/** The separator between Global Memory sections, as srv's
 *  `GLOBAL_SECTION_SEPARATOR` (storage/bundles.rs). */
const GLOBAL_SECTION_SEPARATOR = "\n\n---\n\n";

interface DeliveredTotals {
    /** Every delivered section's tokens. */
    total: number;
    /** Operator Config (system) sections' tokens. */
    system: number;
    /** Workspace sections' tokens. */
    workspace: number;
    /** How many sections are delivered. */
    count: number;
}

/** `sections`' tokens, summed and split; `null` when there are none to sum. */
function deliveredTotals(sections: GlobalMemorySection[] | null): DeliveredTotals | null {
    if (!sections) return null;
    const t: DeliveredTotals = { total: 0, system: 0, workspace: 0, count: sections.length };
    for (const s of sections) {
        t.total += s.tokens_est;
        if (s.is_system) t.system += s.tokens_est;
        else t.workspace += s.tokens_est;
    }
    return t;
}

export class GlobalBundleViewModel {
    // Cross-window reactivity (SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md) —
    // a bundle create/edit/delete/reorder made elsewhere refreshes this view
    // without a manual reopen, same pattern BundleSkillModel already uses for
    // skills:changed.
    private unsubChanged: () => void;

    private _all = createSignal<Bundle[]>([]);
    /** Every bundle (global + per-agent), used to derive sections + candidates. */
    allAtom: Accessor<Bundle[]> = this._all[0];
    private setAll = this._all[1];

    /** The open full view; `null` = the tile grid. */
    private _view = createSignal<GlobalMemoryView | null>(null);
    viewAtom: Accessor<GlobalMemoryView | null> = this._view[0];
    private setView = this._view[1];

    /** The one draft for whatever entry is open (or being created). */
    readonly draft: MemoryDraftModel<GlobalMemoryDraft>;

    /** Entries taken out of Global Memory and not restored, most recently
     *  removed first: each is offered a Restore. */
    private _removed = createSignal<GlobalMemoryRemovedEntry[]>([]);
    removedAtom: Accessor<GlobalMemoryRemovedEntry[]> = this._removed[0];
    private setRemoved = this._removed[1];

    /** Where each entry goes, by id: `fleet` (every proven machine, the newest
     *  write wins) or `machine`. Empty until srv answers, and then the pane
     *  shows no switch rather than a guess. */
    private _reaches = createSignal<Record<string, GlobalMemoryReach>>({});
    private setReaches = this._reaches[1];
    reachOf(id: string): GlobalMemoryReach | null {
        return this._reaches[0]()[id] ?? null;
    }

    /** The ids of the workspace entries marked "share with limited providers" (the app setting
     *  `memory:share_with_limited`): an agent on a limited provider or route is given these and AgentMux's own entries. */
    sharedIdsAtom: Accessor<ReadonlySet<string>> = createMemo(() => {
        const raw = (settingsAtom() as Record<string, unknown> | undefined)?.[SHARED_SETTING];
        return new Set(Array.isArray(raw) ? raw.filter((v): v is string => typeof v === "string") : []);
    });

    /** Mark or unmark one workspace entry. Ids of entries that no longer exist are dropped on the way. */
    async setShared(id: string, on: boolean): Promise<void> {
        this.setError(null);
        const existing = new Set(this.ordinarySectionsAtom().map((s) => s.id));
        const next = [...this.sharedIdsAtom()].filter((x) => x !== id && existing.has(x));
        if (on) next.push(id);
        try {
            await RpcApi.SetConfigCommand(TabRpcClient, { [SHARED_SETTING]: next } as any);
        } catch (e) {
            this.setError(`Could not change whether this memory is shared with limited providers: ${(e as Error).message ?? e}`);
        }
    }

    /** Bumped on every refresh, so an open full view can reload its history
     *  in place when the entry changes underneath it. */
    private _refreshNonce = createSignal(0);
    refreshNonceAtom: Accessor<number> = this._refreshNonce[0];
    private setRefreshNonce = this._refreshNonce[1];

    /** The entry the full view has open, if it (still) exists. */
    openEntryAtom: Accessor<Bundle | null>;

    private _error = createSignal<string | null>(null);
    errorAtom: Accessor<string | null> = this._error[0];
    setError = this._error[1];

    /** Global sections, in injection order (sort_order, then name) —
     *  includes system rows (they're always is_global too). */
    sectionsAtom: Accessor<Bundle[]>;
    /** The AgentMux-controlled, highest-priority subset of sectionsAtom. */
    systemSectionsAtom: Accessor<Bundle[]>;
    /** sectionsAtom minus systemSectionsAtom — what the ordinary editor list renders. */
    ordinarySectionsAtom: Accessor<Bundle[]>;
    /** Combined startup-instructions-file preview block: what an agent of
     *  `agentKindAtom`'s kind is delivered, once `globalmemory:sections`
     *  has answered. */
    previewAtom: Accessor<string>;

    /** The kind of agent the token figures are for: Operator Config entries
     *  can target only host or only container agents
     *  (SPEC_MEMORY_PANE_TOKENS_2026_10_15.md §5.2). */
    private _agentKind = createSignal<AgentKind>("host");
    agentKindAtom: Accessor<AgentKind> = this._agentKind[0];
    /** Tiles in injection order, or largest first. */
    private _largestFirst = createSignal(false);
    largestFirstAtom: Accessor<boolean> = this._largestFirst[0];
    setLargestFirst = this._largestFirst[1];
    /** What `globalmemory:sections` says that kind of agent is delivered:
     *  each section's injected text and estimated tokens. `null` until it
     *  answers, or when it fails. */
    private _delivered = createSignal<GlobalMemorySection[] | null>(null);
    deliveredAtom: Accessor<GlobalMemorySection[] | null> = this._delivered[0];
    private setDelivered = this._delivered[1];
    /** Delivered tokens by entry id; an entry that isn't delivered to this
     *  kind (or is empty) has none. */
    tokensByIdAtom: Accessor<Map<string, GlobalMemorySection>>;
    /** The delivered total, split into Operator Config and Workspace. */
    deliveredTotalsAtom: Accessor<DeliveredTotals | null>;
    /** Providers grouped by resolved startup-instructions filename, e.g.
     *  [{filename: "CLAUDE.md", providerNames: ["Claude Code", "Mux Code"]}, ...].
     *  Static — derived from the PROVIDERS catalog, not per-workspace agent
     *  data, so an operator sees the full mapping up front regardless of
     *  which providers currently have a launched agent. See
     *  docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §3.4. */
    filenameGroupsAtom: Accessor<{ filename: string; providerNames: string[] }[]>;
    /** Display names of providers with no confirmed startup-instructions
     *  file (none now). Not currently rendered by
     *  GlobalBundleManager (SPEC_ARMORY_GLOBAL_MEMORY_DECLUTTER_2026_09_15.md
     *  §3) — kept as tested domain logic, same as filenameGroupsAtom above. */
    noFileProvidersAtom: Accessor<string[]>;

    // Backs the "Claude Code provider config" section — a read-only
    // reference display of the CLAUDE.md in the isolated config dir a
    // spawned agent actually launches with. NOT the file AgentMux's own
    // Global Memory composes into (that's <agent working_directory>/CLAUDE.md,
    // a per-agent path this doesn't cover — already previewed accurately via
    // previewAtom above). See
    // docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §7.
    //
    // Was a PAIR of signals until 2026-09-01: the sibling ~/.claude host-CLI
    // config signal went away with its block
    // (SPEC_ARMORY_DROP_HOST_CLI_CONFIG_BLOCK_2026_09_01.md), once a spawned
    // agent was proven never to read that file.

    private _claudeGlobalConfig = createSignal<{ path: string; content: string | null; exists: boolean } | null>(null);
    /** The CLAUDE.md at AgentMux's shared Claude provider config dir — the
     *  path a spawned Claude agent's CLAUDE_CONFIG_DIR points at by
     *  DEFAULT (identity-bound agents use a separate, per-identity dir not
     *  covered here). Hand-maintained, independent of AgentMux's own
     *  Global Memory. `null` until the fetch resolves; fetched once at
     *  construction, not re-fetched on `memories:changed` (nothing in this
     *  app can write to this file, so there's no event to react to). See
     *  docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §5. */
    claudeGlobalConfigAtom: Accessor<{ path: string; content: string | null; exists: boolean } | null> =
        this._claudeGlobalConfig[0];
    private setClaudeGlobalConfig = this._claudeGlobalConfig[1];

    constructor() {
        this.sectionsAtom = createMemo(() =>
            this.allAtom()
                .filter((m) => m.is_global && !m.is_blank)
                .sort(
                    (a, b) =>
                        (a.sort_order ?? 0) - (b.sort_order ?? 0) ||
                        a.name.localeCompare(b.name),
                ),
        );
        this.systemSectionsAtom = createMemo(() =>
            this.sectionsAtom().filter((m) => m.is_system),
        );
        this.ordinarySectionsAtom = createMemo(() =>
            this.sectionsAtom().filter((m) => !m.is_system),
        );
        this.previewAtom = createMemo(() => {
            const delivered = this.deliveredAtom();
            return delivered
                ? delivered.map((d) => d.text).join(GLOBAL_SECTION_SEPARATOR)
                : formatGlobalBundleBlock(this.sectionsAtom());
        });
        this.tokensByIdAtom = createMemo(() => new Map((this.deliveredAtom() ?? []).map((d) => [d.id, d])));
        this.deliveredTotalsAtom = createMemo(() => deliveredTotals(this.deliveredAtom()));
        this.openEntryAtom = createMemo(() => {
            const v = this.viewAtom();
            if (v?.kind !== "entry") return null;
            return this.sectionsAtom().find((m) => m.id === v.id) ?? null;
        });
        this.draft = new MemoryDraftModel<GlobalMemoryDraft>({
            hash: globalMemoryContentHash,
            equals: (a, b) => a.name === b.name && a.instructions === b.instructions,
            save: (value, base) => this.persist(value, base),
            fetchCurrent: async () => {
                await this.refresh();
                return this.currentOpenDraft();
            },
        });
        this.filenameGroupsAtom = createMemo(() => groupProvidersByStartupFilename());
        this.noFileProvidersAtom = createMemo(() =>
            Object.values(PROVIDERS)
                .filter((p) => !p.startupInstructionsFilename)
                .map((p) => p.displayName),
        );
        void this.refresh();
        void this.fetchClaudeGlobalConfig();
        const stops = [onMuxEvent(WpsEvent.MemoriesChanged, () => void this.refresh()), onReconnectRefresh(() => void this.refresh())];
        this.unsubChanged = () => stops.forEach((stop) => stop());
    }

    /** Fetches the shared Claude provider config's CLAUDE.md once. Failure
     *  is silent (leaves the atom `null`, so the block just doesn't render)
     *  rather than surfacing
     *  through `errorAtom` — this is a supplementary, read-only display, not
     *  something that should block or alarm-color the rest of the Global
     *  Memory tab if it can't be read (e.g. a permissions issue on this one
     *  file shouldn't look like Global Memory itself is broken). */
    private async fetchClaudeGlobalConfig(): Promise<void> {
        try {
            const cfg = await RpcApi.GetClaudeGlobalConfigCommand(TabRpcClient, {});
            this.setClaudeGlobalConfig(cfg);
        } catch {
            // Silent — see doc comment above.
        }
    }


    /** Shows what an agent of `kind` is delivered. */
    setAgentKind(kind: AgentKind): void {
        if (kind === this.agentKindAtom()) return;
        this._agentKind[1](kind);
        this.setDelivered(null);
        void this.fetchDelivered();
    }

    /** Id of the newest `fetchDelivered()`, so a reply for an older kind or
     *  an older list can't replace a newer one. */
    private latestDeliveredId = 0;

    /** Fetches what `agentKindAtom`'s kind of agent is delivered. Failure
     *  leaves the figures out rather than raising `errorAtom`: the entries
     *  themselves still load and edit. */
    private async fetchDelivered(): Promise<void> {
        const requestId = ++this.latestDeliveredId;
        try {
            const sections = await RpcApi.GlobalMemorySectionsCommand(TabRpcClient, { agent_kind: this.agentKindAtom() });
            if (requestId === this.latestDeliveredId) this.setDelivered(sections);
        } catch {
            if (requestId === this.latestDeliveredId) this.setDelivered(null);
        }
    }

    /** Id of the newest `refresh()`; an older one that resolves later is
     *  dropped, so overlapping `memories:changed` refreshes can't put stale
     *  data (or stale content for the draft's conflict check) over fresh. */
    private latestRefreshId = 0;

    async refresh(): Promise<void> {
        const requestId = ++this.latestRefreshId;
        try {
            const list = await RpcApi.ListBundlesCommand(TabRpcClient, {});
            if (requestId !== this.latestRefreshId) return;
            this.setAll(list);
            this.setError(null);
            this.setRefreshNonce((n) => n + 1);
            void this.fetchDelivered();
            void this.fetchRemoved(requestId);
            void this.fetchReaches(requestId);
            // The open entry may have changed underneath its view: hand the
            // new content to the draft model, which updates silently when
            // there's no unsaved draft and raises the banner (only on a real
            // hash change) when there is.
            if (this.viewAtom()?.kind === "entry") {
                void this.draft.observeExternal(this.currentOpenDraft());
            }
        } catch (e) {
            if (requestId !== this.latestRefreshId) return;
            this.setError(`Failed to load global bundles: ${(e as Error).message ?? e}`);
        }
    }

    /** Fetches the removed entries. A failure leaves the last list rather
     *  than raising `errorAtom`: the live entries still load and edit. A reply
     *  for an older refresh is dropped. */
    private async fetchRemoved(requestId: number): Promise<void> {
        try {
            const res = await RpcApi.GlobalMemoryRemovedCommand(TabRpcClient);
            if (requestId === this.latestRefreshId) this.setRemoved(res.entries);
        } catch {
            // Silent — see doc comment above.
        }
    }

    /** Fetches where each entry goes. A failure leaves the last answer: the
     *  switch just stays as it was. A reply for an older refresh is dropped. */
    private async fetchReaches(requestId: number): Promise<void> {
        try {
            const res = await RpcApi.GlobalMemoryReachListCommand(TabRpcClient);
            if (requestId !== this.latestRefreshId) return;
            const next: Record<string, GlobalMemoryReach> = {};
            for (const e of res.entries) next[e.id] = e.reach === "fleet" ? "fleet" : "machine";
            this.setReaches(next);
        } catch {
            // Silent — see doc comment above.
        }
    }

    /** Send an entry to every proven machine, or keep it on this one. Its text
     *  is not touched; srv refuses a system entry. */
    async setReach(id: string, reach: GlobalMemoryReach): Promise<void> {
        this.setError(null);
        try {
            const res = await RpcApi.GlobalMemorySetReachCommand(TabRpcClient, { id, reach });
            this.setReaches((all) => ({ ...all, [res.id]: res.reach === "fleet" ? "fleet" : "machine" }));
        } catch (e) {
            this.setError(`Could not change where this memory goes: ${(e as Error).message ?? e}`);
        }
    }

    /** Bring a removed entry back: revert it to the version that recorded its
     *  removal, which makes it Global Memory again (last in the order) and is
     *  itself recorded. */
    async restore(entry: GlobalMemoryRemovedEntry): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.GlobalMemoryRevertCommand(TabRpcClient, { id: entry.id, target_version_id: entry.version_id });
            await this.refresh();
        } catch (e) {
            this.setError(`Restore failed: ${(e as Error).message ?? e}`);
        }
    }

    /** The open entry's saved name/instructions, or null if it's gone. */
    private currentOpenDraft(): GlobalMemoryDraft | null {
        const entry = this.openEntryAtom();
        return entry ? { name: entry.name, instructions: entry.instructions ?? "" } : null;
    }

    /** Open a full view. Callers guard a dirty draft first (`draft.dirtyAtom`). */
    open(view: GlobalMemoryView): void {
        this.draft.cancel();
        this.setError(null);
        this.setView(view);
        if (view.kind === "entry") {
            const entry = this.openEntryAtom();
            // Seed the base so the first save after "Edit" is conditional.
            if (entry) void this.draft.observeExternal({ name: entry.name, instructions: entry.instructions ?? "" });
        } else if (view.kind === "new") {
            this.draft.startNew({ name: "", instructions: "" });
        }
    }

    /** Back to the tile grid. Callers guard a dirty draft first. */
    close(): void {
        this.draft.cancel();
        this.setError(null);
        this.setView(null);
    }

    /** "Edit" in an entry's full view. */
    startEdit(): void {
        const current = this.currentOpenDraft();
        if (current) this.draft.startEdit(current);
    }

    /** Save the open draft — see `persist`. Resolves true on success. The
     *  refresh runs AFTER the draft model has left editing, so the saved
     *  content lands as a quiet rebase, never as a "changed" banner against
     *  the draft that produced it. */
    async save(): Promise<boolean> {
        const draft = this.draft.draftAtom();
        if (draft && !draft.name.trim()) {
            this.draft.setError("Name is required.");
            return false;
        }
        const ok = await this.draft.save();
        if (ok) await this.refresh();
        return ok;
    }

    /** The draft model's save callback. A new entry is created and appended
     *  to the order, then opened; an existing one goes through its own
     *  tier's (still backend-isolated) upsert RPC with `base_sha256`. */
    private async persist(value: GlobalMemoryDraft, base: string | null): Promise<void> {
        const view = this.viewAtom();
        const name = value.name.trim();
        const instructions = value.instructions;
        if (view?.kind === "new") {
            const saved = await RpcApi.UpsertBundleCommand(TabRpcClient, {
                id: "",
                name,
                is_global: true,
                instructions,
            });
            // Append the new section to the end of the order.
            // ordinarySectionsAtom, not sectionsAtom — see move()'s doc
            // comment below (reagent P1, PR #2782).
            // The entry exists from here on. Load the list that has it BEFORE
            // opening its view: a view over an id the list does not have yet
            // says "This memory no longer exists." The refresh never throws,
            // so a failed reorder below still can't leave the draft in "new"
            // mode, where a retry would collide with the entry just created.
            await this.refresh();
            this.setView({ kind: "entry", id: saved.id });
            const order = [...this.ordinarySectionsAtom().map((s) => s.id).filter((id) => id !== saved.id), saved.id];
            try {
                await RpcApi.ReorderGlobalBundlesCommand(TabRpcClient, { ids: order });
            } catch (e) {
                this.setError(`Created, but couldn't move it to the end: ${(e as Error)?.message ?? e}`);
            }
            await this.refresh();
            return;
        }
        const existing = this.openEntryAtom();
        if (!existing) throw new Error("Memory no longer exists.");
        const baseField = base !== null ? { base_sha256: base } : {};
        if (existing.is_system) {
            // The dedicated upsertsystemmemory command — never
            // UpsertBundleCommand (SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md §3.5).
            await RpcApi.UpsertSystemBundleCommand(TabRpcClient, { ...existing, name, instructions, ...baseField });
        } else {
            await RpcApi.UpsertBundleCommand(TabRpcClient, {
                ...existing,
                name,
                instructions,
                is_global: true,
                ...baseField,
            });
        }
    }

    /** Remove a section from the global bundles (clears is_global). The bundle itself
     *  is kept — it stays available in the Memories tab. */
    async remove(id: string): Promise<void> {
        this.setError(null);
        try {
            // As it is now, not as this window last saw it: only the flag changes.
            const bundle = (await RpcApi.ListBundlesCommand(TabRpcClient, {})).find((m) => m.id === id);
            if (!bundle) return await this.refresh();
            const base_sha256 = await globalMemoryContentHash(bundle);
            await RpcApi.UpsertBundleCommand(TabRpcClient, { ...bundle, is_global: false, base_sha256 });
            if (this.openEntryAtom()?.id === id) this.close();
            await this.refresh();
        } catch (e) {
            this.setError(`Remove failed: ${(e as Error).message ?? e}`);
        }
    }

    /** Move a section one slot earlier/later and persist the new order. */
    async move(id: string, dir: -1 | 1): Promise<void> {
        // ordinarySectionsAtom, not sectionsAtom — the manager's up/down
        // buttons are indexed against ordinarySectionsAtom (its length
        // bounds i()), and the backend's reorder command silently skips
        // is_system ids. Building this list from the combined sectionsAtom
        // (unsorted with system-first) could swap an ordinary row with an
        // adjacent system id, sending a reorder payload where the backend
        // drops the system id and the two ordinary rows' relative order
        // never actually changes — a button the UI enabled doing nothing.
        // reagent P1, PR #2782.
        const ids = this.ordinarySectionsAtom().map((s) => s.id);
        const i = ids.indexOf(id);
        const j = i + dir;
        if (i === -1 || j < 0 || j >= ids.length) return;
        [ids[i], ids[j]] = [ids[j], ids[i]];
        await this.persistOrder(ids);
    }

    /** Drag-to-reorder: move `id` to `targetId`'s slot among the ORDINARY
     *  entries (system entries never reorder — see move()). No-op for an id
     *  that isn't ordinary or a drop onto itself. */
    async moveTo(id: string, targetId: string): Promise<void> {
        const ids = this.ordinarySectionsAtom().map((s) => s.id);
        const from = ids.indexOf(id);
        const to = ids.indexOf(targetId);
        if (from === -1 || to === -1 || from === to) return;
        ids.splice(from, 1);
        ids.splice(to, 0, id);
        await this.persistOrder(ids);
    }

    private async persistOrder(ids: string[]): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.ReorderGlobalBundlesCommand(TabRpcClient, { ids });
            await this.refresh();
        } catch (e) {
            this.setError(`Reorder failed: ${(e as Error).message ?? e}`);
        }
    }

    dispose(): void {
        this.unsubChanged();
    }

    // ---- System-tier — see
    // docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md §3.5. No
    // promote/reorder/move here: a system entry has nowhere to be promoted
    // FROM (it's created directly), and its position is always first,
    // enforced server-side regardless of what a reorder call would send.

    /** Delete a system entry outright via the dedicated
     *  deletesystemmemory command — never DeleteBundleCommand. Unlike the
     *  ordinary tier's `remove()`, there's no "demote and keep in
     *  Memories" fallback: a system entry has no life outside this tier. */
    async removeSystem(id: string): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.DeleteSystemBundleCommand(TabRpcClient, { id });
            if (this.openEntryAtom()?.id === id) this.close();
            await this.refresh();
        } catch (e) {
            this.setError(`Remove failed: ${(e as Error).message ?? e}`);
        }
    }
}
