// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@solidjs/testing-library";

const h = vi.hoisted(() => ({
    readMeta: null as (() => Record<string, unknown>) | null,
    writeMeta: null as ((next: (prev: Record<string, unknown>) => Record<string, unknown>) => void) | null,
    runtimeRow: null as Record<string, unknown> | null,
    bumpTick: null as (() => void) | null,
    onMux: null as ((e: { provider?: string }) => void) | null,
    setServices: null as ((next: Array<{ service: string; state: string }>) => void) | null,
    paneSink: null as ((blockId: string, event: { type: string; outcome?: string }) => void) | null,
    calls: [] as Array<[string, Record<string, unknown>]>,
    storedEnv: "" as string,
}));

vi.mock("@/app/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [meta, setMeta] = createSignal<Record<string, unknown>>({});
    h.readMeta = meta;
    h.writeMeta = (next) => setMeta(next);
    return {
        getBlockMetaKeyAtom: (_blockId: string, key: string) => () => meta()[key],
        openLink: () => {},
    };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        GetAgentContentCommand: (_c: unknown, data: Record<string, unknown>) => {
            h.calls.push(["get", data]);
            return Promise.resolve({ content: h.storedEnv });
        },
        SetAgentContentCommand: (_c: unknown, data: Record<string, unknown>) => {
            h.calls.push(["set", data]);
            return Promise.resolve();
        },
        AgentStopCommand: (_c: unknown, data: Record<string, unknown>) => {
            h.calls.push(["stop", data]);
            return Promise.resolve();
        },
        AgentStartCommand: (_c: unknown, data: Record<string, unknown>) => {
            h.calls.push(["start", data]);
            return Promise.resolve({ agent_id: "a1", block_id: "b1" });
        },
    },
}));
vi.mock("@/app/store/block-meta", () => ({
    mergeBlockEnv: (_blockId: string, env: Record<string, string>) => {
        h.calls.push(["merge", env]);
        h.writeMeta!((prev) => ({ ...prev, "cmd:env": { ...((prev["cmd:env"] as Record<string, string>) ?? {}), ...env } }));
        return Promise.resolve();
    },
    setBlockMeta: (_blockId: string, update: Record<string, unknown>) => {
        h.writeMeta!((prev) => ({ ...prev, ...update }));
        return Promise.resolve();
    },
}));
vi.mock("@/app/store/agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({ rowOfBlock: () => h.runtimeRow }),
}));
vi.mock("@/app/store/connectivity", async () => {
    const { createSignal } = await import("solid-js");
    const [services, setServices] = createSignal<Array<{ service: string; state: string }>>([]);
    h.setServices = (next) => setServices(next);
    return { connectivity: () => ({ services: services() }), loadConnectivity: () => Promise.resolve() };
});
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, cb: (e: { provider?: string }) => void) => {
        h.onMux = cb;
        return () => {};
    },
}));
vi.mock("@/app/store/agent-pane-state-store", () => ({
    addEventListener: (sink: (blockId: string, event: { type: string; outcome?: string }) => void) => {
        h.paneSink = sink;
        return () => {};
    },
}));
vi.mock("@/app/hook/useTick", async () => {
    const { createSignal } = await import("solid-js");
    const [tick, setTick] = createSignal(0);
    h.bumpTick = () => setTick((n) => n + 1);
    return { useTick: () => tick };
});
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: () => Promise.resolve() }));
vi.mock("@/app/store/section-panes", () => ({ openConnectors: () => Promise.resolve() }));
vi.mock("@/app/errors/CopyErrorButton", () => ({ copyErrorReport: () => Promise.resolve(true) }));
vi.mock("@/app/view/accounts/provider-guide", () => ({ guideFor: () => undefined }));
vi.mock("../providers", () => ({ resolveProviderAlias: (p: string) => p }));
// The spend commands reject with srv's reason; the panel must show it instead of dropping it.
vi.mock("../spend-stopped", async (importOriginal) => {
    const actual = (await importOriginal()) as Record<string, unknown>;
    return {
        ...actual,
        setSpendCap: () => Promise.reject(new Error("no agent runs in block b")),
        resetSpendToday: () => Promise.reject(new Error("no agent runs in block b")),
    };
});

import { useAgentUnavailable } from "./useAgentUnavailable";
import { createOfflineInput, keyedLock, type DeliveryOutcome, type HeldInput } from "../offline/offline-input";
import { PANEL_DEBOUNCE_MS, UNAVAILABLE_DISMISSED_META_KEY } from "./agent-unavailable";
import { refusedMessageFailure } from "../failure/refused-message";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "../failure/refused-send";
import { registerComposerRestore } from "../composer-restore";

const NOW = 1_700_000_000_000;

function mount(over: Record<string, unknown> = {}) {
    const [failure, setFailure] = createSignal<unknown>(null);
    const [verdict, setVerdict] = createSignal<"active" | "healed" | "lapsed" | null>(null);
    const [authUrl, setAuthUrl] = createSignal<string | null>(null);
    const [held, setHeld] = createSignal<Array<{ id: string; text: string; heldAt: number }>>([]);
    const [turnPhase, setTurnPhase] = createSignal<{ kind: string }>({ kind: "Idle" });
    const paneModel = {
        state: {
            get failure() {
                return failure();
            },
            get turnPhase() {
                return turnPhase();
            },
        },
        document: () => [],
        dispatchPane: () => {},
    };
    const props = {
        blockId: "b1",
        agentId: "a1",
        provider: () => ({ displayName: "Claude", supportedVendors: ["claude"] }),
        providerId: () => "claude",
        paneModel,
        block: () => ({ meta: h.readMeta!() }),
        status: {
            authUrl,
            flowRunning: () => false,
            relogin: () => Promise.resolve(),
            loginViaTerminal: () => Promise.resolve(),
        },
        signedOut: () => false,
        account: {
            currentAccount: () => undefined,
            switchCandidates: () => [],
            bindCandidates: () => [],
            switchToAccount: () => {},
            onBindAccount: () => {},
            onSwitchAccount: () => {},
            signInAnother: () => {},
            authEmail: () => undefined,
        },
        offline: {
            held,
            willAutoRelease: () => true,
            apiRetry: () => null,
            sendNow: () => Promise.resolve(),
            cancel: () => {},
            notices: () => [],
        },
        spendStopped: () => null,
        verdict,
        retryLastTurn: () => {},
        onStop: () => {},
        log: () => {},
        ...over,
    };
    let result: ReturnType<typeof useAgentUnavailable> | undefined;
    const Probe = () => {
        result = useAgentUnavailable(props as any);
        return null;
    };
    render(() => <Probe />);
    return {
        result: () => result!,
        setFailure,
        setVerdict,
        setAuthUrl,
        setHeld,
        setTurnPhase,
    };
}

