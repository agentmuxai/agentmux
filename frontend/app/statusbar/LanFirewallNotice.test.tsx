// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The firewall verdict where pairing is turned on, and its one button (docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md
// 4.2, 4.3): a fixable verdict offers the setup, asks nothing by itself, and says how it ended.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ LanFirewallSetupCommand: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [lanFirewallAtom, setLanFirewallAtom] = createSignal<{ status: string } | null>(null);
    return { lanFirewallAtom, setLanFirewallAtom };
});

import { lanFirewallAtom, setLanFirewallAtom } from "@/app/store/global";
import { createLanFirewallSetup, LanFirewallNotice } from "./LanFirewallNotice";

const verdict = (status: string) => (setLanFirewallAtom as unknown as (v: { status: string } | null) => void)({ status });

describe("LanFirewallNotice", () => {
    beforeEach(() => {
        rpc.LanFirewallSetupCommand.mockReset();
        (setLanFirewallAtom as unknown as (v: null) => void)(null);
    });
    afterEach(cleanup);

    it("shows nothing when Windows lets other computers in, or when there is no verdict", () => {
        const { container } = render(() => <LanFirewallNotice />);
        expect(container.textContent).toBe("");
        for (const status of ["ok", "unknown", "off"]) {
            verdict(status);
            expect(container.textContent).toBe("");
        }
    });

    it("offers the setup for a missing rule and a Block rule, and says it will ask Windows first", () => {
        render(() => <LanFirewallNotice />);
        for (const status of ["needs-setup", "blocked"]) {
            verdict(status);
            expect(screen.getByTestId("lan-firewall-notice").textContent).toMatch(/Windows Firewall/);
            expect(screen.getByTestId("lan-firewall-setup")).toBeTruthy();
            expect(screen.getByText(/will ask Windows for permission/)).toBeTruthy();
        }
        expect(rpc.LanFirewallSetupCommand).not.toHaveBeenCalled();
    });

    // Task #49398: Settings > Paired devices has no menu to open, so the sentence
    // there must not send the person looking for one; the popover keeps it.
    it("does not name a menu Settings does not have", () => {
        render(() => <LanFirewallNotice />);
        verdict("needs-setup");
        const text = screen.getByTestId("lan-firewall-notice").textContent ?? "";
        expect(text).toMatch(/^Not on the LAN: Windows Firewall setup is needed/);
        expect(text).not.toContain("menu");
        expect(text).not.toContain("choose Set up");
        // What the sentence would have named is the button beside it.
        expect(screen.getByTestId("lan-firewall-setup")).toBeTruthy();
    });

    it("keeps the menu sentence where a menu holds the button", () => {
        render(() => <LanFirewallNotice surface="menu" />);
        verdict("needs-setup");
        expect(screen.getByTestId("lan-firewall-notice").textContent).toContain("Open this menu and choose Set up");
    });

    it("a Public network and an administrator's policy are told, with no button: the setup cannot change them", () => {
        render(() => <LanFirewallNotice />);
        for (const status of ["public-network", "managed"]) {
            verdict(status);
            expect(screen.getByTestId("lan-firewall-notice")).toBeTruthy();
            expect(screen.queryByTestId("lan-firewall-setup")).toBeNull();
        }
    });

    it("the click asks once, and what the helper answered is shown", async () => {
        let finish: (v: { outcome: string; message: string }) => void = () => {};
        rpc.LanFirewallSetupCommand.mockReturnValue(new Promise((r) => (finish = r)));
        render(() => <LanFirewallNotice />);
        verdict("needs-setup");
        fireEvent.click(screen.getByTestId("lan-firewall-setup"));
        expect(rpc.LanFirewallSetupCommand).toHaveBeenCalledTimes(1);
        expect(rpc.LanFirewallSetupCommand).toHaveBeenCalledWith({}, {});
        fireEvent.click(screen.getByTestId("lan-firewall-setup"));
        expect(rpc.LanFirewallSetupCommand, "a second click while Windows' prompt is open asks nothing more").toHaveBeenCalledTimes(1);
        finish({ outcome: "cancelled", message: "Windows asked for permission and it was not given, so nothing was changed." });
        await waitFor(() => expect(screen.getByTestId("lan-firewall-answer").textContent).toMatch(/not given/));
        expect(screen.queryByText(/will ask Windows for permission/)).toBeNull();
        expect(rpc.LanFirewallSetupCommand, "a cancel is not asked again by itself").toHaveBeenCalledTimes(1);
    });

    it("the call waits longer than the helper does, so Windows' prompt is never cut off by the default five seconds", async () => {
        const manifest = (await import("@/app/store/rpc-api/generated-manifest.json")).default as {
            stubs: { command: string; opts?: string }[];
        };
        const entry = manifest.stubs.find((c) => c.command === "lan:firewall:setup");
        expect(entry?.opts).toMatch(/timeout: (\d+)/);
        expect(Number(/timeout: (\d+)/.exec(entry!.opts!)![1])).toBeGreaterThan(300_000);
    });

    it("a call that could not be made says so", async () => {
        rpc.LanFirewallSetupCommand.mockRejectedValue(new Error("not allowed here"));
        render(() => <LanFirewallNotice />);
        verdict("blocked");
        fireEvent.click(screen.getByTestId("lan-firewall-setup"));
        await waitFor(() => expect(screen.getByTestId("lan-firewall-answer").textContent).toMatch(/could not be started: not allowed here/));
    });

    it("when the verdict turns ok the notice goes", async () => {
        rpc.LanFirewallSetupCommand.mockResolvedValue({ outcome: "done", message: "Windows now lets other computers on your private networks reach AgentMux." });
        const { container } = render(() => <LanFirewallNotice />);
        verdict("needs-setup");
        fireEvent.click(screen.getByTestId("lan-firewall-setup"));
        await waitFor(() => expect(screen.getByTestId("lan-firewall-answer").textContent).toMatch(/now lets other computers/));
        verdict("ok");
        expect(container.textContent).toBe("");
    });

    it("a transport that never settles ends the click instead of spinning forever", async () => {
        vi.useFakeTimers();
        rpc.LanFirewallSetupCommand.mockReturnValue(new Promise(() => {}));
        render(() => <LanFirewallNotice />);
        verdict("needs-setup");
        fireEvent.click(screen.getByTestId("lan-firewall-setup"));
        await vi.advanceTimersByTimeAsync(6 * 60 * 1000);
        expect(screen.getByTestId("lan-firewall-answer").textContent).toMatch(/didn't answer/);
        vi.useRealTimers();
    });

    it("a verdict that turns ok while the click is open clears its busy state", async () => {
        rpc.LanFirewallSetupCommand.mockReturnValue(new Promise(() => {}));
        const Harness = () => {
            const status = () => (lanFirewallAtom() as { status: string } | null)?.status;
            const setup = createLanFirewallSetup(status);
            return (
                <button data-testid="probe" disabled={setup.busy()} onClick={setup.run}>
                    probe
                </button>
            );
        };
        render(() => <Harness />);
        verdict("needs-setup");
        fireEvent.click(screen.getByTestId("probe"));
        expect((screen.getByTestId("probe") as HTMLButtonElement).disabled).toBe(true);
        verdict("ok");
        await waitFor(() => expect((screen.getByTestId("probe") as HTMLButtonElement).disabled).toBe(false));
    });

    it("a call that settles after its click ended does not overwrite a later answer", async () => {
        let first!: (v: { outcome: string; message: string }) => void;
        rpc.LanFirewallSetupCommand.mockReturnValueOnce(new Promise((r) => (first = r)));
        const Harness = () => {
            const status = () => (lanFirewallAtom() as { status: string } | null)?.status;
            const setup = createLanFirewallSetup(status);
            return (
                <>
                    <button data-testid="probe" disabled={setup.busy()} onClick={setup.run}>
                        probe
                    </button>
                    <span data-testid="answer">{setup.answer()}</span>
                </>
            );
        };
        render(() => <Harness />);
        verdict("needs-setup");
        fireEvent.click(screen.getByTestId("probe"));
        verdict("ok");
        await waitFor(() => expect(screen.getByTestId("answer").textContent).toMatch(/LAN is on/));
        first({ outcome: "done", message: "the stale first answer" });
        await waitFor(() => expect(screen.getByTestId("answer").textContent).toMatch(/LAN is on/));
    });
});
