// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// LspClient — thin wrapper around the backend's `lspstart` / `lspsend` /
// `lspstop` RPCs. Maintains the LSP request/response cycle (assigns ids,
// resolves promises when matching responses arrive via the `lsp:message`
// WS event), and routes server-pushed notifications to subscribers.
//
// One LspClient per (editor pane, language) — created on first openFile,
// disposed on pane close or file-language change.
//
// Spec: docs/specs/SPEC_EDITOR_LSP_AND_THEMES_2026-05-26.md

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { onMuxEvent } from "@/app/store/mps";
import { srvOnWindows } from "@/app/store/srv-info";
import type {
    LspInitializeResult,
    LspMessageEnvelope,
    LspPublishDiagnosticsParams,
    LspResponse,
} from "./lsp-types";

import { WpsEvent } from "@/app/store/mps-events";
export type LspState =
    | { kind: "starting" }
    | { kind: "initializing" }
    | { kind: "ready"; capabilities: LspInitializeResult["capabilities"] }
    | { kind: "missing"; language: string } // server binary not installed
    | { kind: "notOnHost" } // the folder is a container agent's: no server runs on the host for it
    | { kind: "crashed"; error: string }
    | { kind: "disposed" };

/** What `lspstart` answers for a file in a folder a container agent can write (srv's `LspError::ContainerAgentFolder`). */
export const NOT_ON_HOST_ERROR = "no_host_server_for_container_agent_folder";

/** What `lspsend` answers for a document whose address is not a file's path (srv's `LspError::NotAFile`): that document is
 *  not served, and the server is fine. */
export const NOT_A_FILE_ERROR = "not a file";

/** The method of the message srv sends, as a message of the server, when it stops a running server because its project
 *  folder came to be one a container agent can write (srv's `NOT_ON_HOST_NOTICE`). */
export const NOT_ON_HOST_NOTICE = "agentmux/notOnHost";

/** The method of the message srv sends when the server process ends by itself. */
export const SERVER_EXITED_NOTICE = "agentmux/serverExited";

type DiagnosticsHandler = (params: LspPublishDiagnosticsParams) => void;

/** The documents open on each server, shared by the panes that use it: the server knows one document per address, so it
 *  is opened by the first pane, closed by the last, and its version only rises. */
const openDocuments = new Map<string, { panes: number; version: number; reported?: LspPublishDiagnosticsParams }>();

/** Test hook: forget the open documents, as a new page does. */
export const resetOpenDocumentsForTests = (): void => openDocuments.clear();

export class LspClient {
    // Every client of a shared server hears every answer, so their request ids must not meet: each counts from a
    // place of its own, below 2^31 as the protocol's integer is 32-bit.
    private nextRequestId = 1 + Math.floor(Math.random() * 0x7fff0000);
    private serverId: string | null = null;
    private workspaceRoot: string | null = null;
    private state: LspState = { kind: "starting" };
    private readonly pending = new Map<number, (response: LspResponse) => void>();
    private diagnosticsHandler: DiagnosticsHandler | null = null;
    private stateChangeHandlers = new Set<(s: LspState) => void>();
    private unsubscribeWs: (() => void) | null = null;
    /** This client's hold in `openDocuments`, while it has a file open. */
    private held: string | null = null;
    private unheldVersion = 1;
    private openedFileUri: string | null = null;
    private disposed = false;
    private serverEnded = false;

    constructor(
        readonly language: string,
        readonly filePath: string,
    ) {}