const quota = (at: number, resetsAtMs: number) => ({
    data: { code: "usage_limit", title: "Usage limit reached", detail: "", retryable: true, resetsAtMs, limitWindow: "seven_day" },
    at,
    turnAttempted: true,
});

beforeEach(() => {
    h.calls.length = 0;
    h.storedEnv = "";
    h.writeMeta!(() => ({}));
    h.runtimeRow = null;
    h.setServices!([]);
    vi.useFakeTimers();
    vi.setSystemTime(NOW);
});

afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

describe("useAgentUnavailable: the Google Cloud project", () => {
    const workspaceAgy = () => ({
        providerId: () => "agy",
        account: {
            currentAccount: () => undefined,
            switchCandidates: () => [],
            bindCandidates: () => [],
            switchToAccount: () => {},
            onBindAccount: () => {},
            onSwitchAccount: () => {},
            signInAnother: () => {},
            authEmail: () => "me@acme-example.com",
        },
    });

    async function openForm() {
        const c = mount(workspaceAgy());
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 10);
        const view = c.result().view()!;
        expect(view.descriptor.primary).toBe("use_cloud_project");
        expect(view.cloudProject?.open).toBe(false);
        view.primary!.onClick();
        return c;
    }

    it("is the primary of a Workspace agy account's starter quota, and opens a form under the sentence", async () => {
        const c = await openForm();
        expect(c.result().view()!.cloudProject?.open).toBe(true);
    });

    it("saves the project into the agent's environment, keeping its other lines, and starts the agent again", async () => {
        h.storedEnv = "FOO=bar\nGOOGLE_CLOUD_PROJECT=old-project-1\n";
        const c = await openForm();
        c.result().view()!.cloudProject!.onSubmit(" proj-12345 ");
        await vi.advanceTimersByTimeAsync(0);
        const set = h.calls.find(([name]) => name === "set")![1];
        expect(set.agent_id).toBe("a1");
        expect(set.content_type).toBe("env");
        expect(set.content).toBe("FOO=bar\nAGY_ADC_AUTH=true\nGOOGLE_CLOUD_PROJECT=proj-12345\nGOOGLE_CLOUD_QUOTA_PROJECT=proj-12345\nGOOGLE_CLOUD_LOCATION=global\n");
        // The pane restarts on its own `cmd:env`, so that carries the project before the restart; its other lines stay.
        expect(h.calls.map(([name]) => name)).toEqual(["get", "set", "merge", "stop", "start"]);
        expect(h.calls[3][1]).toEqual({ blockid: "b1", force: false });
        expect(h.calls[4][1]).toEqual({ agent_id: "a1" });
        expect(h.readMeta!()["cmd:env"]).toEqual({
            AGY_ADC_AUTH: "true",
            GOOGLE_CLOUD_PROJECT: "proj-12345",
            GOOGLE_CLOUD_QUOTA_PROJECT: "proj-12345",
            GOOGLE_CLOUD_LOCATION: "global",
        });
        // With the project in its environment the agent is no longer on the account's starter quota: the form is gone.
        expect(c.result().view()?.cloudProject?.open ?? false).toBe(false);
        expect(c.result().view()?.descriptor.sentence ?? "").not.toContain("starter quota");
    });

    it("refuses what is not a project ID without touching the agent", async () => {
        const c = await openForm();
        c.result().view()!.cloudProject!.onSubmit("Not A Project");
        await vi.advanceTimersByTimeAsync(0);
        expect(h.calls).toEqual([]);
        expect(c.result().view()!.refused).toContain("not a project ID");
        expect(c.result().view()!.cloudProject?.open).toBe(true);
    });

    it("takes srv's starter-quota title for a Workspace account even when no linked account says so (the machine's own sign-in)", async () => {
        const c = mount({ ...workspaceAgy(), account: { ...workspaceAgy().account, authEmail: () => undefined } });
        const failure = quota(NOW - 1000, NOW + 86_400_000);
        c.setFailure({ ...failure, data: { ...failure.data, title: "Antigravity starter quota used up" } });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 10);
        const view = c.result().view()!;
        expect(view.descriptor.primary).toBe("use_cloud_project");
        expect(view.descriptor.sentence).toContain("free starter quota");
    });

    it("is not offered, and the quota is not called the starter quota, once the agent runs on a Google Cloud project or a key", async () => {
        for (const env of [{ GOOGLE_CLOUD_PROJECT: "proj-12345", AGY_ADC_AUTH: "true" }, { GEMINI_API_KEY: "vault:k" }]) {
            h.writeMeta!(() => ({ "cmd:env": env }));
            const c = mount(workspaceAgy());
            c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
            c.setVerdict("active");
            await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 10);
            const view = c.result().view()!;
            expect(view.descriptor.sentence).not.toContain("starter quota");
            expect(view.descriptor.primary).not.toBe("use_cloud_project");
            cleanup();
        }
    });

    it("is not offered to a personal account", async () => {
        const c = mount({ ...workspaceAgy(), account: { ...workspaceAgy().account, authEmail: () => "me@gmail.com" } });
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 10);
        const view = c.result().view()!;
        expect(view.descriptor.secondaries).not.toContain("use_cloud_project");
        expect(view.cloudProject).toBeUndefined();
    });
});

