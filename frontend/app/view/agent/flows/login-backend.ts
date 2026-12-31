// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The primitives a provider-CLI login is built from (start it and capture its
// URL, deliver a pasted code, report on it, cancel it, open a terminal for
// it), and who runs them: the desktop host (`runCliLogin` and friends), or
// srv (`auth.*`) for a host that can't (`HostCaps.hostLogin` false). The login
// flows (run-provider-login.ts and its callers) only talk to this.
// docs/specs/SPEC_PROVIDER_LOGIN_THROUGH_SRV_2026_10_09.md, phase L4.

import { withUserCode } from "./device-code";
import { getApi } from "@/app/store/global";
import { createBlock } from "@/app/store/block-layout-actions";
import { getLayoutModelForStaticTab } from "@/layout/index";
import { closeBlockInStack } from "@/layout/lib/layoutStack";
import { makeORef } from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { sleep } from "@/util/util";

export interface LoginStart {
    providerId: string;
    cliPath: string;
    loginArgs: string[];
    /** The CLI's own auth check; srv runs it to confirm a login. */
    checkArgs: string[];
    authEnv: Record<string, string>;
    requiresTty: boolean;
    authConfigDirEnvVar: string;
    /** The login opens with a question, which the app answers with Enter (`ProviderDefinition.loginEnterFirst`). */
    enterFirst?: boolean;
    /** A container agent's pane: srv runs the harness's sign-in in that agent's container. */
    containerBlockId?: string;
    /** This sign-in's id (login-owner.ts): the cancel that names it ends it, and no other sign-in. */
    loginId?: string;
}

/** How long a login that asks a question first has to reach it before the app answers. */
const ENTER_FIRST_MS = 1_500;

/** The Enter that answers the running login's first question, until it is sent or its login is cancelled or replaced. */
let enterTimer: ReturnType<typeof setTimeout> | undefined;

function clearEnter(): void {
    clearTimeout(enterTimer);
    enterTimer = undefined;
}

/** A new login has had no code and has no Enter pending from an earlier one. */
function beginLogin(): void {
    forgetCode();
    clearEnter();
}

function answerFirstQuestion(send: () => Promise<unknown>): void {
    clearEnter();
    enterTimer = setTimeout(() => void send().catch(() => {}), ENTER_FIRST_MS);
}

/** Enter for a login that asks a question first, only while that login still runs (an answer to none would be saved as a token). */
async function hostEnter(providerId: string): Promise<void> {
    const status = await getApi().getCliLoginStatus().catch(() => null);
    if (status?.active) await getApi().setProviderAuth(providerId, "");
}

export interface LoginStatus {
    /** The login process is still running. */
    active: boolean;
    /** This login produced credentials. */
    credential_changed: boolean;
    /** srv's session this answer is about. */
    sessionId?: string;
    /** Why the sign-in failed, when srv said (a browser page's and a container's sign-in). */
    error?: string;
    /** Bumped by every `start`: a different value means a newer login replaced
     *  the one a caller started. */
    generation: number;
    /** The terminal window of a terminal sign-in: false once the person closed it. Absent or null when the host cannot
     *  tell (srv's own login, an older host, a shell that has not started yet). */
    terminal_open?: boolean | null;
}

/** Whether the pane `blockId` still exists: srv is asked, so it holds for any tab, a floating pane included, and a closed pane
 *  (by the person, or by itself after the CLI exited) is gone. Only srv's own "not found" says it is gone: any other answer or
 *  failure is "open", so nothing ends a wait early. */
async function paneIsOpen(blockId: string | undefined): Promise<boolean> {
    if (!blockId) return true;
    try {
        await ObjectService.GetObject(makeORef("block", blockId));
        return true;
    } catch (e) {
        return !/not found/i.test(String((e as Error)?.message ?? e));
    }
}

/** Closes the sign-in panes still open (the person cancelled the sign-in): the CLI in each stops with its pane. One already gone is left alone. */
export async function closeSignInPanes(blockIds: Iterable<string>): Promise<void> {
    for (const blockId of blockIds) {
        if (!(await paneIsOpen(blockId))) continue;
        try {
            const layout = getLayoutModelForStaticTab();
            const node = layout?.getNodeByBlockId(blockId);
            // Only this block: a pane the person stacked it with keeps its other members.
            // In another window tab than the one on screen: the block itself goes.
            if (node) await closeBlockInStack(layout, node.id, blockId);
            else await ObjectService.DeleteBlock(blockId);
        } catch {
            // Gone in the meantime, or srv is not answering: nothing more a cancel can do for it.
        }
    }
}

