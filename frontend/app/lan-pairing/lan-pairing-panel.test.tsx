// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Swarm's pairing section, step by step (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md sections 4, 6, 8 and 10). */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LanInstance } from "@/types/rpc/LanInstance";
import { LanPairingPanel } from "./lan-pairing-panel";
import { createPairingState, type LegacyPeer, type Pairing, type PairingAction, type PairingList, type PairSession } from "./lan-pairing-state";

afterEach(cleanup);

const ME = { install_id: "amx-me", person_id: "loc:1", name: "Sam" };
const SEND_ERROR = "error sending request for url (http://192.0.2.5:29700/agentmux/lan/pairing/accept)";

function session(over: Partial<PairSession> = {}): PairSession {
    return {
        sid: "s1",
        role: "asked",
        phase: "hello",
        install_id: "amx-pat",
        person_id: "loc:2",
        name: "Pat",
        host: "pats-laptop",
        same_account: false,
        mode: "type",
        code: null,
        tries_left: 3,
        my_relation: null,
        their_relation: null,
        failed: null,
        expires_at: Math.floor(Date.now() / 1000) + 90,
        ...over,
    };
}

function pairing(over: Partial<Pairing> = {}): Pairing {
    return {
        install_id: "amx-pat",
        host: "pats-laptop",
        person_id: "loc:2",
        name: "Pat",
        nickname: "",
        relation: "other",
        made: "code",
        paired_at: 1_700_000_000,
        last_seen_at: Math.floor(Date.now() / 1000) - 5,
        shared: [],
        shared_with_me: [],
        ...over,
    };
}

function legacy(over: Partial<LegacyPeer> = {}): LegacyPeer {
    return { install_id: "amx-old", host: "stockroom", agents: ["clare"], state: "legacy", why: "", ends_at: Math.floor(Date.now() / 1000) + 5 * 86400, ...over };
}

function machine(over: Partial<PairingList> = {}, peers: Partial<LanInstance>[] = [], agents: string[] = ["Clare", "Masty"]) {
    const list: PairingList = { me: ME, sessions: [], pairings: [], refusals: [], legacy: [], ...over };
    const calls: PairingAction[] = [];
    const act = vi.fn(async (args: PairingAction) => {
        calls.push(args);
        return args.action === "list" ? list : {};
    });
    const state = createPairingState(act, false);
    render(() => <LanPairingPanel state={state} peers={() => peers as LanInstance[]} agents={() => agents.map((name) => ({ id: name.toLowerCase().replace(/ /g, "-"), name }))} />);
    return { calls, act };
}

const did = (calls: PairingAction[], action: string) => calls.find((c) => c.action === action);