describe("useAgentUnavailable", () => {
    it("holds a blocking state for the debounce and shows it once it holds", async () => {
        const c = mount();
        expect(c.result().view()).toBeNull();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS - 100);
        expect(c.result().view()).toBeNull();
        await vi.advanceTimersByTimeAsync(200);
        expect(c.result().view()?.descriptor.kind).toBe("out_of_quota");
        // The words are the panel's, with the reset and the window.
        expect(c.result().view()?.descriptor.sentence).toContain("weekly limit is used up");
    });

    it("never shows a one-second blip", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(1000);
        c.setFailure(null);
        c.setVerdict(null);
        await vi.advanceTimersByTimeAsync(3000);
        expect(c.result().view()).toBeNull();
    });

    it("heals at once when the fact that held it is gone", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()).not.toBeNull();
        c.setVerdict("healed");
        expect(c.result().view()).toBeNull();
    });

    it("yields to the sign-in card and the disconnect banner", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()).not.toBeNull();
        c.setAuthUrl("https://example.com/login");
        expect(c.result().view()).toBeNull();
    });

    it("writes one dismissal for the state, and a new state shows again", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const view = c.result().view()!;
        view.onDismiss();
        await Promise.resolve();
        expect(((h.readMeta!()[UNAVAILABLE_DISMISSED_META_KEY]) as { kind: string }).kind).toBe(view.descriptor.dismissKey);
        expect(c.result().view()).toBeNull();
        // A different reset is a new state: it shows again.
        c.setFailure(quota(NOW - 500, NOW + 2 * 86_400_000));
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("out_of_quota");
    });

    it("counts the pane's held messages and the ones AgentMux holds for the agent", async () => {
        h.runtimeRow = { state: "idle", desired: "running", runtime: "host", held_for_you: 2 };
        const c = mount({ offline: { held: () => [{ id: "h1", text: "one", heldAt: 1 }], apiRetry: () => null, willAutoRelease: () => true, sendNow: () => Promise.resolve(), cancel: () => {}, notices: () => [] } });
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.waiting).toBe(3);
    });

    it("shows a failover's move until the pane completes a turn, and Undo goes back to where it came from", async () => {
        const work = { id: "acc-1", name: "work", display_name: "Work", status: "ok" };
        const personal = { id: "acc-2", name: "personal", display_name: "Personal", status: "ok" };
        const switchToAccount = vi.fn();
        h.writeMeta!(() => ({
            "agent:account_move": {
                from: "acc-1",
                from_label: "Work",
                to: "acc-2",
                to_label: "Personal",
                at: NOW - 1000,
                by: "failover",
            },
        }));
        const c = mount({
            account: {
                currentAccount: () => personal,
                switchCandidates: () => [work, personal],
                bindCandidates: () => [work, personal],
                switchToAccount,
                onBindAccount: () => {},
                onSwitchAccount: () => {},
                signInAnother: () => {},
            authEmail: () => undefined,
            },
        });
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const view = c.result().view()!;
        expect(view.descriptor.kind).toBe("moved");
        expect(view.descriptor.sentence).toContain("Personal");
        // Undo picks the account the failover left, not just the first candidate.
        view.primary!.onClick();
        expect(switchToAccount).toHaveBeenCalledWith(work);

        // srv clears the move on the pane's first completed turn on the new account
        // (`switch::clear_move_after_turn`), so the panel follows the meta: a completed turn, then srv's write.
        h.paneSink!("b1", { type: "turn-ended", outcome: "completed" });
        await vi.advanceTimersByTimeAsync(0);
        h.writeMeta!(() => ({}));
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()).toBeNull();
        // ...and a reload (a fresh hook on the same pane) does not revive the move.
        cleanup();
        const reloaded = mount({
            account: {
                currentAccount: () => personal,
                switchCandidates: () => [work, personal],
                bindCandidates: () => [work, personal],
                switchToAccount,
                onBindAccount: () => {},
                onSwitchAccount: () => {},
                signInAnother: () => {},
            authEmail: () => undefined,
            },
        });
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(reloaded.result().view()).toBeNull();
    });

    it("reads the clock, not the tick counter", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 3_600_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const d = c.result().view()!.descriptor;
        expect(d.resetAtMs).toBe(NOW + 3_600_000);
        expect(d.sentence).toContain("in 1 h");
    });

    it("a facts change inside the window does not cancel the debounce", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(700);
        c.setHeld([{ id: "h1", text: "one", heldAt: NOW }]);
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(1000);
        expect(c.result().view()).not.toBeNull();
    });

    it("a dismissal survives the clock ticking", async () => {
        h.runtimeRow = { state: "signed_out", desired: "running", runtime: "host" };
        const c = mount();
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("no_account");
        c.result().view()!.onDismiss();
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
        h.bumpTick!();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(c.result().view()).toBeNull();
    });

    it("an errored agent is not a stopped agent", async () => {
        h.runtimeRow = { state: "error", desired: "stopped", runtime: "host" };
        const c = mount();
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()).toBeNull();
        // Only the person's explicit stop (block meta) shows the stopped state.
        h.writeMeta!((prev) => ({ ...prev, "agent:desired": "stopped" }));
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("stopped");
    });

    // srv answers in the pane that asks when the agent runs in another one.
    it("Start says which pane it was pressed in", async () => {
        h.writeMeta!((prev) => ({ ...prev, "agent:desired": "stopped" }));
        const c = mount();
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        h.calls.length = 0;
        c.result().view()!.actions.find((x) => x.id === "start")!.onClick(new MouseEvent("click"));
        await vi.advanceTimersByTimeAsync(0);
        expect(h.calls).toEqual([["start", { agent_id: "a1", block_id: "b1" }]]);
    });

    it("a new sign-in clears a removed-account notice", async () => {
        const c = mount();
        h.onMux!({ provider: "claude" });
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()?.descriptor.kind).toBe("account_removed");
        c.setAuthUrl("https://example.com/login");
        await vi.advanceTimersByTimeAsync(0);
        c.setAuthUrl(null);
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
    });

    it("Retry now lifts the hold for an outage with no failed turn, and re-sends only a failed turn", async () => {
        const sendNow = vi.fn(() => Promise.resolve());
        const retryLastTurn = vi.fn();
        h.setServices!([{ service: "model_api:claude", state: "offline" }]);
        const offline = { held: () => [], apiRetry: () => null, willAutoRelease: () => true, sendNow, cancel: () => {}, notices: () => [] };
        const c = mount({ offline, retryLastTurn });
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const outage = c.result().view()!;
        expect(outage.descriptor.kind).toBe("api_offline");
        expect(outage.primary!.id).toBe("retry_now");
        outage.primary!.onClick();
        expect(sendNow).toHaveBeenCalledTimes(1);
        expect(retryLastTurn).not.toHaveBeenCalled();

        // With a failed turn behind it, the same action sends that turn again.
        const failed = mount({
            offline,
            retryLastTurn,
            paneModel: {
                state: {
                    failure: {
                        at: NOW - 1000,
                        turnAttempted: true,
                        data: { code: "network", title: "Can't reach the API", detail: "", retryable: true },
                    },
                    turnPhase: { kind: "Idle" },
                },
                document: () => [],
                dispatchPane: () => {},
            },
        });
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(failed.result().view()?.descriptor.kind).toBe("api_offline");
        failed.result().view()!.primary!.onClick();
        expect(retryLastTurn).toHaveBeenCalledTimes(1);
        expect(sendNow).toHaveBeenCalledTimes(1);
    });

    // Connectivity is back and nothing else is wrong, but a held message is still queued (its send
    // was rejected or unconfirmed): the panel must stay for it alone, with its controls (#50057).
    it("keeps a held message's controls after connectivity returns, until the queue empties", async () => {
        const sendNow = vi.fn(() => Promise.resolve());
        const cancel = vi.fn();
        const [held, setHeld] = createSignal<Array<{ id: string; text: string; heldAt: number }>>([]);
        const c = mount({ offline: { held, apiRetry: () => null, willAutoRelease: () => true, sendNow, cancel, notices: () => [] } });
        // Healthy API, no failure: no panel while nothing is held.
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();

        // A held message remains (a rejected or unconfirmed send): the panel stays for it alone,
        // at once — no entry debounce to wait out.
        setHeld([{ id: "m1", text: "hello?", heldAt: NOW - 5000 }]);
        await vi.advanceTimersByTimeAsync(0);
        const view = c.result().view()!;
        expect(view.descriptor.kind).toBe("held_waiting");
        expect(view.held).toHaveLength(1);
        expect(view.waiting).toBe(1);
        expect(view.primary!.id).toBe("send_now");
        view.primary!.onClick();
        expect(sendNow).toHaveBeenCalledTimes(1);
        view.onCancelHeld("m1");
        expect(cancel).toHaveBeenCalledWith("m1");

        // Queue empty: the panel goes.
        setHeld([]);
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
    });

    // A network-failed turn the recovery tracks is retried there — guarded, with its mark — not by
    // a bare re-send; while that retry is in flight, Retry now sends nothing more (#50061).
    it("Retry now on a tracked network failure goes through the guarded recovery and is a no-op while a retry is in flight", async () => {
        const retryLastTurn = vi.fn();
        let busy = false;
        const retry = vi.fn(() => true);
        h.setServices!([{ service: "model_api:claude", state: "offline" }]);
        const c = mount({
            retryLastTurn,
            recovery: { retry, retryBusy: () => busy },
            paneModel: {
                state: {
                    failure: {
                        at: NOW - 1000,
                        turnAttempted: true,
                        data: { code: "network", title: "Can't reach the API", detail: "", retryable: true },
                    },
                    turnPhase: { kind: "Idle" },
                },
                document: () => [],
                dispatchPane: () => {},
            },
        });
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("api_offline");
        expect(c.result().view()!.primary!.id).toBe("retry_now");
        c.result().view()!.primary!.onClick();
        expect(retry).toHaveBeenCalledTimes(1);
        expect(retryLastTurn).not.toHaveBeenCalled();

        // A retry already on its way: the click sends nothing more.
        busy = true;
        c.result().view()!.primary!.onClick();
        expect(retry).toHaveBeenCalledTimes(1);
        expect(retryLastTurn).not.toHaveBeenCalled();
    });

    it("Retry now falls back to the plain re-send when the recovery has no turn to retry", async () => {
        const retryLastTurn = vi.fn();
        const retry = vi.fn(() => false);
        h.setServices!([{ service: "model_api:claude", state: "offline" }]);
        const c = mount({
            retryLastTurn,
            recovery: { retry, retryBusy: () => false },
            paneModel: {
                state: {
                    failure: {
                        at: NOW - 1000,
                        turnAttempted: true,
                        data: { code: "network", title: "Can't reach the API", detail: "", retryable: true },
                    },
                    turnPhase: { kind: "Idle" },
                },
                document: () => [],
                dispatchPane: () => {},
            },
        });
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        c.result().view()!.primary!.onClick();
        expect(retry).toHaveBeenCalledTimes(1);
        expect(retryLastTurn).toHaveBeenCalledTimes(1);
    });

    it("clears a dismissal on the pane's next completed turn", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const view = c.result().view()!;
        view.onDismiss();
        await vi.advanceTimersByTimeAsync(0);
        expect(h.readMeta!()[UNAVAILABLE_DISMISSED_META_KEY]).not.toBeNull();
        expect(c.result().view()).toBeNull();
        // A stopped or interrupted turn is not a completed one.
        h.paneSink!("b1", { type: "turn-ended", outcome: "interrupted" });
        await vi.advanceTimersByTimeAsync(0);
        expect(h.readMeta!()[UNAVAILABLE_DISMISSED_META_KEY]).not.toBeNull();
        h.paneSink!("b1", { type: "turn-ended", outcome: "completed" });
        await vi.advanceTimersByTimeAsync(0);
        expect(h.readMeta!()[UNAVAILABLE_DISMISSED_META_KEY]).toBeNull();
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("out_of_quota");
    });

    it("clears a dismissal when the state heals, so the same state can show again", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        c.result().view()!.onDismiss();
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
        // The limit lifts, then the very same limit is reported again: it is a new episode.
        c.setVerdict("healed");
        await vi.advanceTimersByTimeAsync(0);
        expect(h.readMeta!()[UNAVAILABLE_DISMISSED_META_KEY]).toBeNull();
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(0);
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("out_of_quota");
    });

    it("keeps held messages reachable past a dismissal and the entry debounce", async () => {
        const c = mount();
        c.setFailure(quota(NOW - 1000, NOW + 86_400_000));
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        c.result().view()!.onDismiss();
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
        // Held messages are only cancellable or sent from the panel now, so they keep it on screen.
        c.setHeld([{ id: "h1", text: "one", heldAt: NOW }]);
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()?.descriptor.kind).toBe("out_of_quota");
        expect(c.result().view()?.held).toHaveLength(1);
        // And while one waits, a fresh blocking state is not held back by the 1500 ms entry debounce.
        c.setFailure(quota(NOW - 500, NOW + 2 * 86_400_000));
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()?.descriptor.kind).toBe("out_of_quota");
    });

    it("shows srv's refusal when a Raise cap or Reset today is refused", async () => {
        const spend = { at: 1, scope: "agent" as const, spent: 50, cap: 50, route: "", place: "Agent" };
        const c = mount({ spendStopped: () => spend });
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const view = c.result().view()!;
        expect(view.descriptor.kind).toBe("spend_cap");
        view.primary!.onClick();
        await vi.advanceTimersByTimeAsync(0);
        await Promise.resolve();
        expect(c.result().view()?.refused).toContain("no agent runs in block b");
    });

    // A row for a message that did not go is no turn's failure: nothing of it is in the conversation.
    const notSent = () => ({ at: NOW - 1000, turnAttempted: true, data: refusedMessageFailure("no controller for block b1") });

    it("Retry now lifts the hold when the row up is for a message that was not sent", async () => {
        const sendNow = vi.fn(() => Promise.resolve());
        const retryLastTurn = vi.fn();
        h.setServices!([{ service: "model_api:claude", state: "offline" }]);
        const c = mount({ offline: { held: () => [], apiRetry: () => null, willAutoRelease: () => true, sendNow, cancel: () => {}, notices: () => [] }, retryLastTurn });
        c.setFailure(notSent());
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const outage = c.result().view()!;
        expect(outage.descriptor.kind).toBe("api_offline");
        // The row's time is not the outage's: a dismissed outage panel stays dismissed.
        expect(outage.descriptor.dismissKey).toBe("api_offline:offline:");
        outage.primary!.onClick();
        expect(sendNow).toHaveBeenCalledTimes(1);
        expect(retryLastTurn).not.toHaveBeenCalled();
    });

    it("signs in without resending when the row up is for a message that was not sent", async () => {
        const relogin = vi.fn((_opts?: { retryAfterLogin?: boolean; event?: MouseEvent }) => Promise.resolve());
        const expired = { id: "acct-1", name: "work", display_name: "work", status: "expired" };
        const c = mount({
            account: {
                currentAccount: () => expired,
                switchCandidates: () => [],
                bindCandidates: () => [],
                switchToAccount: () => {},
                onBindAccount: () => {},
                onSwitchAccount: () => {},
                signInAnother: () => {},
                authEmail: () => undefined,
            },
            status: { authUrl: () => null, flowRunning: () => false, relogin, loginViaTerminal: () => Promise.resolve() },
        });
        h.runtimeRow = { state: "signed_out", desired: "running", runtime: "host" };
        c.setFailure(notSent());
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const click = new MouseEvent("click");
        c.result().view()!.primary!.onClick(click);
        expect(relogin).toHaveBeenLastCalledWith({ retryAfterLogin: false, event: click });
    });

    it("keeps the failed-turn flag and the click for the sign-in it opens", async () => {
        const relogin = vi.fn((_opts?: { retryAfterLogin?: boolean; event?: MouseEvent }) => Promise.resolve());
        const expired = { id: "acct-1", name: "work", display_name: "work", status: "expired" };
        const c = mount({
            account: {
                currentAccount: () => expired,
                switchCandidates: () => [],
                bindCandidates: () => [],
                switchToAccount: () => {},
                onBindAccount: () => {},
                onSwitchAccount: () => {},
                signInAnother: () => {},
            authEmail: () => undefined,
            },
            status: { authUrl: () => null, flowRunning: () => false, relogin, loginViaTerminal: () => Promise.resolve() },
        });
        // A pre-launch auth record with an expired linked account is sign_in_expired, not no_account;
        // no turn ran, so logging in must not resend an old message.
        c.setFailure({ at: NOW - 1000, turnAttempted: false, data: { code: "auth", title: "Login required", detail: "", retryable: false } });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const prelaunch = c.result().view()!;
        expect(prelaunch.descriptor.kind).toBe("sign_in_expired");
        const click = new MouseEvent("click");
        prelaunch.primary!.onClick(click);
        expect(relogin).toHaveBeenLastCalledWith({ retryAfterLogin: false, event: click });

        // A real turn's 401 keeps the retry, and the click is still forwarded.
        const signedOut = mount({
            status: { authUrl: () => null, flowRunning: () => false, relogin, loginViaTerminal: () => Promise.resolve() },
        });
        signedOut.setFailure({ at: NOW - 1000, turnAttempted: true, data: { code: "auth", title: "Login required", detail: "", retryable: false } });
        signedOut.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(signedOut.result().view()?.descriptor.kind).toBe("signed_out");
        const click2 = new MouseEvent("click");
        signedOut.result().view()!.primary!.onClick(click2);
        expect(relogin).toHaveBeenLastCalledWith({ retryAfterLogin: true, event: click2 });
    });

    it("signed out with a linked account it can adopt: Use an existing account binds it", async () => {
        const onBindAccount = vi.fn();
        const linked = { id: "acct-1", name: "work", display_name: "Work", status: "valid" };
        const c = mount({
            // switchCandidates excludes the linked account while signed out; bindCandidates includes it.
            account: {
                currentAccount: () => linked,
                switchCandidates: () => [],
                bindCandidates: () => [linked],
                switchToAccount: () => {},
                onBindAccount,
                onSwitchAccount: () => {},
                signInAnother: () => {},
                authEmail: () => undefined,
            },
        });
        c.setFailure({ at: NOW - 1000, turnAttempted: true, data: { code: "auth", title: "Login required", detail: "", retryable: false } });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        const view = c.result().view()!;
        expect(view.descriptor.kind).toBe("signed_out");
        const use = view.actions.find((a) => a.id === "use_account");
        expect(use).toBeDefined();
        use!.onClick(new MouseEvent("click"));
        expect(onBindAccount).toHaveBeenCalledTimes(1);
    });

    it("names a rejected key by its name when it has no display name", async () => {
        const key = { id: "acct-k", name: "Demo key", display_name: "", kind: "api_key", provider: "anthropic", status: "invalid" };
        const c = mount({
            account: {
                currentAccount: () => key,
                switchCandidates: () => [],
                bindCandidates: () => [],
                switchToAccount: () => {},
                onBindAccount: () => {},
                onSwitchAccount: () => {},
                signInAnother: () => {},
                authEmail: () => undefined,
            },
        });
        c.setFailure({ at: NOW - 1000, turnAttempted: true, data: { code: "auth", title: "Login required", detail: "", retryable: false } });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().rejectedKey()).toEqual({ name: "Demo key", service: "Anthropic" });
    });

    it("Try again takes a refused turn's failure off the pane, so the next message goes", async () => {
        const dispatched: string[] = [];
        const [failure, setFailure] = createSignal<unknown>(null);
        const key = { id: "acct-k", name: "Demo key", display_name: "", kind: "api_key", provider: "anthropic", status: "valid" };
        const c = mount({
            paneModel: {
                state: {
                    get failure() {
                        return failure();
                    },
                    turnPhase: { kind: "Idle" },
                },
                document: () => [],
                dispatchPane: (command: { type: string }) => {
                    dispatched.push(command.type);
                    if (command.type === "FailureCleared") setFailure(null);
                },
            },
            account: {
                currentAccount: () => key,
                switchCandidates: () => [],
                bindCandidates: () => [],
                switchToAccount: () => {},
                onBindAccount: () => {},
                onSwitchAccount: () => {},
                signInAnother: () => {},
                authEmail: () => undefined,
            },
        });
        setFailure({ at: NOW - 1000, turnAttempted: true, data: { code: "auth", title: "Authentication failed", detail: "", retryable: false } });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().rejectedKey()).not.toBeNull();
        const again = c.result().view()!.actions.find((a) => a.id === "try_key")!;
        expect(again.label).toBe("Try again");
        again.onClick(new MouseEvent("click"));
        await vi.advanceTimersByTimeAsync(0);
        expect(dispatched).toContain("FailureCleared");
        expect(c.result().rejectedKey()).toBeNull();
    });

    it("gives a held message back to the box when the Signed out panel is dismissed", async () => {
        const box: string[] = [];
        const unregister = registerComposerRestore("b1", (text) => box.push(text));
        rememberRefusedSend("b1", { text: "are you there", attachments: [] });
        const c = mount();
        c.setFailure({ at: NOW - 1000, turnAttempted: true, data: { code: "auth", title: "Login required", detail: "", retryable: false } });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("signed_out");
        c.result().view()!.onDismiss();
        await vi.advanceTimersByTimeAsync(0);
        expect(box).toEqual(["are you there"]);
        expect(refusedSendOf("b1")).toBeUndefined();
        unregister();
        forgetRefusedSend("b1");
    });

    // The panel does not stand in for this row: it shows again once the panel is gone, and can still send.
    it.each([
        ["open_in_other_pane", { code: "open_in_other_pane", title: "Open in another pane", detail: "", retryable: false }],
        ["a message that was not sent", refusedMessageFailure("no controller for block b1")],
    ])("leaves the message kept when the row under a dismissed panel stays: %s", async (_row, data) => {
        const box: string[] = [];
        const unregister = registerComposerRestore("b1", (text) => box.push(text));
        h.setServices!([{ service: "model_api:claude", state: "offline" }]);
        rememberRefusedSend("b1", { text: "are you there", attachments: [] });
        const c = mount();
        c.setFailure({ at: NOW - 1000, turnAttempted: true, data });
        c.setVerdict("active");
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.kind).toBe("api_offline");
        c.result().view()!.onDismiss();
        await vi.advanceTimersByTimeAsync(0);
        expect(box).toEqual([]);
        expect(refusedSendOf("b1")?.text).toBe("are you there");
        unregister();
        forgetRefusedSend("b1");
    });

    it("refreshes the busy-retry countdown about every 5 s while shown, and stops once it clears", async () => {
        const [retry, setRetry] = createSignal<{
            attempt: number;
            maxRetries: number;
            nextRetryAt: number;
            errorStatus?: number;
            error?: string;
        } | null>({
            attempt: 1,
            maxRetries: 16,
            nextRetryAt: NOW + 30_000,
            errorStatus: 529,
            error: "overloaded_error",
        });
        const c = mount({
            offline: { held: () => [], apiRetry: retry, willAutoRelease: () => true, sendNow: () => Promise.resolve(), cancel: () => {}, notices: () => [] },
        });
        await vi.advanceTimersByTimeAsync(PANEL_DEBOUNCE_MS + 100);
        expect(c.result().view()?.descriptor.title).toBe("Claude is busy");
        expect(c.result().view()?.descriptor.sentence).toBe("Trying again in about 30 s.");

        // 25 s into the 30 s wait: 5 s left -> "a few seconds" (without waiting for the 60 s clock tick).
        await vi.advanceTimersByTimeAsync(23_400);
        expect(c.result().view()?.descriptor.sentence).toBe("Trying again in a few seconds.");

        // Clearing the retry stops the 5 s refresh timer.
        setRetry(null);
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
    });

    it("shows the turn-running held-waiting state with no Send now while a turn runs, and restores Send now when idle", async () => {
        const [held, setHeld] = createSignal([{ id: "h1", text: "after this turn", heldAt: NOW }]);
        const c = mount({
            offline: { held, apiRetry: () => null, willAutoRelease: () => true, sendNow: () => Promise.resolve(), cancel: () => {}, notices: () => [] },
        });
        c.setTurnPhase({ kind: "Streaming" });
        await vi.advanceTimersByTimeAsync(0);
        const workingView = c.result().view()!;
        expect(workingView.descriptor.kind).toBe("held_waiting");
        expect(workingView.descriptor.title).toBe("Messages waiting");
        expect(workingView.descriptor.sentence).toBe("This message goes out when the current turn ends.");
        expect(workingView.primary).toBeUndefined();
        expect(workingView.actions).toEqual([]);
        expect(workingView.onSendNow).toBeUndefined();

        // Once the turn ends and the held message is released, the panel clears; if still held while idle, Send now returns.
        c.setTurnPhase({ kind: "Idle" });
        await vi.advanceTimersByTimeAsync(0);
        const idleView = c.result().view()!;
        expect(idleView.descriptor.primary).toBe("send_now");
        expect(idleView.primary?.id).toBe("send_now");
        expect(idleView.onSendNow).toBeDefined();
        setHeld([]);
        await vi.advanceTimersByTimeAsync(0);
        expect(c.result().view()).toBeNull();
    });

    it("keeps Send now on the held list while a turn is retrying (api_offline)", async () => {
        const sendNow = vi.fn(() => Promise.resolve());
        const c = mount({
            offline: {
                held: () => [{ id: "h1", text: "interrupt retry", heldAt: NOW }],
                apiRetry: () => ({
                    attempt: 1,
                    maxRetries: 16,
                    nextRetryAt: NOW + 30_000,
                    errorStatus: 529,
                    error: "overloaded_error",
                }),
                willAutoRelease: () => false,
                sendNow,
                cancel: () => {},
                notices: () => [],
            },
        });
        c.setTurnPhase({ kind: "Streaming" });
        await vi.advanceTimersByTimeAsync(0);
        const view = c.result().view()!;
        expect(view.descriptor.kind).toBe("api_offline");
        expect(view.descriptor.primary).toBe("stop_retrying");
        expect(view.onSendNow).toBeDefined();
        view.onSendNow!();
        expect(sendNow).toHaveBeenCalledTimes(1);
    });

    it("with the real offline input: sends a held message once when the turn ends, and says still held for unconfirmed or paused sends", async () => {
        const disposers: Array<() => void> = [];
        const makeRealOffline = (outcome: DeliveryOutcome) =>
            createRoot((dispose) => {
                disposers.push(dispose);
                const [retrying, setRetrying] = createSignal(false);
                const [working, setWorking] = createSignal(false);
                const [stored, setStored] = createSignal<HeldInput[]>([]);
                const delivered: string[] = [];
                const offline = createOfflineInput({
                    retrying,
                    api: () => "online",
                    ready: () => true,
                    working,
                    document: () => [],
                    send: async (text) => {
                        delivered.push(text);
                    },
                    deliver: async (text) => {
                        if (outcome !== "rejected") delivered.push(text);
                        return outcome;
                    },
                    stop: () => {},
                    storage: { held: stored, saveHeld: setStored },
                    lock: keyedLock(new Map(), "b1"),
                    now: () => NOW,
                });
                return { offline, setRetrying, setWorking, delivered };
            });

        try {
            // 1. Busy wait -> resent turn runs -> turn ends: held message goes out exactly once.
            const normal = makeRealOffline("accepted");
            normal.setRetrying(true);
            await normal.offline.submit("after this turn");
            normal.setWorking(true);
            normal.setRetrying(false);
            const c1 = mount({
                offline: { ...normal.offline, apiRetry: () => null },
            });
            c1.setTurnPhase({ kind: "Streaming" });
            await vi.advanceTimersByTimeAsync(0);
            expect(c1.result().view()?.descriptor.sentence).toBe("This message goes out when the current turn ends.");
            expect(c1.result().view()?.actions.map((a) => a.id)).not.toContain("send_now");
            expect(normal.delivered).toEqual([]);

            normal.setWorking(false);
            c1.setTurnPhase({ kind: "Idle" });
            await vi.advanceTimersByTimeAsync(0);
            await Promise.resolve();
            expect(normal.delivered).toEqual(["after this turn"]);
            expect(c1.result().view()).toBeNull();

            // 2. Unconfirmed send (timed out / unknown): won't auto-release, so panel says still held while turn runs.
            const unconfirmed = makeRealOffline("unknown");
            unconfirmed.setRetrying(true);
            await unconfirmed.offline.submit("may have gone");
            unconfirmed.setRetrying(false);
            await vi.advanceTimersByTimeAsync(0);
            await Promise.resolve();
            unconfirmed.setWorking(true);
            const c2 = mount({
                offline: { ...unconfirmed.offline, apiRetry: () => null },
            });
            c2.setTurnPhase({ kind: "Streaming" });
            await vi.advanceTimersByTimeAsync(0);
            expect(c2.result().view()?.descriptor.title).toBe("Messages waiting");
            expect(c2.result().view()?.descriptor.sentence).toBe("This message is still held. You can send it when the current turn ends.");
            expect(c2.result().view()?.actions.map((a) => a.id)).not.toContain("send_now");
            expect(c2.result().view()?.onSendNow).toBeUndefined();

            // 3. Refused send (paused): won't auto-release, so panel says still held (plural with 2 messages).
            const refused = makeRealOffline("rejected");
            refused.setRetrying(true);
            await refused.offline.submit("first held");
            await refused.offline.submit("second held");
            refused.setRetrying(false);
            await vi.advanceTimersByTimeAsync(0);
            await Promise.resolve();
            refused.setWorking(true);
            const c3 = mount({
                offline: { ...refused.offline, apiRetry: () => null },
            });
            c3.setTurnPhase({ kind: "Streaming" });
            await vi.advanceTimersByTimeAsync(0);
            expect(c3.result().view()?.descriptor.title).toBe("Messages waiting");
            expect(c3.result().view()?.descriptor.sentence).toBe("These messages are still held. You can send them when the current turn ends.");
            expect(c3.result().view()?.actions.map((a) => a.id)).not.toContain("send_now");
            expect(c3.result().view()?.onSendNow).toBeUndefined();

            // 4. Two held messages, first delivery held open while turn runs: the in-flight unconfirmed mark
            // must not make the second message flash "still held", and resolving "unknown" must not resend.
            let resolveFirst!: (outcome: DeliveryOutcome) => void;
            const inflightDelivered: string[] = [];
            const inflight = createRoot((dispose) => {
                disposers.push(dispose);
                const [retrying, setRetrying] = createSignal(true);
                const [working, setWorking] = createSignal(false);
                const [stored, setStored] = createSignal<HeldInput[]>([]);
                const offline = createOfflineInput({
                    retrying,
                    api: () => "online",
                    ready: () => true,
                    working,
                    document: () => [],
                    send: async (text) => {
                        inflightDelivered.push(text);
                    },
                    deliver: (text) => {
                        inflightDelivered.push(text);
                        return new Promise<DeliveryOutcome>((resolve) => {
                            resolveFirst = resolve;
                        });
                    },
                    stop: () => {},
                    storage: { held: stored, saveHeld: setStored },
                    lock: keyedLock(new Map(), "b1-inflight"),
                    now: () => NOW,
                });
                return { offline, setRetrying, setWorking };
            });
            await inflight.offline.submit("first in flight");
            await inflight.offline.submit("second waiting");
            inflight.setRetrying(false);
            await vi.advanceTimersByTimeAsync(0);
            inflight.setWorking(true);
            const c4 = mount({
                offline: { ...inflight.offline, apiRetry: () => null },
            });
            c4.setTurnPhase({ kind: "Streaming" });
            await vi.advanceTimersByTimeAsync(0);
            expect(inflightDelivered).toEqual(["first in flight"]);
            expect(c4.result().view()?.descriptor.sentence).toBe("This message goes out when the current turn ends.");

            // If that in-flight delivery times out ("unknown"), inFlight clears and nothing is sent again.
            resolveFirst("unknown");
            await vi.advanceTimersByTimeAsync(0);
            await Promise.resolve();
            expect(c4.result().view()?.descriptor.sentence).toBe("These messages are still held. You can send them when the current turn ends.");
            inflight.setWorking(false);
            c4.setTurnPhase({ kind: "Idle" });
            await vi.advanceTimersByTimeAsync(0);
            await Promise.resolve();
            expect(inflightDelivered).toEqual(["first in flight"]);
        } finally {
            for (const dispose of disposers) dispose();
        }
    });

    it("while the API is still unchecked during a running turn, says the held message goes out by itself without releasing early", async () => {
        const disposers: Array<() => void> = [];
        try {
            const unknownDelivered: string[] = [];
            const unknownHold = createRoot((dispose) => {
                disposers.push(dispose);
                const [working, setWorking] = createSignal(true);
                const [stored, setStored] = createSignal<HeldInput[]>([]);
                const offline = createOfflineInput({
                    retrying: () => false,
                    api: () => "unknown",
                    ready: () => true,
                    working,
                    document: () => [],
                    send: async (text) => {
                        unknownDelivered.push(text);
                    },
                    deliver: async (text) => {
                        unknownDelivered.push(text);
                        return "accepted";
                    },
                    stop: () => {},
                    storage: { held: stored, saveHeld: setStored },
                    lock: keyedLock(new Map(), "b1-unknown"),
                    now: () => NOW,
                });
                return { offline, setWorking };
            });
            await unknownHold.offline.submit("while api unchecked");
            const c = mount({
                offline: { ...unknownHold.offline, apiRetry: () => null },
            });
            c.setTurnPhase({ kind: "Streaming" });
            await vi.advanceTimersByTimeAsync(0);
            expect(c.result().view()?.descriptor.kind).toBe("held_waiting");
            expect(c.result().view()?.descriptor.sentence).toBe("This message goes out when the current turn ends.");
            // Even if the pane goes idle while API is still unchecked, releaseOne still respects holding().
            unknownHold.setWorking(false);
            await vi.advanceTimersByTimeAsync(0);
            expect(unknownDelivered).toEqual([]);
        } finally {
            for (const dispose of disposers) dispose();
        }
    });

    it("while a held message begins releasing before turnPhase updates, does not flash the idle panel or Send now", async () => {
        const disposers: Array<() => void> = [];
        try {
            let resolveRelease!: (outcome: DeliveryOutcome) => void;
            const releaseRace = createRoot((dispose) => {
                disposers.push(dispose);
                const [retrying, setRetrying] = createSignal(true);
                const [stored, setStored] = createSignal<HeldInput[]>([]);
                const offline = createOfflineInput({
                    retrying,
                    api: () => "online",
                    ready: () => true,
                    working: () => false,
                    document: () => [],
                    send: async () => {},
                    deliver: () =>
                        new Promise<DeliveryOutcome>((resolve) => {
                            resolveRelease = resolve;
                        }),
                    stop: () => {},
                    storage: { held: stored, saveHeld: setStored },
                    lock: keyedLock(new Map(), "b1-release-race"),
                    now: () => NOW,
                });
                return { offline, setRetrying };
            });
            await releaseRace.offline.submit("first releasing");
            await releaseRace.offline.submit("second still waiting");
            const c = mount({
                offline: { ...releaseRace.offline, apiRetry: () => null },
            });
            // Keep turnPhase Idle to model the gap before TurnStart reaches the reducer.
            c.setTurnPhase({ kind: "Idle" });
            releaseRace.setRetrying(false);
            await vi.advanceTimersByTimeAsync(0);
            const midRelease = c.result().view()!;
            expect(midRelease.descriptor.kind).toBe("held_waiting");
            expect(midRelease.descriptor.sentence).toBe("This message goes out when the current turn ends.");
            expect(midRelease.primary).toBeUndefined();
            expect(midRelease.onSendNow).toBeUndefined();
            resolveRelease("accepted");
            await vi.advanceTimersByTimeAsync(0);
        } finally {
            for (const dispose of disposers) dispose();
        }
    });
});
