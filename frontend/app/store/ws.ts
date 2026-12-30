// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { AUTH_KEY_HEADER } from "@/util/sharedconst";
import { type WebSocket, newWebSocket } from "@/util/wsutil";
import { debugLog } from "@/util/debuglog";
import { census } from "@/perf/census";
import { flightRecorder } from "@/perf/flight-recorder";
import { commandForResponse, createSlowHandlerWatch } from "./ws-slow-handler";
import { layoutReadProbe } from "./layout-read-probe";
import { MessageTooLargeError } from "./message-too-large";
import { createHandlerCostTally } from "./ws-handler-cost";
import {
    isOperatorProofSettled,
    onOperatorProofAfterFailure,
    operatorProofOutcome,
    operatorProofReady,
    reproveAfterRefusedInput,
    waitsForProof,
} from "./operator-proof";

const dlog = debugLog("wave:ws");

const WarnWebSocketSendSize = 1024 * 1024; // 1MB
const MaxWebSocketSendSize = 5 * 1024 * 1024; // 5MB
// A save carries the whole file. The Editor opens files up to 10 MB (srv's MAX_EDITOR_FILE_BYTES) and JSON escaping makes
// them longer, so a save gets more room, still under the 16 MB frame srv takes (axum's default).
const MaxEditorSaveSendSize = 15 * 1024 * 1024;

/** The most bytes this window sends in one message of this kind. */
function maxSendSize(data: WSCommandType): number {
    const command = data.wscommand === "rpc" ? (data as WSRpcCommand).message?.command : undefined;
    return command === "writeeditorfile" ? MaxEditorSaveSendSize : MaxWebSocketSendSize;
}
const watchSlowHandler = createSlowHandlerWatch();
const noteHandlerCost = createHandlerCostTally();
const reconnectHandlers: (() => void)[] = [];
const StableConnTime = 2000;
/** The app's own window stops after this many tries: its host reconnects it when the server is back (`changeEndpoint`).
 *  So does a hidden browser tab, which starts again when the person comes back to it. */
const MaxReconnects = 20;
/** The least time between two tries of a page in a browser, whatever asks for them. */
const BrowserMinRetryMs = 1000;
// No frame at all from srv for this long means the stream is wedged (a window that stopped reading
// its socket, a srv write stuck behind it): srv pings every 10 s and answers this window's 5 s
// pings, so silence this long is not a quiet moment. Two minutes also rides out a long main-thread
// task, after which the queued frames arrive at once. Closing the socket reconnects and re-syncs;
// before this, a window could sit on a stale frame until someone restarted it.
const StreamSilenceMs = 120_000;
// Gap between queued `blockinput` chunks when the queue drains after a
// reconnect. Mirrors PASTE_CHUNK_DELAY_MS in block-input-sender.ts (not
// imported: that module imports this one).
const QueuedInputPaceMs = 5;
// The window's keystrokes and resizes are not RPCs, and srv refuses them to a connection the host has not proven the
// window's: they wait in the queue, in order, until this connection's proof has settled. So does an RPC sent
// without `RpcClient` (a subscription the reconnect handler repeats) that names a command, or an event, srv keeps for the window.
const windowOnlyWsCommands = new Set(["blockinput", "setblocktermsize"]);
const isWindowOnlyWsCommand = (msg: any) =>
    windowOnlyWsCommands.has(msg?.wscommand) ||
    (msg?.wscommand === "rpc" && typeof msg.message?.command === "string" && waitsForProof(msg.message.command, msg.message.data));

function addWSReconnectHandler(handler: () => void) {
    reconnectHandlers.push(handler);
}

/** The handlers that only repeat the window's event subscriptions: run on every reconnect (as with `addWSReconnectHandler`)
 *  and, alone, when a proof lands after the subscriptions went out unproven. */
const subscriptionHandlers: (() => void)[] = [];

function addWSSubscriptionHandler(handler: () => void) {
    reconnectHandlers.push(handler);
    subscriptionHandlers.push(handler);
}

const closeHandlers: (() => void)[] = [];

/** `handler` runs when an open connection closes, before the reconnect is scheduled. */
function addWSCloseHandler(handler: () => void) {
    closeHandlers.push(handler);
}

const callsLostHandlers: ((unsent: ReadonlySet<string>) => void)[] = [];

/**
 * `handler` runs after the close handlers when an open connection closes: srv's answers to what went out on it will not
 * come. `unsent` holds the ids of the calls still queued here, which go out on the next connection.
 */
function addWSCallsLostHandler(handler: (unsent: ReadonlySet<string>) => void) {
    callsLostHandlers.push(handler);
}