describe("the pairing section", () => {
    it("is not there when there is nothing to say", async () => {
        machine();
        await waitFor(() => expect(screen.queryByTestId("lan-pair-section")).toBeNull());
    });

    it("shows a request with the name as a claim, and nothing happens until the person presses Pair", async () => {
        const { calls } = machine({ sessions: [session()] });
        const request = await screen.findByTestId("lan-pair-request");
        expect(request.textContent).toContain("Pat (claimed) on pats-laptop wants to pair");
        expect(request.textContent).toContain("only what that computer says");
        expect(did(calls, "accept")).toBeUndefined();
        fireEvent.click(screen.getByRole("button", { name: "Pair" }));
        await waitFor(() => expect(did(calls, "accept")).toMatchObject({ sid: "s1" }));
    });

    it("ignores a request on Ignore", async () => {
        const { calls } = machine({ sessions: [session()] });
        fireEvent.click(await screen.findByRole("button", { name: "Ignore" }));
        await waitFor(() => expect(did(calls, "ignore")).toMatchObject({ sid: "s1" }));
    });

    it("shows the asking person the code, large and in two groups, with the person to read it to", async () => {
        machine({ sessions: [session({ role: "asking", phase: "code", code: "048213" })] });
        const code = await screen.findByTestId("lan-pair-code");
        expect(code.textContent).toBe("048 213");
        expect(screen.getByTestId("lan-pair-session").textContent).toContain("Read this code to the person at Pat");
    });

    it("asks the asked person to type the code, and the button waits for six digits", async () => {
        const { calls } = machine({ sessions: [session({ phase: "code" })] });
        const box = await screen.findByLabelText("Six-digit pairing code");
        const confirm = screen.getByRole("button", { name: "Confirm" }) as HTMLButtonElement;
        expect(confirm.disabled).toBe(true);
        expect(screen.getByTestId("lan-pair-session").textContent).toContain("Type the code shown on Pat");
        fireEvent.input(box, { target: { value: "048 213" } });
        expect(confirm.disabled).toBe(false);
        fireEvent.click(confirm);
        await waitFor(() => expect(did(calls, "code")).toMatchObject({ sid: "s1", code: "048 213" }));
    });

    it("lets the asked person choose to compare instead, and then shows the same code and asks if it matches", async () => {
        const { calls } = machine({ sessions: [session({ phase: "code" })] });
        fireEvent.click(await screen.findByRole("button", { name: "Show it here instead" }));
        await waitFor(() => expect(did(calls, "show_here")).toMatchObject({ sid: "s1" }));
        cleanup();
        const second = machine({ sessions: [session({ phase: "code", mode: "compare", code: "048213" })] });
        expect((await screen.findByTestId("lan-pair-code")).textContent).toBe("048 213");
        fireEvent.click(screen.getByRole("button", { name: "It matches" }));
        await waitFor(() => expect(did(second.calls, "compare")).toMatchObject({ same: true }));
        fireEvent.click(screen.getByRole("button", { name: "It does not" }));
        await waitFor(() => expect(second.calls.filter((c) => c.action === "compare").pop()).toMatchObject({ same: false }));
    });

    it("asks whose machine it is once the code matched, saying what the other person answered", async () => {
        const { calls } = machine({ sessions: [session({ role: "asking", phase: "relation", their_relation: "other" })] });
        const panel = await screen.findByTestId("lan-pair-session");
        expect(panel.textContent).toContain("this is another person's computer");
        fireEvent.click(screen.getByRole("button", { name: "My own computer" }));
        await waitFor(() => expect(did(calls, "answer")).toMatchObject({ sid: "s1", relation: "own" }));
        fireEvent.click(screen.getByRole("button", { name: "Another person's computer" }));
        await waitFor(() => expect(calls.filter((c) => c.action === "answer").pop()).toMatchObject({ relation: "other" }));
    });

    it("leads with my own computer, and says why, only when the other computer proved it holds this computer's account", async () => {
        machine({ sessions: [session({ role: "asking", phase: "relation", same_account: true })] });
        expect((await screen.findByTestId("lan-pair-recommended")).textContent).toBe("Recommended: both computers are signed in to the same account.");
        expect(screen.getByRole("button", { name: "My own computer" }).className).toContain("ui-tone-accent");
        expect(screen.getByRole("button", { name: "Another person's computer" }).className).not.toContain("ui-tone-accent");
    });

    it("recommends nothing for a computer that only announces the same account id, for another account, or for a signed-out one", async () => {
        // The server sets the flag only after checking a proof; an announced id that matches is not one, so the id is not what decides.
        const acct = "acct:0123456789abcdef";
        for (const [mine, theirs] of [
            [acct, acct],
            [acct, "acct:fedcba9876543210"],
            ["loc:1", "loc:1"],
            [acct, "loc:2"],
        ]) {
            machine({ me: { ...ME, person_id: mine }, sessions: [session({ role: "asking", phase: "relation", person_id: theirs, same_account: false })] });
            await screen.findByTestId("lan-pair-own-line");
            expect(screen.queryByTestId("lan-pair-recommended")).toBeNull();
            expect(screen.getByRole("button", { name: "My own computer" }).className).not.toContain("ui-tone-accent");
            cleanup();
        }
    });

    it("does not offer another person's computer when both use one person ID, and offers a new ID", async () => {
        const { calls } = machine({ sessions: [session({ role: "asking", phase: "relation", shared_id: true, new_id_blocked: null })] });
        expect((await screen.findByTestId("lan-pair-shared-id")).textContent).toContain("Both computers use the same person ID.");
        expect((screen.getByRole("button", { name: "Another person's computer" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.click(screen.getByRole("button", { name: "Use a new ID on this computer" }));
        await waitFor(() => expect(did(calls, "new_id")).toBeTruthy());
    });

    it("says what to unpair first instead of offering a new ID", async () => {
        machine({ sessions: [session({ role: "asking", phase: "relation", shared_id: true, new_id_blocked: { reason: "own", names: ["stockroom"] } })] });
        expect((await screen.findByTestId("lan-pair-shared-id")).textContent).toContain("Unpair stockroom first.");
        expect(screen.queryByRole("button", { name: "Use a new ID on this computer" })).toBeNull();
    });

    it("says in one line that a pairing did not match, so a failed attempt is never silent", async () => {
        machine({ sessions: [session({ phase: "failed", failed: "the code was wrong three times" })] });
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toContain("A pairing with pats-laptop did not match.");
        expect(line.textContent).toContain("The code was wrong three times");
    });

    it("says the other computer couldn't be reached, not that the pairing did not match", async () => {
        machine({ sessions: [session({ phase: "failed", failed: `couldn't reach that machine: ${SEND_ERROR}` })] });
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toBe(
            "Couldn't reach pats-laptop, so the pairing didn't finish. A firewall is the likely cause: allow AgentMux on port 29700 there."
        );
    });

    it("ends the wait when the other computer could not connect back, names this computer's port and offers to try again", async () => {
        const failed = "couldn't connect back: couldn't reach that machine: error sending request for url (http://192.0.2.7:29701/agentmux/lan/pair/accept)";
        const { calls } = machine({ sessions: [session({ role: "asking", phase: "failed", failed })] }, [{ install_id: "amx-pat", hostname: "pats-laptop", address: "192.0.2.5" }]);
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toBe(
            "pats-laptop couldn't connect back to this computer, so the pairing didn't finish. A firewall here is the likely cause: allow AgentMux on port 29701 on this computer.Try again"
        );
        fireEvent.click(screen.getByRole("button", { name: "Try again" }));
        await waitFor(() => expect(did(calls, "ask")).toMatchObject({ install_id: "amx-pat" }));
    });

    it("says nobody answered in time, with no Try again while the other computer is not on the network", async () => {
        machine({ sessions: [session({ role: "asking", phase: "failed", failed: "no answer within two minutes" })] });
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toBe(
            "pats-laptop didn't answer within two minutes, so the pairing didn't finish. If Pair was pressed there, a firewall on this computer may be blocking AgentMux."
        );
    });

    it.each(["asking", "asked"] as const)("takes a code that ran out off the screen and offers to try again (%s side)", async (role) => {
        const { calls } = machine({ sessions: [session({ role, phase: "failed", failed: "the code ran out before it was entered", code: null })] }, [{ install_id: "amx-pat", hostname: "pats-laptop", address: "192.0.2.5" }]);
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toBe("The code with pats-laptop ran out, so the pairing didn't finish.Try again");
        expect(screen.queryByTestId("lan-pair-code")).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Try again" }));
        await waitFor(() => expect(did(calls, "ask")).toMatchObject({ install_id: "amx-pat" }));
    });

    it("says a firewall is the likely cause when the reason names no port", async () => {
        machine({ sessions: [session({ phase: "failed", failed: "couldn't reach that machine: operation was canceled" })] });
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toBe(
            "Couldn't reach pats-laptop, so the pairing didn't finish. A firewall is the likely cause: allow AgentMux through it there."
        );
    });

    it("counts who tried to reach this machine, naming the host where the network shows it", async () => {
        machine({ refusals: [{ install_id: "amx-pat", count: 3, last_at: Math.floor(Date.now() / 1000), reason: "not paired" }] }, [{ install_id: "amx-pat", hostname: "pats-laptop", address: "192.0.2.5" }]);
        expect((await screen.findByTestId("lan-pair-refused")).textContent).toContain("pats-laptop tried to reach you (3 times)");
    });

    it("says what each answer to whose computer it is allows, in one line under it", async () => {
        machine({ sessions: [session({ role: "asking", phase: "relation" })] });
        expect((await screen.findByTestId("lan-pair-own-line")).textContent).toBe(
            "Your agents on both computers see and message each other and run work across them, like one fleet."
        );
        expect(screen.getByTestId("lan-pair-other-line").textContent).toBe("Only the agents you choose to share. Nothing else is visible to them.");
    });

    it("names the machine a waiting pairing is with, from the network, until the session says its own name", async () => {
        machine({ sessions: [session({ role: "asking", phase: "hello", name: "", host: "" })] }, [{ install_id: "amx-pat", hostname: "pats-laptop", address: "192.0.2.5" }]);
        const panel = await screen.findByTestId("lan-pair-session");
        expect(panel.textContent).toContain("pats-laptop");
        expect(panel.textContent).not.toContain("amx-pat");
    });

    it("says a cancelled pairing was cancelled, not that it did not match", async () => {
        machine({ sessions: [session({ phase: "failed", failed: "the other machine ended the pairing: cancelled by the other person" })] });
        const line = await screen.findByTestId("lan-pair-failed");
        expect(line.textContent).toContain("The pairing with pats-laptop was cancelled.");
        expect(line.textContent).not.toContain("did not match");
    });

    it("keeps no old failed line above a pairing with the same machine that has started again", async () => {
        machine({ sessions: [session({ sid: "old", phase: "failed", failed: "you cancelled the pairing" }), session({ sid: "new", role: "asking", phase: "hello" })] });
        await screen.findByTestId("lan-pair-session");
        expect(screen.queryByTestId("lan-pair-failed")).toBeNull();
    });

    it("shows one failed line per machine, the latest", async () => {
        const now = Math.floor(Date.now() / 1000);
        machine({
            sessions: [
                session({ sid: "a", phase: "failed", failed: "the code was wrong three times", expires_at: now + 100 }),
                session({ sid: "b", phase: "failed", failed: "you cancelled the pairing", expires_at: now + 500 }),
            ],
        });
        await screen.findByTestId("lan-pair-failed");
        expect(screen.getAllByTestId("lan-pair-failed")).toHaveLength(1);
        expect(screen.getByTestId("lan-pair-failed").textContent).toContain("was cancelled");
    });
});

describe("a paired machine", () => {
    it("says whose it is, what is shared both ways, and names it by the person's own nickname first", async () => {
        machine({ pairings: [pairing({ nickname: "Pat's laptop", shared: ["clare"], shared_with_me: ["iris"] })] });
        const row = await screen.findByTestId("lan-pair-row");
        expect(row.textContent).toContain("Pat's laptop");
        expect(row.textContent).toContain("Pat's computer");
        expect(screen.getByTestId("lan-pair-shared").textContent).toContain("You share: Clare");
        expect(screen.getByTestId("lan-pair-shared").textContent).toContain("They share: iris@Pat's laptop");
    });

    it("shows a shared agent by the handle a message takes, not by the name as it is written", async () => {
        machine({ pairings: [pairing({ name: "Pat Smith", handle: "pat-smith", shared_with_me: ["iris"] })] });
        const line = await screen.findByTestId("lan-pair-shared");
        expect(line.textContent).toContain("They share: iris@pat-smith");
        expect(line.textContent).not.toContain("iris@Pat Smith");
    });

    it("says a share that covers no one agent has to be chosen again, and does not call it shared", async () => {
        machine({ pairings: [pairing({ shared: ["Clare"], choose_again: ["Clare"] })] });
        const row = await screen.findByTestId("lan-pair-row");
        expect(row.textContent).toContain("Choose again what to share");
        expect(row.textContent).toContain("Clare. More than one of your agents has that name");
        expect(screen.getByTestId("lan-pair-shared").textContent).toContain("You share no agents");
        fireEvent.click(screen.getByRole("button", { name: "Share" }));
        const boxes = await screen.findAllByRole("checkbox");
        expect(boxes.filter((box) => (box as HTMLInputElement).checked)).toHaveLength(0);
    });

    it("names the machine as well as its person, unless they are one name", async () => {
        machine({ pairings: [pairing({ name: "Pat", host: "pats-laptop" })] });
        expect((await screen.findByTestId("lan-pair-row-host")).textContent).toBe("on pats-laptop");
        cleanup();
        machine({ pairings: [pairing({ name: "", nickname: "", host: "pats-laptop" })] });
        await screen.findByTestId("lan-pair-row");
        expect(screen.queryByTestId("lan-pair-row-host")).toBeNull();
    });

    it("says an own machine is mine and offers no Share", async () => {
        machine({ pairings: [pairing({ relation: "own" })] });
        const row = await screen.findByTestId("lan-pair-row");
        expect(row.textContent).toContain("my computer");
        expect(screen.queryByRole("button", { name: "Share" })).toBeNull();
    });

    it("notes a pairing confirmed by hand", async () => {
        machine({ pairings: [pairing({ made: "hand" })] });
        expect((await screen.findByTestId("lan-pair-row")).textContent).toContain("confirmed by hand");
    });

    it("unpairs from a panel inside the row, with no modal, and Keep leaves it paired", async () => {
        const { calls } = machine({ pairings: [pairing()] });
        fireEvent.click(await screen.findByRole("button", { name: "Unpair" }));
        const panel = screen.getByRole("group", { name: "Unpair Pat?" });
        expect(panel.closest("[data-testid=lan-pair-row]")).not.toBeNull();
        expect(screen.queryByRole("dialog")).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Keep" }));
        expect(screen.queryByRole("group", { name: "Unpair Pat?" })).toBeNull();
        expect(did(calls, "unpair")).toBeUndefined();
        fireEvent.click(screen.getByRole("button", { name: "Unpair" }));
        const confirm = screen.getAllByRole("button", { name: "Unpair" }).pop()!;
        fireEvent.click(confirm);
        await waitFor(() => expect(did(calls, "unpair")).toMatchObject({ install_id: "amx-pat" }));
    });

    it("sends the whole list of agents to share, so it can also be emptied", async () => {
        const { calls } = machine({ pairings: [pairing({ shared: ["clare"] })] });
        fireEvent.click(await screen.findByRole("button", { name: "Share" }));
        const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
        expect(boxes.map((b) => b.checked)).toEqual([true, false]);
        fireEvent.click(boxes[0]);
        fireEvent.click(boxes[1]);
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(did(calls, "share")).toMatchObject({ install_id: "amx-pat", agents: ["masty"] }));
    });

    it("keeps an agent that is already shared but has no row (stopped) shared when only another is changed", async () => {
        const { calls } = machine({ pairings: [pairing({ shared: ["clare", "gone"] })] });
        fireEvent.click(await screen.findByRole("button", { name: "Share" }));
        const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
        expect(boxes).toHaveLength(3);
        fireEvent.click(boxes[1]); // Masty
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(did(calls, "share")?.agents).toEqual(["clare", "masty", "gone"]));
    });

    it("keeps the list it read when a later read fails", async () => {
        let reads = 0;
        const act = vi.fn(async () => {
            if (reads++ > 0) throw new Error("no answer");
            return { pairings: [pairing()] };
        });
        const state = createPairingState(act, false);
        await waitFor(() => expect(state.loaded()).toBe(true));
        await state.refresh();
        expect(reads).toBe(2);
        expect(state.error()).toBe("");
        expect(state.list().pairings).toHaveLength(1);
    });

    it("reads the list again while it is open, so when a computer was last seen stays true", async () => {
        vi.useFakeTimers();
        try {
            const { calls } = machine({ pairings: [pairing()] });
            const reads = () => calls.filter((c) => c.action === "list").length;
            await vi.advanceTimersByTimeAsync(0);
            const before = reads();
            await vi.advanceTimersByTimeAsync(15_000);
            expect(reads()).toBeGreaterThan(before);
        } finally {
            vi.useRealTimers();
        }
    });

    it("asks for an agent by its id and shows it by its name", async () => {
        const { calls } = machine({ pairings: [pairing({ shared: ["demo-ada"] })] }, [], ["Demo Ada", "Demo Cat"]);
        expect((await screen.findByTestId("lan-pair-shared")).textContent).toContain("You share: Demo Ada");
        fireEvent.click(screen.getByRole("button", { name: "Share" }));
        const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
        expect(boxes.map((b) => b.checked)).toEqual([true, false]);
        fireEvent.click(boxes[1]);
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(did(calls, "share")?.agents).toEqual(["demo-ada", "demo-cat"]));
    });

    it("names on the row what could not be shared", async () => {
        const { act } = machine({ pairings: [pairing()] }, [], ["Demo Ada"]);
        fireEvent.click(await screen.findByRole("button", { name: "Share" }));
        const answer = act.getMockImplementation()!;
        act.mockImplementation(async (args: PairingAction) => (args.action === "share" ? { shared: [], not_shared: ["demo-ada"] } : answer(args)));
        fireEvent.click(screen.getByRole("checkbox"));
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        const notice = (await screen.findByText("Couldn't share")).closest(".ui-notice");
        expect(notice?.textContent).toContain("Demo Ada");
        expect(notice?.textContent).not.toContain("Blocked");
    });

    it("tells two shared agents of one name apart by their ids on the row", async () => {
        machine({ pairings: [pairing({ shared: ["demo-cat", "demo cat"] })] }, [], ["Demo Cat"]);
        const line = await screen.findByTestId("lan-pair-shared");
        expect(line.textContent).toContain("Demo Cat (demo-cat), Demo Cat (demo cat)");
    });

    it("offers no Save when this machine has no agents to share and none is shared", async () => {
        machine({ pairings: [pairing()] }, [], []);
        fireEvent.click(await screen.findByRole("button", { name: "Share" }));
        expect(screen.getByText("This computer has no agents to share.")).toBeTruthy();
        expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("keeps a nickname for itself", async () => {
        const { calls } = machine({ pairings: [pairing()] });
        fireEvent.click(await screen.findByRole("button", { name: "Name" }));
        fireEvent.input(screen.getByLabelText("Your name for this computer"), { target: { value: "pat-2" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(did(calls, "nickname")).toMatchObject({ install_id: "amx-pat", nickname: "pat-2" }));
    });
});

describe("a list that is read again", () => {
    /** A panel whose every read answers new objects, as srv's does. */
    function live(refuse?: string) {
        const list: PairingList = { me: ME, sessions: [], pairings: [pairing()], refusals: [], legacy: [] };
        const act = vi.fn(async (args: PairingAction) => {
            if (args.action === "list") return structuredClone(list);
            if (args.action === refuse) throw new Error("not now");
            return {};
        });
        const state = createPairingState(act, false);
        render(() => <LanPairingPanel state={state} peers={() => []} agents={() => []} />);
        return { list, state };
    }

    it("keeps an open panel and what is typed in it", async () => {
        const { list, state } = live();
        fireEvent.click(await screen.findByRole("button", { name: "Name" }));
        fireEvent.input(screen.getByLabelText("Your name for this computer"), { target: { value: "pat-2" } });
        list.pairings = [pairing({ last_seen_at: Math.floor(Date.now() / 1000), host: "pats-new-laptop" })];
        await state.refresh();
        expect((screen.getByLabelText("Your name for this computer") as HTMLInputElement).value).toBe("pat-2");
        expect(screen.getByTestId("lan-pair-row").textContent).toContain("pats-new-laptop");
    });

    it("says why an unpair was refused, in the row that asked", async () => {
        live("unpair");
        fireEvent.click(await screen.findByRole("button", { name: "Unpair" }));
        fireEvent.click(screen.getAllByRole("button", { name: "Unpair" }).pop()!);
        await waitFor(() => expect(screen.getByRole("group", { name: "Unpair Pat?" }).textContent).toContain("not now"));
    });
});

describe("the first-start panel", () => {
    it("lists a machine trusted before pairing with its agents and the day its grace ends, and takes the person's word", async () => {
        const { calls } = machine({ legacy: [legacy()] });
        const panel = await screen.findByTestId("lan-pair-legacy");
        expect(panel.textContent).toContain("1 computer was trusted before pairing existed");
        expect(panel.textContent).toContain("stockroom");
        expect(panel.textContent).toContain("agents: clare");
        expect(panel.textContent).toContain("keeps working as before until");
        fireEvent.click(screen.getByRole("button", { name: "Mine" }));
        await waitFor(() => expect(did(calls, "legacy_mine")).toMatchObject({ install_id: "amx-old" }));
        fireEvent.click(screen.getByRole("button", { name: "Someone else's" }));
        await waitFor(() => expect(did(calls, "legacy_other")).toMatchObject({ install_id: "amx-old" }));
        fireEvent.click(screen.getByRole("button", { name: "Unpair" }));
        await waitFor(() => expect(did(calls, "legacy_unpair")).toMatchObject({ install_id: "amx-old" }));
    });

    it("offers Pair or Forget, not Mine, for a machine the account says is not its own", async () => {
        const { calls } = machine({ legacy: [legacy({ state: "unpaired", why: "not on this account" })] }, [{ install_id: "amx-old", hostname: "stockroom", address: "192.0.2.2" }]);
        const panel = await screen.findByTestId("lan-pair-legacy");
        expect(panel.textContent).toContain("is not on your account");
        expect(screen.queryByRole("button", { name: "Mine" })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Pair" }));
        await waitFor(() => expect(did(calls, "ask")).toMatchObject({ install_id: "amx-old" }));
        fireEvent.click(screen.getByRole("button", { name: "Forget" }));
        await waitFor(() => expect(did(calls, "legacy_unpair")).toMatchObject({ install_id: "amx-old" }));
    });

    it("cannot ask a machine that is not on the network now", async () => {
        machine({ legacy: [legacy({ state: "unpaired" })] });
        const pair = (await screen.findByRole("button", { name: "Pair" })) as HTMLButtonElement;
        expect(pair.disabled).toBe(true);
    });

    it("shows a refusal's own words", async () => {
        const act = vi.fn(async (args: PairingAction) => {
            if (args.action === "list") return { me: ME, sessions: [], pairings: [pairing()], refusals: [], legacy: [] };
            throw new Error("that machine is not paired with this one");
        });
        const state = createPairingState(act, false);
        render(() => <LanPairingPanel state={state} peers={() => []} agents={() => []} />);
        fireEvent.click(await screen.findByRole("button", { name: "Name" }));
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        expect((await screen.findByText("that machine is not paired with this one")).textContent).toBeTruthy();
    });

    it("says a button's call did not get through without the address it tried", async () => {
        let reads = 0;
        const act = vi.fn(async (args: PairingAction) => {
            // The read after the refusal is held back: a new list rebuilds the row, which closes the panel saying it.
            if (args.action === "list" && reads++ > 0) return new Promise<never>(() => {});
            if (args.action === "list") return { me: ME, sessions: [], pairings: [pairing()], refusals: [], legacy: [] };
            throw new Error(`couldn't reach that machine: ${SEND_ERROR}`);
        });
        const state = createPairingState(act, false);
        render(() => <LanPairingPanel state={state} peers={() => []} agents={() => []} />);
        fireEvent.click(await screen.findByRole("button", { name: "Name" }));
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        expect(
            await screen.findByText("Couldn't reach the other computer. A firewall is the likely cause: allow AgentMux on port 29700 there.")
        ).toBeInTheDocument();
    });
});