/** Where the user signs in; a device-code login also has the code to enter there. */
export interface LoginUrl {
    url: string;
    deviceCode?: string;
}

/** A start that a newer start (or a cancel) overtook: the login slot is no longer this caller's. */
const SUPERSEDED = { superseded: true } as const;

/** The desktop host's error for a start it gave up before its CLI ran (`cli_login_group.rs` `REPLACED`). */
const HOST_REPLACED = "the sign-in was cancelled or replaced before its CLI started";

export interface LoginBackend {
    /** Start a login; resolves with where to sign in, `SUPERSEDED` if a newer
     *  start or a cancel overtook it, or null if nothing appeared in the
     *  capture window. The login keeps running for `submitCode`. */
    start(p: LoginStart): Promise<LoginUrl | typeof SUPERSEDED | null>;
    /** Deliver a pasted code (or callback URL) to the running login. */
    submitCode(providerId: string, code: string): Promise<void>;
    /** `terminal`: the number `openTerminal` answered, so `terminal_open` tells about that sign-in's terminal. */
    status(terminal?: number): Promise<LoginStatus>;
    /** Stop the sign-in `loginId` names, if it is the one running; without a name, whatever runs. `closeTerminal`: the
     *  person cancelled it, so the sign-in terminal pane it opened goes too. */
    cancel(opts?: { closeTerminal?: boolean; loginId?: string }): Promise<void>;
    /** Run the login in a terminal the user drives. Resolves with the terminal's number when the host can watch it. */
    openTerminal(cliPath: string, loginArgs: string[], env: Record<string, string>, loginId?: string): Promise<number | undefined>;
}

/**
 * When the running login was last handed a code, or null if it has not been. A login finishes by itself once it
 * has the code, so one that was given a code and still has not finished is stuck after it, not slow to authorize.
 */
let codeDeliveredAtMs: number | null = null;

export function codeDeliveredAt(): number | null {
    return codeDeliveredAtMs;
}

/** A new login has had no code. */
function forgetCode(): void {
    codeDeliveredAtMs = null;
}

function noteCodeDelivered(): void {
    codeDeliveredAtMs = Date.now();
}

/** A sign-in terminal pane, and the sign-in it was opened for. */
interface SignInPane {
    blockId: string;
    loginId?: string;
}

/** The blocks of the panes a cancel is about: the named sign-in's, or all of them. */
function panesOf(panes: Map<number, SignInPane>, loginId: string | undefined): string[] {
    return [...panes.values()].filter((p) => loginId === undefined || p.loginId === loginId).map((p) => p.blockId);
}

/** The sign-in panes the desktop host's backend opened, by the number `openTerminal` answered. */
const hostPanes = new Map<number, SignInPane>();
/** The running login is a container agent's, which srv runs in the container (the host has no part in it). */
let inContainer = false;
/** The ids of the last login started in a container and on the host. */
let containerLoginId: string | undefined;
let hostLoginId: string | undefined;