type WSEventCallback = (arg0: WSEventType) => void;

type WSAuthOpts = {
    authKey: string;
    /** Asks srv for a single-use ticket to open one connection with, read again at every connect. A connection that has this
     *  never opens with `authKey`: when it gives no ticket, the connection waits and asks again (the window's channel is not
     *  the key's). `authKey` is for a connection that has no way to ask. */
    ticket?: () => Promise<string | null>;
    windowLabel?: string;
};

type WSControlOpts = {
    /** A page in a browser: no host restarts its connection, so it never stops trying while it is in view (once a minute at
     *  the longest), and tries at once when the network comes back or the person returns to the tab. A tab left hidden stops
     *  after `MaxReconnects`: nobody is looking, so it does not come back to a server by itself hours later. */
    inBrowser?: boolean;
};

class WSControl {
    wsConn: WebSocket;
    open: boolean;
    opening: boolean = false;
    reconnectTimes: number = 0;
    msgQueue: any[] = [];
    msgQueueTimer: ReturnType<typeof setTimeout> = null;
    waitingForProof: boolean = false;
    /** The proof did not come in time: the window's own input goes out anyway (srv's answer is the refusal). */
    proofGaveUp: boolean = false;
    /** The proof whose landing already repeats the subscriptions (subscribeAgainOnProof). */
    subscribedAgainFor: Promise<boolean> | null = null;
    stopListeningForProof: (() => void) | null = null;

    holdsForProof(msg: any): boolean {
        return isWindowOnlyWsCommand(msg) && !this.proofGaveUp && !isOperatorProofSettled();
    }
    inReconnectHandlers: boolean = false;
    tabId: string;
    messageCallback: WSEventCallback;
    watchSessionId: string = null;
    watchScreenId: string = null;
    wsLog: string[] = [];
    baseHostPort: string;
    lastReconnectTime: number = 0;
    /** When the last frame from srv arrived; [`sendPing`] closes a stream that has gone silent. */
    lastInboundMs: number = 0;
    authOpts: WSAuthOpts;
    noReconnect: boolean = false;
    onOpenTimeoutId: NodeJS.Timeout = null;
    /** The ticket the next connection is opened with (`connectWithTicket`). */
    pendingTicket: string | null = null;
    gettingTicket: boolean = false;
    readonly inBrowser: boolean;
    /** The next try, while one is waiting for its time. */
    private retryTimer: ReturnType<typeof setTimeout> | null = null;
    private readonly onOnline = () => this.retryNow();
    private readonly onVisibility = () => {
        if (document.visibilityState === "visible") this.retryNow();
    };

    constructor(
        baseHostPort: string,
        tabId: string,
        messageCallback: WSEventCallback,
        wsAuthOpts?: WSAuthOpts,
        opts: WSControlOpts = {}
    ) {
        this.inBrowser = opts.inBrowser === true;
        this.baseHostPort = baseHostPort;
        this.messageCallback = messageCallback;
        this.tabId = tabId;
        this.open = false;
        this.authOpts = wsAuthOpts;
        setInterval(this.sendPing.bind(this), 5000);
        // A proof that failed at once (not only one that timed out) and landed on a retry: what was sent unproven was refused.
        this.stopListeningForProof = onOperatorProofAfterFailure(() => this.subscribeAgainOnProof(operatorProofOutcome()));
        if (this.inBrowser) {
            window.addEventListener("online", this.onOnline);
            document.addEventListener("visibilitychange", this.onVisibility);
        }
    }

    shutdown() {
        this.stopListeningForProof?.();
        if (this.inBrowser) {
            window.removeEventListener("online", this.onOnline);
            document.removeEventListener("visibilitychange", this.onVisibility);
        }
        this.noReconnect = true;
        this.wsConn.close();
    }

    /** This page has had its tries: only the app's own window and a hidden browser tab have a limit. */
    private outOfTries(): boolean {
        const limited = !this.inBrowser || document.visibilityState === "hidden";
        return limited && this.reconnectTimes > MaxReconnects;
    }

    /**
     * There is a reason to think the server can be reached again: starts the waits over and, in place of the try that is
     * waiting for its time, tries now. A try already under way goes on alone; if it fails, the next one follows shortly.
     * Only for a page in a browser; a hidden one uses up the tries it has left.
     */
    retryNow() {
        if (!this.inBrowser || this.noReconnect || this.open || this.outOfTries()) {
            return;
        }
        if (document.visibilityState !== "hidden") {
            this.reconnectTimes = 0;
        }
        if (this.opening || this.gettingTicket) {
            return;
        }
        this.scheduleRetry(Math.max(0, this.lastReconnectTime + BrowserMinRetryMs - Date.now()));
    }