    /** Start the server + send `initialize` + `initialized`. Resolves
     *  to `true` on success, `false` if the binary's missing (banner case). */
    async start(): Promise<boolean> {
        let result: Awaited<ReturnType<typeof RpcApi.LspStartCommand>>;
        try {
            result = await RpcApi.LspStartCommand(TabRpcClient, {
                language: this.language,
                file_path: this.filePath,
            });
        } catch (e: any) {
            const msg = e?.message ?? String(e);
            if (msg.includes("server_binary_not_found")) {
                this.setState({ kind: "missing", language: this.language });
                return false;
            }
            if (msg.includes(NOT_ON_HOST_ERROR)) {
                this.setState({ kind: "notOnHost" });
                return false;
            }
            this.setState({ kind: "crashed", error: msg });
            return false;
        }
        if (this.disposed) {
            // We were disposed while srv was starting this server: no pane will use it, so send the stop it missed.
            try {
                await RpcApi.LspStopCommand(TabRpcClient, { server_id: result.server_id });
            } catch {
                // ignore
            }
            return false;
        }
        this.serverId = result.server_id;
        this.workspaceRoot = result.workspace_root;

        // Subscribe to server-pushed messages BEFORE sending initialize so we
        // don't miss the initialize response.
        this.subscribe();

        this.setState({ kind: "initializing" });
        try {
            const initResult = (await this.request("initialize", {
                processId: null,
                clientInfo: { name: "agentmux-editor", version: "1" },
                rootUri: this.workspaceRoot ? pathToFileUri(this.workspaceRoot) : null,
                capabilities: {
                    textDocument: {
                        synchronization: { didSave: false, dynamicRegistration: false },
                        publishDiagnostics: { relatedInformation: true },
                    },
                },
            })) as LspInitializeResult;

            if (this.disposed) return false;
            // Notify `initialized` (no response expected)
            this.notify("initialized", {});

            this.setState({ kind: "ready", capabilities: initResult.capabilities });
            return true;
        } catch (e: any) {
            if (this.disposed) return false;
            if (e?.code === -32601) {
                // A server reused by another pane or a reconnect is already initialized: rust-analyzer answers a
                // second initialize with MethodNotFound. It is ready, and its first handshake already sent `initialized`.
                this.setState({ kind: "ready", capabilities: {} });
                return true;
            }
            this.setState({ kind: "crashed", error: e?.message ?? String(e) });
            return false;
        }
    }

    /** Tell the server we just opened a file. */
    async didOpen(filePath: string, content: string, languageId: string): Promise<void> {
        if (this.state.kind !== "ready") return;
        const uri = pathToFileUri(filePath);
        this.openedFileUri = uri;
        const key = `${this.serverId}\n${normalizeFileUri(uri)}`;
        if (this.held && this.held !== key) this.release();
        const doc = openDocuments.get(key) ?? { panes: 0, version: 0 };
        if (this.held !== key) doc.panes += 1;
        this.held = key;
        openDocuments.set(key, doc);
        doc.version += 1;
        if (doc.version === 1) {
            this.notify("textDocument/didOpen", { textDocument: { uri, languageId, version: 1, text: content } });
        } else {
            // Another pane has it open: a change (which also has the server report on it again), not a second open.
            this.notify("textDocument/didChange", { textDocument: { uri, version: doc.version }, contentChanges: [{ text: content }] });
        }
    }

    /** Send a full-document change. (Phase 1 is full-sync only; incremental
     *  comes with the completion/hover phase when text-document sync flag matters.) */
    async didChange(filePath: string, content: string): Promise<void> {
        if (this.state.kind !== "ready") return;
        const doc = this.held ? openDocuments.get(this.held) : undefined;
        const version = doc ? (doc.version += 1) : (this.unheldVersion += 1);
        this.notify("textDocument/didChange", {
            textDocument: { uri: pathToFileUri(filePath), version },
            contentChanges: [{ text: content }],
        });
    }

    /** Close a file. */
    async didClose(filePath: string): Promise<void> {
        const ready = this.state.kind === "ready";
        if (!sameFileUri(this.openedFileUri, pathToFileUri(filePath))) return;
        this.openedFileUri = null;
        if (this.release() && ready) {
            this.notify("textDocument/didClose", { textDocument: { uri: pathToFileUri(filePath) } });
        }
    }

    /** Let go of this client's document; true when no other pane holds it, so the server is told it is closed. */
    private release(): boolean {
        const key = this.held;
        this.held = null;
        const doc = key ? openDocuments.get(key) : undefined;
        if (!key || !doc) return false;
        doc.panes -= 1;
        if (doc.panes > 0) return false;
        openDocuments.delete(key);
        return true;
    }

    /** Wire a callback for publishDiagnostics. */
    onDiagnostics(handler: DiagnosticsHandler): () => void {
        this.diagnosticsHandler = handler;
        // What the server already reported for the file, for another pane: shown now, not at its next report.
        const reported = this.held ? openDocuments.get(this.held)?.reported : undefined;
        if (reported) handler(reported);
        return () => {
            if (this.diagnosticsHandler === handler) this.diagnosticsHandler = null;
        };
    }