/** The desktop host's commands. */
const hostBackend: LoginBackend = {
    start: async (p) => {
        inContainer = !!p.containerBlockId;
        if (inContainer) {
            containerLoginId = p.loginId;
            return srvBackend.start(p);
        }
        hostLoginId = p.loginId;
        beginLogin();
        if (p.enterFirst) answerFirstQuestion(() => hostEnter(p.providerId));
        try {
            const url = await getApi().runCliLogin(p.cliPath, p.loginArgs, p.authEnv, p.requiresTty, p.authConfigDirEnvVar, p.loginId);
            return url ? { url } : null;
        } catch (e) {
            // A newer start or a cancel overtook this one: nothing failed that the person should see.
            if (String((e as Error)?.message ?? e).includes(HOST_REPLACED)) return SUPERSEDED;
            throw e;
        }
    },
    submitCode: async (providerId, code) => {
        if (inContainer) return srvBackend.submitCode(providerId, code);
        await getApi().setProviderAuth(providerId, code);
        noteCodeDelivered();
    },
    status: async (terminal) => {
        if (inContainer) return srvBackend.status(terminal);
        const pane = terminal === undefined ? undefined : hostPanes.get(terminal)?.blockId;
        // A sign-in pane is srv's: whether it is still open is asked of srv, whatever the host says of the logins it runs itself.
        if (pane !== undefined) return { ...(await getApi().getCliLoginStatus()), active: false, credential_changed: false, terminal_open: await paneIsOpen(pane) };
        return getApi().getCliLoginStatus();
    },
    cancel: async (opts) => {
        const named = opts?.loginId;
        if (named === undefined ? inContainer : named === containerLoginId) return srvBackend.cancel(opts);
        if (named === undefined || named === hostLoginId) clearEnter();
        // The person's Cancel closes the Sign in panes this backend opened, as it does for srv's own.
        if (opts?.closeTerminal) await closeSignInPanes(panesOf(hostPanes, named));
        return getApi().cancelCliLogin(named);
    },
    // Never a window of the system's terminal: the same "Sign in" pane a browser page gets.
    openTerminal: async (cliPath, loginArgs, env, loginId) => {
        // A terminal is a window of this computer: its status and cancel are the host's, not those of a container login before it.
        inContainer = false;
        // The number is taken after the pane exists: two sign-ins opening at once each get their own.
        const blockId = await openSignInPane(cliPath, loginArgs, env);
        return hostPanes.set(hostPanes.size + 1, { blockId, loginId }).size;
    },
};

/** How long `start` waits for a URL, as the host's capture does. */
const URL_CAPTURE_MS = 15_000;
const CONTAINER_URL_CAPTURE_MS = 10 * 60_000;
const URL_POLL_MS = 400;

/** The "Sign in" terminal: an ordinary AgentMux terminal pane that srv runs the login in (phase L3). Gone a few seconds after the
 *  CLI exits (time to read the result), so a finished sign-in is never restored with the tab and run again. A browser page's
 *  sign-in opens no browser on the server's own screen (`cmd:nolocalbrowser`: srv honors it when it runs headless). */
async function openSignInPane(cliPath: string, loginArgs: string[], env: Record<string, string>): Promise<string> {
    return createBlock({
        meta: {
            view: "term",
            controller: "cmd",
            cmd: cliPath,
            "cmd:args": loginArgs,
            "cmd:env": env,
            "cmd:interactive": true,
            "cmd:runonstart": true,
            "cmd:closeonexit": true,
            "cmd:closeonexitdelay": 5000,
            "cmd:nolocalbrowser": true,
            "frame:title": "Sign in",
        },
    });
}

