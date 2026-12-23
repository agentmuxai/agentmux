// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Connectors → Remotes' model (docs/specs/SPEC_REMOTES_PANE_2026_10_05.md §4).
// The list is srv's (`remoteslist`), so every Remotes tab shows the same one;
// this model only fetches it, re-fetches when something changes, and runs the
// row actions.

import { createSignal, type Accessor } from "solid-js";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import type { RemoteRecord } from "@/app/store/rpc-api/remotes";
import { TabRpcClient } from "@/app/store/rpc-util";
import { showHostSessions } from "@/app/view/term/hostSessions";
import { META_REMOTES_EXPAND } from "./remotes-sections";
import { connectionName, defaultAlias, type Destination } from "./add-remote";

/** Add remote's Advanced section (all optional). */
interface AddAdvanced {
    name: string;
    identityfile: string;
    proxyjump: string;
}

/** A Host block for ~/.ssh/config (`RemoteAdd`); only `alias` is required. */
interface NewRemote {
    alias: string;
    hostname: string;
    user: string;
    port: string;
    identityfile: string;
    proxyjump: string;
}

/** Changes arrive in bursts (a connect publishes several statuses); one fetch per burst. */
const REFRESH_DEBOUNCE_MS = 150;

export class RemotesViewModel {
    viewType = "remotes";
    blockId: string;

    readonly records: Accessor<RemoteRecord[]>;
    private readonly setRecords: (r: RemoteRecord[]) => void;
    readonly loaded: Accessor<boolean>;
    private readonly setLoaded: (v: boolean) => void;
    readonly error: Accessor<string>;
    private readonly setError: (v: string) => void;
    readonly filter: Accessor<string>;
    readonly setFilter: (v: string) => void;
    /** The remote whose detail panel is open, by name. */
    readonly expanded: Accessor<string | null>;
    readonly setExpanded: (v: string | null) => void;
    /** The last failed action, shown above the list until the next one succeeds. */
    readonly notice: Accessor<string>;
    readonly setNotice: (v: string) => void;

    private unsubscribe: (() => void) | null = null;
    private refreshTimer: ReturnType<typeof setTimeout> | null = null;
    private disposed = false;

    /** The host another pane asked this tab to show (`remotes:expand`, open-remotes.ts). */
    readonly expandRequest: Accessor<string>;
    private readonly setMeta?: PaneTabHostContext["setMeta"];

    constructor(
        ctx: Pick<PaneTabHostContext, "blockId"> & Partial<Pick<PaneTabHostContext, "meta" | "setMeta">>,
        opts: { subscribe?: boolean } = {}
    ) {
        this.blockId = ctx.blockId;
        this.expandRequest = () => (ctx.meta?.()?.[META_REMOTES_EXPAND] as string | undefined) ?? "";
        this.setMeta = ctx.setMeta;
        [this.records, this.setRecords] = createSignal<RemoteRecord[]>([]);
        [this.loaded, this.setLoaded] = createSignal(false);
        [this.error, this.setError] = createSignal("");
        [this.filter, this.setFilter] = createSignal("");
        [this.expanded, this.setExpanded] = createSignal<string | null>(null);
        [this.notice, this.setNotice] = createSignal("");
        [this.testResults, this.setTestResults] = createSignal<Record<string, true | string>>({});
        [this.testing, this.setTesting] = createSignal<string | null>(null);
        if (opts.subscribe !== false) {
            const unsubs = [
                onMuxEvent(WpsEvent.Config, () => this.scheduleRefresh()),
                onMuxEvent(WpsEvent.ConnChange, () => this.scheduleRefresh()),
                onMuxEvent(WpsEvent.RemotesChange, () => this.scheduleRefresh()),
                onReconnectRefresh(() => this.scheduleRefresh()),
            ];
            this.unsubscribe = () => unsubs.forEach((unsub) => unsub());
            void this.refresh();
        }
    }

    /** Fetch the list now. */
    async refresh(): Promise<void> {
        try {
            const records = await RpcApi.RemotesListCommand(TabRpcClient);
            if (this.disposed) return;
            this.setRecords(records ?? []);
            this.setError("");
        } catch (e) {
            if (this.disposed) return;
            this.setError(`Couldn't load remotes: ${e instanceof Error ? e.message : String(e)}`);
        } finally {
            if (!this.disposed) this.setLoaded(true);
        }
    }