    /** Try again in `ms`. One try waits at a time in a browser: a new one takes the place of the last. */
    private scheduleRetry(ms: number) {
        if (this.inBrowser && this.retryTimer != null) {
            clearTimeout(this.retryTimer);
        }
        this.retryTimer = setTimeout(() => {
            this.retryTimer = null;
            void this.connectWithTicket(String(this.reconnectTimes));
        }, ms);
    }

    /// Update the base endpoint and reconnect.  Called after a backend restart
    /// when the port may have changed.
    changeEndpoint(newBaseHostPort: string) {
        this.baseHostPort = newBaseHostPort;
        this.reconnectTimes = 0;
        this.noReconnect = false;
        const closing = this.open;
        if (this.wsConn) {
            // Detach the onclose handler before closing — the socket may already be
            // CLOSED (dead sidecar, gave up reconnecting) so calling .close() won't
            // fire onclose again, and even if it does, the open/opening guard would
            // skip reconnect(). Go straight to connectNow() instead.
            this.wsConn.onclose = null;
            this.wsConn.close();
            this.wsConn = null;
        }
        this.open = false;
        this.opening = false;
        if (closing) this.connectionClosed();
        void this.connectWithTicket("changeEndpoint");
    }

    /** `connectNow`, with a ticket asked for first when this connection has a way to ask. */
    async connectWithTicket(desc: string) {
        if (!this.authOpts?.ticket) {
            this.connectNow(desc);
            return;
        }
        if (this.gettingTicket || this.open || this.noReconnect) {
            return;
        }
        this.gettingTicket = true;
        try {
            this.pendingTicket = (await this.authOpts.ticket().catch(() => null)) ?? null;
        } finally {
            this.gettingTicket = false;
        }
        // A connection made while the ticket was awaited stands; a second one would leave it open beside it.
        if (this.open || this.opening) {
            return;
        }
        if (!this.pendingTicket) {
            // No ticket: the window's credential is not there yet (srv answers the host's registration a moment after it
            // starts) or srv refused it. The instance key does not open this socket, so ask again after the usual wait.
            dlog("no ticket for the socket; asking again");
            this.reconnect();
            return;
        }
        this.connectNow(desc);
    }

    connectNow(desc: string) {
        if (this.open || this.noReconnect) {
            return;
        }
        this.lastReconnectTime = Date.now();
        dlog("try reconnect:", desc);
        this.opening = true;
        const ticket = this.pendingTicket;
        this.pendingTicket = null;
        let url = this.baseHostPort + "/ws?tabid=" + this.tabId;
        if (this.authOpts?.windowLabel) {
            url += "&windowLabel=" + encodeURIComponent(this.authOpts.windowLabel);
        }
        this.wsConn = ticket
            ? newWebSocket(url + "&ticket=" + encodeURIComponent(ticket), null)
            : newWebSocket(url, this.authOpts && !this.authOpts.ticket ? { [AUTH_KEY_HEADER]: this.authOpts.authKey } : null);
        this.wsConn.onopen = (e: Event) => {
            this.onopen(e);
        };
        this.wsConn.onmessage = (e: MessageEvent) => {
            this.onmessage(e);
        };
        this.wsConn.onclose = (e: CloseEvent) => {
            this.onclose(e);
        };
        // turns out onerror is not necessary (onclose always follows onerror)
        // this.wsConn.onerror = this.onerror;
    }

    /** A pane-pool floater adopts the host's new label on promotion; reconnect so srv identifies it. */
    updateWindowLabel(label: string) {
        if (!this.authOpts || !label || this.authOpts.windowLabel === label) {
            return;
        }
        this.authOpts = { ...this.authOpts, windowLabel: label };
        if (this.gettingTicket) {
            // The connection that is waiting for its ticket names the window by the new label when it opens.
            return;
        }
        if (this.open || this.opening) {
            this.wsConn?.close();
        } else {
            void this.connectWithTicket("windowLabel");
        }
    }

    reconnect(forceClose?: boolean) {
        if (this.noReconnect) {
            return;
        }
        if (this.open) {
            if (forceClose) {
                this.wsConn.close(); // this will force a reconnect
            }
            return;
        }
        this.reconnectTimes++;
        if (this.outOfTries()) {
            dlog("cannot connect, giving up");
            return;
        }
        const timeoutArr = [0, 0, 2, 5, 10, 10, 30, 60];
        let timeout = 60;
        if (this.reconnectTimes < timeoutArr.length) {
            timeout = timeoutArr[this.reconnectTimes];
        }
        if (Date.now() - this.lastReconnectTime < 500) {
            // A try that failed at once. A browser that is offline fails every one like that: its waits still grow.
            timeout = this.inBrowser ? Math.max(timeout, BrowserMinRetryMs / 1000) : 1;
        }
        if (timeout > 0) {
            dlog(`sleeping ${timeout}s`);
        }
        this.scheduleRetry(timeout * 1000);
    }