    /** Subscribe to LspClient state changes. */
    onStateChange(handler: (s: LspState) => void): () => void {
        this.stateChangeHandlers.add(handler);
        handler(this.state); // fire current
        return () => {
            this.stateChangeHandlers.delete(handler);
        };
    }

    getState(): LspState {
        return this.state;
    }

    /** Workspace root the server is anchored to (set after start()). */
    getWorkspaceRoot(): string | null {
        return this.workspaceRoot;
    }

    /** URI currently registered via didOpen, or null. */
    getOpenedFileUri(): string | null {
        return this.openedFileUri;
    }

    /** Tear down this client's view of the server. Decrements the backend
     *  refcount via lspstop; the supervisor terminates the process only
     *  when refcount reaches zero. We deliberately do NOT send LSP
     *  `shutdown`/`exit` here — the server is shared across panes on the
     *  same `(workspace, language)`, and sending `exit` from one pane would
     *  kill it for the others. Process lifecycle is owned by the supervisor
     *  (currently SIGKILL via `kill_on_drop`; graceful shutdown moves there
     *  in a follow-up). */
    async dispose(): Promise<void> {
        if (this.state.kind === "disposed") return;
        this.disposed = true;
        const wasReady = this.state.kind === "ready";
        this.setState({ kind: "disposed" });
        // Only the last pane on the document closes it for the server.
        if (this.release() && wasReady && this.openedFileUri) {
            this.notify("textDocument/didClose", {
                textDocument: { uri: this.openedFileUri },
            });
        }
        if (this.serverId && !this.serverEnded) {
            try {
                await RpcApi.LspStopCommand(TabRpcClient, { server_id: this.serverId });
            } catch {
                // ignore
            }
        }
        if (this.unsubscribeWs) {
            this.unsubscribeWs();
            this.unsubscribeWs = null;
        }
    }

    // ── Internals ──────────────────────────────────────────────────────

    private setState(state: LspState): void {
        this.state = state;
        // A server that is gone or refused has no document of ours: the next one under the same id opens it anew.
        if (state.kind === "crashed" || state.kind === "notOnHost") this.release();
        for (const h of this.stateChangeHandlers) h(state);
    }

    /** JSON-RPC request — assigns an id, returns a promise that resolves
     *  when the matching response arrives. */
    private request(method: string, params: unknown): Promise<unknown> {
        if (!this.serverId) return Promise.reject(new Error("LSP not started"));
        const id = this.nextRequestId++;
        const message = { jsonrpc: "2.0", id, method, params };
        return new Promise((resolve, reject) => {
            this.pending.set(id, (response) => {
                if (response.error) {
                    const error = new Error(response.error.message) as Error & { code?: number };
                    error.code = response.error.code;
                    reject(error);
                } else resolve(response.result);
            });
            void RpcApi.LspSendCommand(TabRpcClient, {
                server_id: this.serverId as string,
                message,
            }).catch((e) => {
                this.pending.delete(id);
                reject(e);
            });
        });
    }

    /** JSON-RPC notification — fire-and-forget (no id). Send failures
     *  indicate the transport is broken (server exited / backend RPC
     *  failed); transition to `crashed` so the UI reflects reality and
     *  subsequent `didChange` calls don't pile up against a dead server. */
    private notify(method: string, params: unknown): void {
        if (!this.serverId) return;
        void RpcApi.LspSendCommand(TabRpcClient, {
            server_id: this.serverId,
            message: { jsonrpc: "2.0", method, params },
        }).catch((e: unknown) => {
            if (this.state.kind === "ready") {
                const error = e instanceof Error ? e.message : String(e);
                // A document that is no file is not served; the server and its other documents are fine.
                if (error.includes(NOT_A_FILE_ERROR)) return;
                // srv refuses a file that is a container agent's, even on a server that is already running.
                this.setState(error.includes(NOT_ON_HOST_ERROR) ? { kind: "notOnHost" } : { kind: "crashed", error });
            }
        });
    }