    scheduleRefresh(): void {
        if (this.disposed) return;
        if (this.refreshTimer) clearTimeout(this.refreshTimer);
        this.refreshTimer = setTimeout(() => {
            this.refreshTimer = null;
            void this.refresh();
        }, REFRESH_DEBOUNCE_MS);
    }

    /** Expand the requested host's row and clear the request, so it acts once. */
    takeExpandRequest(name: string): void {
        this.setExpanded(name);
        void this.setMeta?.({ [META_REMOTES_EXPAND]: null });
    }

    toggleExpanded(name: string): void {
        this.setExpanded(this.expanded() === name ? null : name);
    }

    /** Run a row action; a failure shows in the pane instead of vanishing. */
    async run(what: string, action: () => Promise<void>): Promise<void> {
        // Cleared first, so an action may leave a notice of its own.
        this.setNotice("");
        try {
            await action();
        } catch (e) {
            if (!this.disposed) this.setNotice(`${what} failed: ${e instanceof Error ? e.message : String(e)}`);
        }
    }

    // ── Row actions (§4.2) ──────────────────────────────────────────────────

    /** A terminal on the remote, beside this pane. */
    async newTerminal(name: string): Promise<void> {
        await RpcApi.PaneOpenCommand(
            TabRpcClient,
            { view: "term", connection: name, split_direction: "right", split_reference_block_id: this.blockId },
            {}
        );
    }

    /** Files on the remote's home folder, beside this pane. */
    async browseFiles(name: string): Promise<void> {
        await RpcApi.PaneOpenCommand(
            TabRpcClient,
            { view: "files", cwd: "~", connection: name, split_direction: "right", split_reference_block_id: this.blockId },
            {}
        );
    }

    async connect(name: string): Promise<void> {
        await RpcApi.ConnConnectCommand(TabRpcClient, { host: name, logblockid: this.blockId }, { timeout: 60000 });
    }

    async disconnect(name: string): Promise<void> {
        await RpcApi.ConnDisconnectCommand(TabRpcClient, name, { timeout: 5000 });
    }

    /** The durable sessions on the host (`showHostSessions`, hostSessions.ts). */
    async showSessions(name: string): Promise<void> {
        await showHostSessions(name, this.blockId);
        this.scheduleRefresh();
    }

    /** Change the remote's settings; `null` removes a key. */
    async setSettings(name: string, values: Record<string, unknown>): Promise<void> {
        await RpcApi.RemoteSetConfigCommand(TabRpcClient, { connection: name, values });
    }

    async setPinned(name: string, pinned: boolean): Promise<void> {
        await this.setSettings(name, { "display:pinned": pinned ? true : null });
    }

    async setHidden(name: string, hidden: boolean): Promise<void> {
        await this.setSettings(name, { "display:hidden": hidden ? true : null });
    }

    async setNickname(name: string, nickname: string): Promise<void> {
        const nick = nickname.trim();
        await this.setSettings(name, { "display:name": nick && nick !== name ? nick : null });
    }

    async setColor(name: string, color: string | null): Promise<void> {
        await this.setSettings(name, { "display:color": color });
    }

    /** `true`, `false`, or `null` to follow the global setting. */
    async setDurable(name: string, durable: boolean | null): Promise<void> {
        await this.setSettings(name, { "term:durable": durable });
    }

    /** `true`, `false`, or `null` to follow the global setting (tmux support spec §4.5). */
    async setTmuxFallback(name: string, fallback: boolean | null): Promise<void> {
        await this.setSettings(name, { "term:tmuxfallback": fallback });
    }

    /** Where tmux is on this host over the global `tmux:path` (tmux support spec §3.1); empty clears it. */
    async setTmuxPath(name: string, path: string): Promise<void> {
        const where = path.trim();
        await this.setSettings(name, { "tmux:path": where || null });
    }

    /** `ask` (clears the key: the global setting applies), `always` or `never`. */
    async setHelperPolicy(name: string, policy: string): Promise<void> {
        await this.setSettings(name, { "conn:helper": policy === "ask" ? null : policy });
    }