    onclose(event: CloseEvent) {
        // console.log("close", event);
        if (this.onOpenTimeoutId) {
            clearTimeout(this.onOpenTimeoutId);
        }
        if (event.wasClean) {
            dlog("connection closed");
        } else {
            dlog("connection error/disconnected");
        }
        if (this.open || this.opening) {
            this.open = false;
            this.opening = false;
            this.connectionClosed();
            this.reconnect();
        }
    }

    private connectionClosed() {
        for (const handler of closeHandlers) handler();
        const unsent = new Set<string>();
        for (const msg of this.msgQueue) if (msg?.wscommand === "rpc" && msg.message?.reqid) unsent.add(msg.message.reqid);
        for (const handler of callsLostHandlers) handler(unsent);
    }

    onopen(e: Event) {
        dlog("connection open");
        this.open = true;
        this.lastInboundMs = Date.now();
        this.proofGaveUp = false;
        this.opening = false;
        this.onOpenTimeoutId = setTimeout(() => {
            this.reconnectTimes = 0;
            dlog("clear reconnect times");
        }, StableConnTime);
        // What the reconnect handlers send (re-subscriptions above all) goes
        // out straight away, ahead of anything queued while disconnected, so
        // the new connection is subscribed before queued input or RPCs run.
        this.runReconnectHandlers();
        this.runMsgQueue();
    }

    private runReconnectHandlers(handlers: (() => void)[] = reconnectHandlers) {
        this.inReconnectHandlers = true;
        try {
            for (let handler of handlers) {
                handler();
            }
        } finally {
            this.inReconnectHandlers = false;
        }
    }

    /**
     * Every subscription is repeated once the proof lands after all. A subscription for an event srv keeps for the
     * window waits for the proof, but only so long (`operatorProofReady`): one sent after that is refused as unproven
     * and nothing asks for it again, so a pane that subscribed in that window (one restored by a restart) never
     * got its output pushed and fell back on the poll for it.
     */
    private subscribeAgainOnProof(proof: Promise<boolean> | null) {
        // One repeat per proof: every refused input in a burst hands on the same in-flight promise.
        if (!proof || proof === this.subscribedAgainFor) return;
        this.subscribedAgainFor = proof;
        void proof.then((proven) => {
            if (proven && this.open) this.runReconnectHandlers(subscriptionHandlers);
        });
    }

    /// Send what was queued while the socket wasn't open, in order. Control
    /// messages (event subscriptions, RPCs) go out at once; after each queued
    /// `blockinput` chunk the drain waits `QueuedInputPaceMs`, the pacing a
    /// paste interrupted by a reconnect would have had. It used to send one
    /// message per 100 ms whatever it was: startup queues about 16 messages,
    /// so an RPC behind them, `GetFullConfig` in `initMux`, waited 1.3-1.8 s on
    /// launches where the socket wasn't open yet.
    runMsgQueue() {
        if (this.msgQueueTimer != null || this.waitingForProof) {
            return;
        }
        while (this.open && this.msgQueue.length > 0) {
            if (this.holdsForProof(this.msgQueue[0])) {
                this.waitingForProof = true;
                void operatorProofReady().then(() => {
                    this.waitingForProof = false;
                    this.proofGaveUp = !isOperatorProofSettled();
                    if (this.proofGaveUp) this.subscribeAgainOnProof(operatorProofOutcome());
                    this.runMsgQueue();
                });
                return;
            }
            const msg = this.msgQueue.shift();
            this.sendMessage(msg);
            if (msg.wscommand == "blockinput" && this.msgQueue.length > 0) {
                this.msgQueueTimer = setTimeout(() => {
                    this.msgQueueTimer = null;
                    this.runMsgQueue();
                }, QueuedInputPaceMs);
                return;
            }
        }
    }

