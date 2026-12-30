// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const sent: string[] = [];
let answer: (command: string) => unknown = () => ({ ok: true });

vi.mock("@/app/store/rpc-util-base", () => ({
    sendRpcCommand: (_open: unknown, msg: RpcMessage) => {
        sent.push(msg.command);
        const gen = (async function* () {
            yield null;
            const v = answer(msg.command);
            if (v instanceof Error) throw v;
            return v;
        })();
        void gen.next(); // primed, as the real one is
        return gen;
    },
    sendRpcResponse: () => {},
}));

import {
    expectOperatorProof,
    isOperatorCommand,
    isOperatorProofSettled,
    operatorProofReady,
    onOperatorProofAfterFailure,
    operatorProofOutcome,
    proveOperatorConnection,
    reproveAfterRefusedInput,
    resetOperatorProofForTests,
    sendAsOperator,
    setOperatorRefusalHandler,
    sendRetryingUnproven,
    waitsForProof,
} from "./operator-proof";
import { RpcClient } from "./rpc-client";

const UNPROVEN = "FORBIDDEN: only the operator acts on Kanban tasks (this connection isn't the AgentMux window)";

function deferred<T = void>() {
    let resolve!: (v: T) => void;
    const promise = new Promise<T>((r) => (resolve = r));
    return { promise, resolve };
}

beforeEach(() => {
    resetOperatorProofForTests();
    sent.length = 0;
    answer = () => ({ ok: true });
});

afterEach(() => {
    vi.useRealTimers();
});