    private subscribe(): void {
        if (this.unsubscribeWs) return;
        this.unsubscribeWs = onMuxEvent(WpsEvent.LspMessage, (envelope) => {
            if (envelope.server_id !== this.serverId) return;
            // srv forwards the server's JSON-RPC message as it came.
            const msg = envelope.message as LspMessageEnvelope["message"];
            // A message with a method is the server's own (a notification, or a request of it), never an answer.
            if ("method" in msg) {
                this.handleNotification(msg.method, msg.params);
                return;
            }
            if ("id" in msg && typeof msg.id === "number") {
                // Response to one of our requests
                const resolver = this.pending.get(msg.id);
                if (resolver) {
                    this.pending.delete(msg.id);
                    resolver(msg as LspResponse);
                }
            }
        });
    }

    private handleNotification(method: string, params: unknown): void {
        if (method === NOT_ON_HOST_NOTICE) {
            // srv stopped the server: no more is sent to it, and the Editor shows the folder as a container agent's.
            this.serverEnded = true;
            if (this.state.kind === "ready" || this.state.kind === "initializing") {
                this.setState({ kind: "notOnHost" });
            }
            return;
        }
        if (method === SERVER_EXITED_NOTICE) {
            // srv already removed this server and cleared its holds; a stale stop must not hit a replacement on the same key.
            this.serverEnded = true;
            if (this.state.kind === "ready" || this.state.kind === "initializing") {
                this.setState({ kind: "crashed", error: "the language server exited" });
            }
            return;
        }
        if (method === "textDocument/publishDiagnostics") {
            const p = params as LspPublishDiagnosticsParams;
            if (sameFileUri(p?.uri, this.openedFileUri)) {
                const doc = this.held ? openDocuments.get(this.held) : undefined;
                if (doc) doc.reported = p;
                this.diagnosticsHandler?.(p);
            }
            return;
        }
        // $/progress, window/logMessage, etc. — ignore in Phase 1.
    }
}

/** A file URI as compared between us and a server: decoded, and a Windows drive URI lowered (case-insensitive). */
function normalizeFileUri(uri: string): string {
    let decoded = uri;
    try {
        decoded = decodeURIComponent(uri);
    } catch {
        // Keep a malformed URI as sent; it still has to equal the opened one to match.
    }
    return /^file:\/\/\/[A-Za-z]:/.test(decoded) ? decoded.toLowerCase() : decoded;
}

function sameFileUri(a: string | null | undefined, b: string | null | undefined): boolean {
    if (!a || !b) return false;
    return normalizeFileUri(a) === normalizeFileUri(b);
}

/** Convert an OS file path to a file:// URI. LSP requires this for
 *  every document identifier. Path segments are percent-encoded so that
 *  reserved characters (`#`, `?`, space, etc.) don't produce malformed
 *  URIs the server interprets differently from the editor.
 *  Windows paths need extra care: backslashes → forward slashes,
 *  drive letter prefixed with /.  */
function pathToFileUri(p: string): string {
    // A Windows network path, `\\server\share\a.ts`, or the Editor's own form of it, `//server/share/a.ts`, is
    // `file://server/share/a.ts`: the server is the URI's host. (`//a/b` is a path of its own anywhere else.)
    const unc = /^\\\\([^\\/]+)\\(.*)$/.exec(p) ?? (srvOnWindows() ? /^\/\/([^/]+)\/(.*)$/.exec(p) : null);
    if (unc) return "file://" + [unc[1], ...unc[2].split(/[\\/]/)].map(encodeURIComponent).join("/");
    const isWin = /^[a-zA-Z]:[\\/]/.test(p);
    const normalized = isWin ? p.replace(/\\/g, "/") : p;
    // Encode each path segment individually so the slashes survive.
    // `encodeURI` would leave `#` and `?` unencoded, which break URIs.
    const encoded = normalized
        .split("/")
        .map((seg, i) => {
            // First segment on Windows is `C:` — leave the colon alone so
            // the URI stays well-formed (`file:///C:/foo`, not `file:///C%3A/foo`).
            if (isWin && i === 0 && /^[a-zA-Z]:$/.test(seg)) return seg;
            return encodeURIComponent(seg);
        })
        .join("/");
    return isWin ? "file:///" + encoded : "file://" + encoded;
}