    onmessage(event: MessageEvent) {
        const handlingStart = performance.now();
        this.lastInboundMs = Date.now();
        let eventData = null;
        let parseMs = 0;
        let command: string | undefined;
        try {
            flightRecorder()?.count("ws-message");
            census()?.count("ws", "message");
            if (event.data != null) {
                eventData = JSON.parse(event.data);
                parseMs = performance.now() - handlingStart;
            }
            if (eventData == null) {
                return;
            }
            if (eventData.type == "ping") {
                this.wsConn.send(JSON.stringify({ type: "pong", stime: Date.now() }));
                return;
            }
            if (eventData.type == "pong") {
                // nothing
                return;
            }
            if (eventData.type == "bus:error") {
                // A keystroke or resize srv refused for a lapsed proof: prove the connection again.
                this.subscribeAgainOnProof(reproveAfterRefusedInput(eventData.error));
            }
            command = commandForResponse(eventData);
            if (this.messageCallback) {
                layoutReadProbe.enter(eventData); // off unless debug:layoutreadprobe is on
                try {
                    this.messageCallback(eventData);
                } catch (e) {
                    console.log("[error] messageCallback", e);
                } finally {
                    layoutReadProbe.leave();
                }
            }
            // Every message's time, by kind, one log line a minute when the page spent real time here (ws-handler-cost.ts).
            noteHandlerCost(handlingStart, eventData);
        } finally {
            // A message handled in 40 ms or more is named in the log (ws-slow-handler.ts), whichever way it left: the
            // parse, a ping and a throw are in the frame too.
            watchSlowHandler(handlingStart, eventData, typeof event.data === "string" ? event.data.length : 0, {
                parseMs,
                command,
            });
        }
    }

    sendPing() {
        if (!this.open) {
            return;
        }
        if (Date.now() - this.lastInboundMs > StreamSilenceMs) {
            dlog("no frame from srv in", Date.now() - this.lastInboundMs, "ms — reconnecting");
            this.wsConn.close(); // onclose schedules the reconnect
            return;
        }
        this.wsConn.send(JSON.stringify({ type: "ping", stime: Date.now() }));
    }

    sendMessage(data: WSCommandType) {
        if (!this.open) {
            return;
        }
        const msg = JSON.stringify(data);
        const byteSize = new Blob([msg]).size;
        if (byteSize > maxSendSize(data)) {
            console.log("ws message too large", byteSize, data.wscommand, msg.substring(0, 100));
            this.failOversized(data);
            return;
        }
        if (byteSize > WarnWebSocketSendSize) {
            console.log("ws message large", byteSize, data.wscommand, msg.substring(0, 100));
        }
        this.wsConn.send(msg);
    }

    /** A call that can't be sent is answered here, so it ends instead of waiting for a reply srv will never send. */
    failOversized(data: WSCommandType) {
        const call = data.wscommand === "rpc" ? (data as WSRpcCommand).message : null;
        if (!call?.command || !call.reqid) return;
        // After the caller's turn: a new call starts listening for its reply just after it hands the message over.
        const answer = { eventtype: "rpc", data: { resid: call.reqid, error: MessageTooLargeError } };
        queueMicrotask(() => this.messageCallback?.(answer as WSEventType));
    }

    pushMessage(data: WSCommandType) {
        // Behind a queue that is still draining, so order is kept; except
        // from the reconnect handlers, which go first (see onopen).
        if (!this.open || (this.msgQueue.length > 0 && !this.inReconnectHandlers) || this.holdsForProof(data)) {
            this.msgQueue.push(data);
            if (this.open && !this.inReconnectHandlers) this.runMsgQueue();
            return;
        }
        this.sendMessage(data);
    }
}

let globalWS: WSControl;

/// Reconnect the global WS to a new endpoint.
/// Called when `backend-ready` fires after a user-initiated backend restart.
function reconnectWS(newBaseHostPort: string) {
    globalWS?.changeEndpoint(newBaseHostPort);
}

/** The server was seen answering while the connection is down: a page in a browser tries now (`retryNow`). */
function retryWS() {
    globalWS?.retryNow();
}

function initGlobalWS(
    baseHostPort: string,
    tabId: string,
    messageCallback: WSEventCallback,
    wsAuthOpts?: WSAuthOpts,
    opts?: WSControlOpts
) {
    globalWS = new WSControl(baseHostPort, tabId, messageCallback, wsAuthOpts, opts);
}

function sendRawRpcMessage(msg: RpcMessage) {
    const wsMsg: WSRpcCommand = { wscommand: "rpc", message: msg };
    sendWSCommand(wsMsg);
}

function sendWSCommand(cmd: WSCommandType) {
    globalWS?.pushMessage(cmd);
}

export {
    WSControl,
    addWSCallsLostHandler,
    addWSCloseHandler,
    addWSReconnectHandler,
    addWSSubscriptionHandler,
    globalWS,
    initGlobalWS,
    reconnectWS,
    retryWS,
    sendRawRpcMessage,
    sendWSCommand,
};