describe("operator proof", () => {
    it("hands the host the nonce srv issued on this connection", async () => {
        const attest = vi.fn(async (_nonce: string) => {});
        const proven = await proveOperatorConnection({ challenge: async () => ({ nonce: "n-1" }), attest });
        expect(proven).toBe(true);
        expect(attest).toHaveBeenCalledWith("n-1");
        await expect(operatorProofReady()).resolves.toBe(true);
    });

    it("does nothing without a host to vouch", async () => {
        const challenge = vi.fn(async () => ({ nonce: "n" }));
        await expect(proveOperatorConnection({ challenge })).resolves.toBe(false);
        expect(challenge).not.toHaveBeenCalled();
        await expect(operatorProofReady()).resolves.toBe(false);
    });

    it("reports a refused proof as unproven instead of throwing", async () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const proven = await proveOperatorConnection({
            challenge: async () => ({ nonce: "n" }),
            attest: async () => {
                throw new Error("srv refused the proof");
            },
        });
        expect(proven).toBe(false);
        warn.mockRestore();
    });

    it("holds operator RPCs made before the first connection is proven", async () => {
        expectOperatorProof();
        const send = vi.fn(async () => "done");
        const result = sendAsOperator(send);
        await Promise.resolve();
        expect(send).not.toHaveBeenCalled();

        const hostAnswered = deferred();
        void proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest: () => hostAnswered.promise });
        await Promise.resolve();
        expect(send).not.toHaveBeenCalled();
        hostAnswered.resolve();
        await expect(result).resolves.toBe("done");
        expect(send).toHaveBeenCalledTimes(1);
    });

    it("sends anyway once the wait for a proof runs out", async () => {
        vi.useFakeTimers();
        expectOperatorProof();
        const send = vi.fn(async () => "sent");
        const result = sendAsOperator(send);
        await vi.advanceTimersByTimeAsync(10_000);
        await expect(result).resolves.toBe("sent");
    });

    it("proves the connection again every few minutes, before a lease lapses, and not for a closed one", async () => {
        vi.useFakeTimers();
        let open = true;
        const attest = vi.fn(async (_nonce: string) => {});
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest, connected: () => open });
        expect(attest).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(3 * 60_000);
        expect(attest).toHaveBeenCalledTimes(2);
        await vi.advanceTimersByTimeAsync(3 * 60_000);
        expect(attest).toHaveBeenCalledTimes(3);
        open = false;
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        expect(attest).toHaveBeenCalledTimes(3);
    });

    it("does not renew when there is no host to vouch, and tries a refused proof only a few more times", async () => {
        vi.useFakeTimers();
        const challenge = vi.fn(async () => ({ nonce: "n" }));
        await proveOperatorConnection({ challenge });
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        expect(challenge).not.toHaveBeenCalled();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const attest = vi.fn(async (_nonce: string) => {
            throw new Error("refused");
        });
        await proveOperatorConnection({ challenge, attest });
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        // The first try and four retries, none after that.
        expect(attest).toHaveBeenCalledTimes(5);
        await expect(operatorProofOutcome()).resolves.toBe(false);
        warn.mockRestore();
    });

    it("tries a failed proof again after a wait and reports it given when a later try lands", async () => {
        vi.useFakeTimers();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        let fail = 2;
        const attest = vi.fn(async (_nonce: string) => {
            if (fail-- > 0) throw new Error("host not ready");
        });
        const first = await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest });
        expect(first).toBe(false);
        const outcome = operatorProofOutcome();
        let landed: boolean | null = null;
        void outcome.then((v) => (landed = v));
        await vi.advanceTimersByTimeAsync(4_000);
        expect(attest).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(1_500);
        expect(attest).toHaveBeenCalledTimes(2);
        expect(landed).toBeNull();
        await vi.advanceTimersByTimeAsync(15_000);
        expect(attest).toHaveBeenCalledTimes(3);
        expect(landed).toBe(true);
        expect(isOperatorProofSettled()).toBe(true);
        warn.mockRestore();
    });

    it("stops trying a failed proof once the connection closed or a newer one took over", async () => {
        vi.useFakeTimers();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        let open = true;
        const attest = vi.fn(async (_nonce: string) => {
            throw new Error("refused");
        });
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest, connected: () => open });
        open = false;
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        expect(attest).toHaveBeenCalledTimes(1);

        const older = vi.fn(async (_nonce: string) => {
            throw new Error("refused");
        });
        await proveOperatorConnection({ challenge: async () => ({ nonce: "b" }), attest: older });
        const newer = vi.fn(async (_nonce: string) => {});
        await proveOperatorConnection({ challenge: async () => ({ nonce: "c" }), attest: newer });
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        expect(older).toHaveBeenCalledTimes(1);
        warn.mockRestore();
    });

    it("tells its listeners when a proof lands on a retry, and not when the first try gives it", async () => {
        vi.useFakeTimers();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const heard = vi.fn();
        const stop = onOperatorProofAfterFailure(heard);
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest: async () => {} });
        await vi.advanceTimersByTimeAsync(10_000);
        expect(heard).not.toHaveBeenCalled();
        let fail = 1;
        const attest = async () => {
            if (fail-- > 0) throw new Error("not yet");
        };
        await proveOperatorConnection({ challenge: async () => ({ nonce: "b" }), attest });
        await vi.advanceTimersByTimeAsync(5_100);
        expect(heard).toHaveBeenCalledTimes(1);
        stop();
        warn.mockRestore();
    });

    it("does not run two retry loops when a re-proof takes over while an attempt is in flight", async () => {
        vi.useFakeTimers();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const attest = vi.fn(async (_nonce: string) => {
            throw new Error("refused");
        });
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest });
        await vi.advanceTimersByTimeAsync(5_100); // the first retry runs, and fails
        expect(attest).toHaveBeenCalledTimes(2);
        void reproveAfterRefusedInput(UNPROVEN); // a takeover with the same deps: a new try and a new loop
        await vi.advanceTimersByTimeAsync(10 * 60_000);
        // The takeover's try, then its own four retries: the old loop stopped instead of running beside it.
        expect(attest).toHaveBeenCalledTimes(2 + 5);
        warn.mockRestore();
    });

    it("gives a refused keystroke's re-proof the same eventual outcome, and nothing for another error or no host", async () => {
        vi.useFakeTimers();
        expect(reproveAfterRefusedInput("something else")).toBeNull();
        expect(reproveAfterRefusedInput(UNPROVEN)).toBeNull();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        let fail = 2;
        const attest = vi.fn(async (_nonce: string) => {
            if (fail-- > 0) throw new Error("not yet");
        });
        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest });
        const refused = reproveAfterRefusedInput(UNPROVEN);
        expect(refused).not.toBeNull();
        expect(reproveAfterRefusedInput(UNPROVEN)).toBe(refused);
        await vi.advanceTimersByTimeAsync(10_000);
        await expect(refused).resolves.toBe(true);
        warn.mockRestore();
    });

    it("sends once more when a reconnect started a new connection meanwhile", async () => {
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest: async () => {} });
        let calls = 0;
        const result = sendAsOperator(async () => {
            calls++;
            if (calls === 1) {
                // The socket reconnected before this reached srv.
                void proveOperatorConnection({ challenge: async () => ({ nonce: "b" }), attest: async () => {} });
                throw new Error(UNPROVEN);
            }
            return "ok";
        });
        await expect(result).resolves.toBe("ok");
        expect(calls).toBe(2);
    });

    it("proves the same connection again when its proof lapsed, and sends once more, once", async () => {
        const attest = vi.fn(async (_nonce: string) => {});
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest });
        let calls = 0;
        const send = vi.fn(async () => {
            calls++;
            if (calls === 1) throw new Error(UNPROVEN);
            return "ok";
        });
        await expect(sendAsOperator(send)).resolves.toBe("ok");
        expect(send).toHaveBeenCalledTimes(2);
        expect(attest).toHaveBeenCalledTimes(2);
    });

    it("sends no more than once more when the refusal stands, and tells the person", async () => {
        const seen: string[] = [];
        setOperatorRefusalHandler((r) => seen.push(`${r.unproven}:${r.message}`));
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest: async () => {} });
        const send = vi.fn(async () => {
            throw new Error(UNPROVEN);
        });
        await expect(sendAsOperator(send)).rejects.toThrow(UNPROVEN);
        expect(send).toHaveBeenCalledTimes(2);
        expect(seen).toEqual([`true:${UNPROVEN}`]);
    });

    it("tells the person when the proof cannot be made again, without sending twice", async () => {
        const seen: string[] = [];
        setOperatorRefusalHandler((r) => seen.push(r.message));
        let ok = true;
        await proveOperatorConnection({
            challenge: async () => ({ nonce: "a" }),
            attest: async () => {
                if (!ok) throw new Error("signed out");
            },
        });
        ok = false;
        const send = vi.fn(async () => {
            throw new Error(UNPROVEN);
        });
        await expect(sendAsOperator(send)).rejects.toThrow(UNPROVEN);
        expect(send).toHaveBeenCalledTimes(1);
        expect(seen).toHaveLength(1);
    });

    it("hands any operator-only refusal to the handler, and no other error", async () => {
        const seen: string[] = [];
        setOperatorRefusalHandler((r) => seen.push(`${r.unproven}:${r.message}`));
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest: async () => {} });
        await expect(
            sendAsOperator(async () => {
                throw new Error("FORBIDDEN: change the seat");
            })
        ).rejects.toThrow("change the seat");
        await expect(
            sendAsOperator(async () => {
                throw new Error("timeout");
            })
        ).rejects.toThrow("timeout");
        expect(seen).toEqual(["false:FORBIDDEN: change the seat"]);
    });

    it("proves a lapsed connection again once when several sends are refused together", async () => {
        const attest = vi.fn(async (_nonce: string) => {});
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest });
        const make = () => {
            let calls = 0;
            return vi.fn(async () => {
                calls++;
                if (calls === 1) throw new Error(UNPROVEN);
                return "ok";
            });
        };
        await expect(Promise.all([sendAsOperator(make()), sendAsOperator(make()), sendAsOperator(make())])).resolves.toEqual(["ok", "ok", "ok"]);
        expect(attest).toHaveBeenCalledTimes(2);
    });

    it("resends an unlisted command once srv says the connection is unproven and it is then proven", async () => {
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest: async () => {} });
        let calls = 0;
        const send = vi.fn(async () => {
            calls++;
            if (calls === 1) throw new Error(UNPROVEN);
            return "ok";
        });
        await expect(sendRetryingUnproven(send)).resolves.toBe("ok");
        expect(send).toHaveBeenCalledTimes(2);
        const other = vi.fn(async () => {
            throw new Error("FORBIDDEN: something else");
        });
        await expect(sendRetryingUnproven(other)).rejects.toThrow("something else");
        expect(other).toHaveBeenCalledTimes(1);
    });

    it("proves a lapsed connection again for an unlisted command too, though it was proven before", async () => {
        const attest = vi.fn(async (_nonce: string) => {});
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest });
        let calls = 0;
        const send = vi.fn(async () => {
            calls++;
            if (calls === 1) throw new Error(UNPROVEN);
            return "ok";
        });
        await expect(sendRetryingUnproven(send)).resolves.toBe("ok");
        expect(attest).toHaveBeenCalledTimes(2);
    });

    it("does not prove again with an earlier connection's host while a new connection's proof is expected", async () => {
        const attest = vi.fn(async (_nonce: string) => {});
        await proveOperatorConnection({ challenge: async () => ({ nonce: "a" }), attest });
        expectOperatorProof();
        vi.useFakeTimers();
        const send = vi.fn(async () => {
            throw new Error(UNPROVEN);
        });
        const result = sendAsOperator(send);
        const settled = expect(result).rejects.toThrow(UNPROVEN);
        await vi.advanceTimersByTimeAsync(10_000);
        await settled;
        expect(attest).toHaveBeenCalledTimes(1);
    });

    it("names the commands srv keeps for the window: every one that is not open", () => {
        for (const c of [
            "kanban.act",
            "jobs.act",
            "jobs.save",
            "jobs.templates.approve",
            "agent.setSeat",
            "identity.account.move_agents",
            "tower.sample",
            "gpu.sample",
            "jobs.templates.install",
            "jobs.templates.uninstall",
            "jobs.templates.catalog",
            "jobs.templates.catalog.install",
            "fleet.broadcast",
            "agent.pane.unregister",
            "agent.takeover",
            "agent.move-here",
            "agent.move-to-computer",
            "agent.bring-back",
            "agent.move-status",
            "agent.retire",
            "agentanswer",
            "agentcancel",
            "tooldecision",
            // Reads of another agent's words and the person's own state are the window's too.
            "agent.output",
            "getmemory",
            "getmeta",
            "jobs.get",
            "controllerinput",
            "setmeta",
        ]) {
            expect(isOperatorCommand(c)).toBe(true);
        }
        // What any connection may call, and so what the window sends before its proof lands.
        for (const c of ["kanban.list", "operator.challenge", "jobs.list", "getfullconfig", "eventsub", "notify.ack", "setconfig"]) {
            expect(isOperatorCommand(c)).toBe(false);
        }
    });
});