/** srv's `auth.*`: one login at a time, like the host's single slot. */
// `client` is read on every call, never captured: TabRpcClient is assigned by
// initWshrpc after this module loads, so a value taken here would stay
// undefined and every sign-in on a browser page would fail on `rpcCall`.
function makeSrvBackend(rpc = RpcApi, client: () => typeof TabRpcClient = () => TabRpcClient): LoginBackend {
    let sessionId: string | null = null;
    let generation = 0;
    // Bumped by every start and cancel: a start whose number is no longer
    // current was overtaken while it awaited srv, and gives its session up.
    let attempt = 0;
    // The last attempt a cancel was about.
    let cancelled = 0;
    // The sign-in terminal panes this page opened, by the number `openTerminal` answered (srv has no process of its own to ask).
    const terminals = new Map<number, SignInPane>();
    // The id of the login last started here.
    let current: string | undefined;

    const stopSession = async () => {
        const id = sessionId;
        sessionId = null;
        if (id) await rpc.AuthCancelCommand(client(), { sessionId: id }).catch(() => {});
    };
    // `shared`: a container's Claude sign-in, which srv serves to every pane of the account that asks: another pane's start
    // does not end it, only a cancel does.
    const overtaken = async (mine: number, id: string, shared: boolean) => {
        if (attempt === mine) return false;
        if (shared && cancelled < mine) {
            sessionId ??= id;
            return true;
        }
        if (sessionId === id) sessionId = null;
        await rpc.AuthCancelCommand(client(), { sessionId: id }).catch(() => {});
        return true;
    };

    return {
        async start(p) {
            // Claimed before any await: of two overlapping starts (or a start
            // and a cancel), the later one wins, and the earlier start's
            // session is cancelled as soon as srv answers.
            const mine = ++attempt;
            current = p.loginId;
            generation += 1;
            beginLogin();
            const shared = !!p.containerBlockId && p.providerId === "claude";
            if (!shared) await stopSession();
            // Not `directAccount`: the flow has already made the account's
            // directory (it's in authEnv) and saves the account itself, as it
            // does after a host login.
            const { sessionId: id, authUrl } = await rpc.AuthStartCommand(client(), {
                providerId: p.providerId,
                cliPath: p.cliPath,
                authLoginArgs: p.loginArgs,
                authCheckArgs: p.checkArgs,
                authEnv: p.authEnv,
                requiresTty: p.requiresTty,
                ...(p.containerBlockId ? { containerBlockId: p.containerBlockId } : {}),
            });
            if (await overtaken(mine, id, shared)) return SUPERSEDED;
            sessionId = id;
            if (p.enterFirst) answerFirstQuestion(() => rpc.AuthSubmitCallbackCommand(client(), { sessionId: id, callbackUrl: "" }));
            if (authUrl) return { url: authUrl };
            // A container's sign-in may first have to start the container and put the CLI in it.
            const deadline = Date.now() + (p.containerBlockId ? CONTAINER_URL_CAPTURE_MS : URL_CAPTURE_MS);
            while (Date.now() < deadline) {
                await sleep(URL_POLL_MS);
                if (await overtaken(mine, id, shared)) return SUPERSEDED;
                const s = await rpc.AuthPollCommand(client(), { sessionId: id });
                if (await overtaken(mine, id, shared)) return SUPERSEDED;
                if (s.status === "url-available") return { url: s.authUrl };
                if (s.status === "code-emitted") return { url: withUserCode(s.verificationUrl, s.deviceCode), deviceCode: s.deviceCode };
                // A container's sign-in says why it could not start, which the pane shows.
                if (s.status === "failed" && p.containerBlockId) throw new Error(s.error);
                if (s.status === "success" || s.status === "failed") return null;
            }
            return null;
        },
        async submitCode(_providerId, code) {
            if (!sessionId) throw new Error("no sign-in is running");
            const r = await rpc.AuthSubmitCallbackCommand(client(), { sessionId, callbackUrl: code });
            if (!r.success) throw new Error(r.error ?? "the sign-in didn't accept the code");
            noteCodeDelivered();
        },
        async status(terminal) {
            const terminal_open = terminal === undefined ? undefined : await paneIsOpen(terminals.get(terminal)?.blockId);
            if (!sessionId) return { active: false, credential_changed: false, generation, terminal_open };
            const s = await rpc.AuthPollCommand(client(), { sessionId });
            const done = s.status === "success" || s.status === "failed";
            return { active: !done, credential_changed: s.status === "success", generation, sessionId, terminal_open, ...(s.status === "failed" ? { error: s.error } : {}) };
        },
        async cancel(opts) {
            const named = opts?.loginId;
            const running = named === undefined || named === current;
            if (running) {
                attempt += 1;
                cancelled = attempt;
                clearEnter();
            }
            await Promise.all([running ? stopSession() : undefined, opts?.closeTerminal ? closeSignInPanes(panesOf(terminals, named)) : undefined]);
        },
        async openTerminal(cliPath, loginArgs, env, loginId) {
            // An ordinary terminal pane that srv runs the login in (phase L3);
            // the flow then asks the CLI, through srv, whether it's signed in.
            const blockId = await openSignInPane(cliPath, loginArgs, env);
            // "Open" until the pane is gone (closed by the person, or by itself after the CLI exited): how a wizard sign-in is known to be over.
            return terminals.set(terminals.size + 1, { blockId, loginId }).size;
        },
    };
}

const srvBackend = makeSrvBackend();

/**
 * The host's login unless the host says it has none (`hostLogin: false`). "No
 * host yet" keeps the host's, as before this seam existed: the login flows
 * only run once the host is up.
 */
export function loginBackend(): LoginBackend {
    return window.api?.getHostCaps?.().hostLogin === false ? srvBackend : hostBackend;
}

export const __test = { makeSrvBackend, hostBackend };