    /** Remove the helper from the host; srv asks the user first, naming the sessions that end. */
    async removeHelper(name: string): Promise<void> {
        // srv lists the sessions over ssh, asks (up to two minutes), then
        // removes over ssh; each ssh may wait on a prompt in the window.
        try {
            await RpcApi.RemoteHelperRemoveCommand(TabRpcClient, { connection: name, blockid: this.blockId }, { timeout: 450_000 });
        } catch (e) {
            // "Keep It" is the user's answer, not a failure.
            if (!String(e instanceof Error ? e.message : e).includes("kept:")) throw e;
        }
        this.scheduleRefresh();
    }

    async forget(name: string): Promise<void> {
        await RpcApi.RemoteForgetCommand(TabRpcClient, { connection: name });
        if (this.expanded() === name) this.setExpanded(null);
    }

    /** Forget "always allow" for `agent` on `name` (§4.10). */
    async revokeAgent(name: string, agent: string): Promise<void> {
        await RpcApi.RemoteAgentRevokeCommand(TabRpcClient, { connection: name, agent });
        this.scheduleRefresh();
    }

    // ── Adding and testing (§4.4) ───────────────────────────────────────────

    /** Add a remote. With just a destination it is saved in AgentMux's
     *  settings under `user@host:port`, nothing written to ~/.ssh/config. An
     *  identity file or jump host is something ssh itself must know, so then
     *  it is appended to ~/.ssh/config under a plain alias, after srv shows the
     *  user the exact block (`false` when they cancel). Either way `name` (by
     *  default `user@host:port`) is its name in Remotes. Expands the new row. */
    async addRemote(dest: Destination, advanced: AddAdvanced): Promise<boolean> {
        const conn = connectionName(dest);
        const name = advanced.name.trim() || conn;
        const identityfile = advanced.identityfile.trim();
        const proxyjump = advanced.proxyjump.trim();
        let row = conn;
        if (identityfile || proxyjump) {
            row = defaultAlias(dest);
            const host: NewRemote = { alias: row, hostname: dest.hostname, user: dest.user, port: dest.port, identityfile, proxyjump };
            try {
                // The question waits up to two minutes for the user.
                await RpcApi.RemoteAddCommand(TabRpcClient, { ...host, blockid: this.blockId }, { timeout: 180_000 });
            } catch (e) {
                if (String(e instanceof Error ? e.message : e).includes("kept:")) return false;
                throw e;
            }
        }
        await this.setSettings(row, { "display:name": name });
        this.setExpanded(row);
        await this.refresh();
        return true;
    }

    /** The last connection test per remote: `true`, or ssh's message. */
    readonly testResults: Accessor<Record<string, true | string>>;
    private readonly setTestResults: (v: Record<string, true | string>) => void;
    readonly testing: Accessor<string | null>;
    private readonly setTesting: (v: string | null) => void;

    /** Log in and run `true`, ssh's prompts going to the user's window. */
    async testConnection(name: string): Promise<void> {
        this.setTesting(name);
        try {
            const res = await RpcApi.RemoteTestCommand(TabRpcClient, { connection: name, blockid: this.blockId }, { timeout: 200_000 });
            this.setTestResults({ ...this.testResults(), [name]: res.ok ? true : res.message || "ssh failed" });
        } finally {
            if (this.testing() === name) this.setTesting(null);
        }
    }

    /** Open the ssh config file defining `name` in an editor beside this pane,
     *  at its `Host` line. */
    async editInSshConfig(name: string): Promise<void> {
        const where = await RpcApi.RemoteSshLocateCommand(TabRpcClient, { connection: name });
        if (!where) throw new Error(`your ssh config doesn't define ${name}`);
        await RpcApi.PaneOpenCommand(
            TabRpcClient,
            {
                view: "editor",
                file: where.path,
                line: where.line,
                split_direction: "right",
                split_reference_block_id: this.blockId,
            },
            {}
        );
    }

    dispose(): void {
        this.disposed = true;
        if (this.refreshTimer) clearTimeout(this.refreshTimer);
        this.unsubscribe?.();
        this.unsubscribe = null;
    }
}