describe("which calls wait for the proof", () => {
    it("holds a subscription or history read of any event but the launcher's, and sends those at once", () => {
        for (const command of ["eventsub", "eventreadhistory"]) {
            expect(waitsForProof(command, { event: "blockfile", allscopes: true })).toBe(true);
            expect(waitsForProof(command, { event: "controllerstatus", scopes: ["block:x"] })).toBe(true);
            expect(waitsForProof(command, {})).toBe(true);
            expect(waitsForProof(command, null)).toBe(true);
            for (const event of ["notification", "notification:retract", "notification:state"]) {
                expect(waitsForProof(command, { event })).toBe(false);
            }
        }
        expect(waitsForProof("eventunsub", "blockfile")).toBe(false);
        expect(waitsForProof("getmemory", null)).toBe(true);
        expect(waitsForProof("getfullconfig", null)).toBe(false);
    });
});

describe("RpcClient and the proof", () => {
    it("waits for the proof before sending an operator RPC, and not for others", async () => {
        expectOperatorProof();
        const client = new RpcClient("tab:test");
        const act = client.rpcCall("kanban.act", { action: "create" }, {});
        const list = client.rpcCall("kanban.list", {}, {});
        await Promise.resolve();
        expect(sent).toEqual(["kanban.list"]);
        await list;

        await proveOperatorConnection({ challenge: async () => ({ nonce: "n" }), attest: async () => {} });
        await act;
        expect(sent).toEqual(["kanban.list", "kanban.act"]);
    });
});
