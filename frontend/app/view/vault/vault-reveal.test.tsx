// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Reveal and Copy: the host confirms the person (Windows Hello; on Linux a panel in the card
 *  asks for the Vault passphrase) and fetches the value; Copy never brings it into the page; a revealed value hides after
 *  15 seconds, on Hide, when the window loses focus and when the dialog closes
 *  (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.3). */

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setPlatform } from "@/util/platformutil";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

const vaultReveal = vi.fn();
const vaultCopy = vi.fn();
const vaultConfirmBegin = vi.fn();
const vaultConfirmAnswer = vi.fn();
const vaultConfirmStatus = vi.fn();
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vaultReveal, vaultCopy, vaultConfirmBegin, vaultConfirmAnswer, vaultConfirmStatus } }) }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { REVEAL_SHOWN_MS, VaultRevealDialog, VaultShown } from "./vault-reveal";

const card: VaultEntryInfo = {
    id: "card-company",
    kind: "card",
    section: "cards",
    label: "Company card",
    vault_id: "personal",
    fields: {},
    tags: [],
    parts_set: ["number", "cvc"],
    grants: [],
    tail: "1111",
    versions: 0,
    created_at: 1,
    updated_at: 1,
    last_used_at: 0,
};

function open(onClose = vi.fn()) {
    const r = render(() => <VaultRevealDialog entry={card} onClose={onClose} />);
    return { ...r, onClose, dialog: () => screen.getByRole("dialog") };
}

const part = (name: string) => document.querySelector(`[data-part="${name}"]`) as HTMLElement;

describe("Reveal and Copy", () => {
    beforeEach(() => {
        setPlatform("win32");
        vaultReveal.mockReset();
        vaultCopy.mockReset();
        vaultConfirmBegin.mockReset();
        vaultConfirmAnswer.mockReset();
        vaultConfirmStatus.mockReset();
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase" });
        // Where the system asks, it has answered by the time Reveal goes on.
        vaultConfirmBegin.mockResolvedValue({ way: "os", confirmed: true });
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("lists only the parts that have a value, hidden", async () => {
        open();
        await screen.findByRole("dialog");
        expect(part("number")).not.toBeNull();
        expect(part("cvc")).not.toBeNull();
        expect(part("expiry")).toBeNull();
        expect(part("number").textContent).toContain("••••••••");
    });

    it("shows a revealed value, then hides it after 15 seconds", async () => {
        vaultReveal.mockResolvedValue({ value: "4111111111111111" });
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        open();
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await vi.advanceTimersByTimeAsync(0);
        expect(part("number").textContent).toContain("4111111111111111");
        expect(vaultReveal).toHaveBeenCalledWith({ id: "card-company", part: "number", label: "Company card" });
        await vi.advanceTimersByTimeAsync(REVEAL_SHOWN_MS - 1);
        expect(part("number").textContent).toContain("4111111111111111");
        await vi.advanceTimersByTimeAsync(2);
        expect(part("number").textContent).not.toContain("4111");
    });

    it("hides on Hide and when the window loses focus", async () => {
        vaultReveal.mockResolvedValue({ value: "123" });
        open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("cvc")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(part("cvc").textContent).toContain("123"));
        fireEvent.click(within(part("cvc")).getByRole("button", { name: /Hide/ }));
        expect(part("cvc").textContent).not.toContain("123");
        // The first Reveal has finished (its button is no longer busy) before the next press.
        await waitFor(() => expect(within(part("cvc")).getByRole("button", { name: /Reveal/ })).not.toBeDisabled());
        fireEvent.click(within(part("cvc")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(part("cvc").textContent).toContain("123"));
        window.dispatchEvent(new Event("blur"));
        await waitFor(() => expect(part("cvc").textContent).not.toContain("123"));
    });

    it("still shows the value when Windows Hello took focus from the window while it was open", async () => {
        let answer: (v: unknown) => void = () => {};
        vaultReveal.mockReturnValue(new Promise((r) => (answer = r)));
        open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(vaultReveal).toHaveBeenCalledTimes(1));
        // The Hello prompt opens over the window: the window loses focus.
        window.dispatchEvent(new Event("blur"));
        answer({ value: "4111111111111111" });
        await waitFor(() => expect(part("number").textContent).toContain("4111111111111111"));
        // Once it's shown, losing focus hides it.
        window.dispatchEvent(new Event("blur"));
        await waitFor(() => expect(part("number").textContent).not.toContain("4111"));
    });

    it("hides a value shown earlier as soon as Windows Hello takes focus for another part", async () => {
        vaultReveal.mockResolvedValueOnce({ value: "4111111111111111" });
        open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(part("number").textContent).toContain("4111111111111111"));
        let answer: (v: unknown) => void = () => {};
        vaultReveal.mockReturnValueOnce(new Promise((r) => (answer = r)));
        fireEvent.click(within(part("cvc")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(vaultReveal).toHaveBeenCalledTimes(2));
        window.dispatchEvent(new Event("blur"));
        expect(part("number").textContent).not.toContain("4111");
        answer({ value: "123" });
        await waitFor(() => expect(part("cvc").textContent).toContain("123"));
    });

    it("shows nothing when the dialog was closed while Windows Hello was still open", async () => {
        let answer: (v: unknown) => void = () => {};
        vaultReveal.mockReturnValue(new Promise((r) => (answer = r)));
        const { unmount } = open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(vaultReveal).toHaveBeenCalledTimes(1));
        unmount();
        answer({ value: "4111111111111111" });
        await new Promise((r) => setTimeout(r, 20));
        expect(document.body.innerHTML).not.toContain("4111111111111111");
    });

    it("copies on the host and says when it clears, without the value reaching the page", async () => {
        vaultCopy.mockResolvedValue({ clears_in_secs: 30 });
        const { container } = open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Copy/ }));
        await screen.findByText("Copied. It clears from the clipboard in 30 seconds.");
        expect(vaultCopy).toHaveBeenCalledWith({ id: "card-company", part: "number", label: "Company card" });
        expect(vaultReveal).not.toHaveBeenCalled();
        expect(container.ownerDocument.body.innerHTML).not.toContain("4111111111111111");
    });

    it("stays quiet when the person dismisses Windows Hello, and says why otherwise", async () => {
        vaultReveal.mockRejectedValueOnce(new Error("cancelled"));
        open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(vaultReveal).toHaveBeenCalledTimes(1));
        await waitFor(() => expect(within(part("number")).getByRole("button", { name: /Reveal/ })).not.toBeDisabled());
        expect(screen.queryByRole("alert")).toBeNull();
        vaultReveal.mockRejectedValueOnce(new Error("set up Windows Hello (Settings, Accounts, Sign-in options) first"));
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        expect((await screen.findByRole("alert")).textContent).toContain("set up Windows Hello");
        expect(part("number").textContent).toContain("••••••••");
    });

    it("hides every value when the dialog closes", async () => {
        vaultReveal.mockResolvedValue({ value: "4111111111111111" });
        const { unmount } = open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(part("number").textContent).toContain("4111"));
        unmount();
        expect(document.body.innerHTML).not.toContain("4111111111111111");
    });

    it("closes when the Vault stops being shown (another Warden section, another tab)", async () => {
        const [shown, setShown] = createSignal(true);
        const onClose = vi.fn();
        render(() => (
            <VaultShown.Provider value={shown}>
                <VaultRevealDialog entry={card} onClose={onClose} />
            </VaultShown.Provider>
        ));
        await screen.findByRole("dialog");
        expect(onClose).not.toHaveBeenCalled();
        setShown(false);
        expect(onClose).toHaveBeenCalledTimes(1);
    });

    it("asks Touch ID, or the Mac's password, on macOS", async () => {
        setPlatform("darwin");
        open();
        await screen.findByRole("dialog");
        expect(within(screen.getByRole("dialog")).getAllByText(/Touch ID, or your Mac's password, confirms it's you/).length).toBeGreaterThan(0);
        expect(within(part("number")).getByRole("button", { name: /Reveal/ })).toBeEnabled();
        expect(within(part("number")).getByRole("button", { name: /Copy/ })).toBeEnabled();
    });

    it("asks the system first, for the entry, the part and the use", async () => {
        vaultReveal.mockResolvedValue({ value: "123" });
        open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("cvc")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(part("cvc").textContent).toContain("123"));
        expect(vaultConfirmBegin).toHaveBeenCalledWith({ id: "card-company", part: "cvc", action: "revealed", label: "Company card" });
        vaultCopy.mockResolvedValue({ clears_in_secs: 30 });
        fireEvent.click(within(part("number")).getByRole("button", { name: /Copy/ }));
        await screen.findByText(/Copied/);
        expect(vaultConfirmBegin).toHaveBeenLastCalledWith({ id: "card-company", part: "number", action: "copied", label: "Company card" });
    });

    it("shows nothing when the person dismisses the system's prompt", async () => {
        vaultConfirmBegin.mockRejectedValue(new Error("cancelled"));
        open();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        await waitFor(() => expect(vaultConfirmBegin).toHaveBeenCalledTimes(1));
        await waitFor(() => expect(within(part("number")).getByRole("button", { name: /Reveal/ })).not.toBeDisabled());
        expect(screen.queryByRole("alert")).toBeNull();
        expect(vaultReveal).not.toHaveBeenCalled();
    });

    describe("on Linux, where the Vault asks in its own panel", () => {
        beforeEach(() => setPlatform("linux"));

        const asks = (set = true, wait = 0) => vaultConfirmBegin.mockResolvedValue({ way: "passphrase", confirmed: false, set, wait_secs: wait });
        const reveal = async (name = "number") => {
            open();
            await screen.findByRole("dialog");
            fireEvent.click(within(part(name)).getByRole("button", { name: /Reveal/ }));
        };
        const confirmButton = () => screen.getByRole("button", { name: "Confirm" });

        it("names the passphrase, and leaves Reveal and Copy on", async () => {
            open();
            await screen.findByRole("dialog");
            expect(within(screen.getByRole("dialog")).getAllByText(/Your Vault passphrase confirms it's you each time/).length).toBeGreaterThan(0);
            expect(within(part("number")).getByRole("button", { name: /Reveal/ })).toBeEnabled();
            expect(within(part("number")).getByRole("button", { name: /Copy/ })).toBeEnabled();
        });

        it("asks inside the card, shows the value only after the right passphrase, and keeps nothing typed", async () => {
            asks();
            vaultConfirmAnswer.mockResolvedValue({ confirmed: true });
            vaultReveal.mockResolvedValue({ value: "4111111111111111" });
            await reveal();
            const field = (await screen.findByLabelText("Vault passphrase")) as HTMLInputElement;
            expect(screen.getByText("Confirm it's you")).toBeTruthy();
            expect(screen.getByText(/about to show Company card \(/)).toBeTruthy();
            expect(vaultReveal).not.toHaveBeenCalled();
            fireEvent.input(field, { target: { value: "correct horse battery" } });
            fireEvent.click(confirmButton());
            await waitFor(() => expect(part("number").textContent).toContain("4111111111111111"));
            expect(vaultConfirmAnswer).toHaveBeenCalledWith({ id: "card-company", part: "number", action: "revealed", passphrase: "correct horse battery", way: "passphrase" });
            expect(screen.queryByLabelText("Vault passphrase")).toBeNull();
            expect(document.body.innerHTML).not.toContain("correct horse battery");
        });

        it("says a wrong answer and how many tries are left, and shows nothing", async () => {
            asks();
            vaultConfirmAnswer.mockResolvedValueOnce({ confirmed: false, wrong: true, free: 2, wait_secs: 0 });
            await reveal();
            fireEvent.input(await screen.findByLabelText("Vault passphrase"), { target: { value: "wrong wrong wrong" } });
            fireEvent.click(confirmButton());
            expect((await screen.findByRole("alert")).textContent).toBe("That wasn't right. 2 more tries before a short wait.");
            expect(vaultReveal).not.toHaveBeenCalled();
            vaultConfirmAnswer.mockResolvedValueOnce({ confirmed: false, wrong: true, free: 0, wait_secs: 4 });
            fireEvent.click(confirmButton());
            await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("That wasn't right. Wait 4 s to try again."));
        });

        it("says when the way is paused", async () => {
            asks(true, 600);
            await reveal();
            expect((await screen.findByRole("alert")).textContent).toBe("Too many wrong answers. Wait 10 min to try again.");
        });

        it("is Cancel on Escape, and shows nothing", async () => {
            asks();
            await reveal();
            fireEvent.keyDown(await screen.findByLabelText("Vault passphrase"), { key: "Escape" });
            await waitFor(() => expect(screen.queryByLabelText("Vault passphrase")).toBeNull());
            expect(vaultReveal).not.toHaveBeenCalled();
            expect(vaultConfirmAnswer).not.toHaveBeenCalled();
        });

        it("asks the person to choose a passphrase the first time, twice, and sends nothing if they differ or are short", async () => {
            asks(false);
            vaultConfirmAnswer.mockResolvedValue({ confirmed: true });
            vaultReveal.mockResolvedValue({ value: "4111111111111111" });
            await reveal();
            const first = (await screen.findByLabelText("New passphrase")) as HTMLInputElement;
            const second = screen.getByLabelText("Repeat the passphrase") as HTMLInputElement;
            expect(screen.getByText(/does not protect the Vault by itself/)).toBeTruthy();
            expect(screen.getByText("Don't reuse a password you use anywhere else.")).toBeTruthy();
            fireEvent.input(first, { target: { value: "short" } });
            fireEvent.input(second, { target: { value: "short" } });
            fireEvent.click(confirmButton());
            expect((await screen.findByRole("alert")).textContent).toBe("A passphrase is at least 8 characters.");
            fireEvent.input(first, { target: { value: "a long enough one" } });
            fireEvent.input(second, { target: { value: "a long enough two" } });
            fireEvent.click(confirmButton());
            await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("The two passphrases are not the same."));
            expect(vaultConfirmAnswer).not.toHaveBeenCalled();
            fireEvent.input(second, { target: { value: "a long enough one" } });
            fireEvent.click(confirmButton());
            await waitFor(() => expect(part("number").textContent).toContain("4111111111111111"));
            expect(vaultConfirmAnswer).toHaveBeenCalledWith({ id: "card-company", part: "number", action: "revealed", passphrase: "a long enough one", way: "passphrase", repeat: "a long enough one" });
        });

        it("copies after the panel confirms, and the value never reaches the page", async () => {
            asks();
            vaultConfirmAnswer.mockResolvedValue({ confirmed: true });
            vaultCopy.mockResolvedValue({ clears_in_secs: 30 });
            open();
            await screen.findByRole("dialog");
            fireEvent.click(within(part("number")).getByRole("button", { name: /Copy/ }));
            fireEvent.input(await screen.findByLabelText("Vault passphrase"), { target: { value: "correct horse battery" } });
            fireEvent.click(confirmButton());
            await screen.findByText("Copied. It clears from the clipboard in 30 seconds.");
            expect(vaultConfirmAnswer).toHaveBeenCalledWith({ id: "card-company", part: "number", action: "copied", passphrase: "correct horse battery", way: "passphrase" });
            expect(vaultReveal).not.toHaveBeenCalled();
        });
    });

    describe("on Linux, where the system checks the login password", () => {
        beforeEach(() => {
            setPlatform("linux");
            vaultConfirmStatus.mockResolvedValue({ way: "password", password_service: "login" });
        });

        const asksPassword = (wait = 0) => vaultConfirmBegin.mockResolvedValueOnce({ way: "password", confirmed: false, wait_secs: wait, passphrase_set: true });
        const reveal = async () => {
            open();
            await screen.findByRole("dialog");
            fireEvent.click(within(part("number")).getByRole("button", { name: /Reveal/ }));
        };
        const confirmButton = () => screen.getByRole("button", { name: "Confirm" });

        it("names the login password, asks for it, and shows the value after the system accepts it", async () => {
            asksPassword();
            vaultConfirmAnswer.mockResolvedValue({ confirmed: true });
            vaultReveal.mockResolvedValue({ value: "4111111111111111" });
            await reveal();
            expect((await screen.findByText(/Enter the password you log in to this computer with/)).textContent).toContain("does not keep it");
            expect(within(screen.getByRole("dialog")).getAllByText(/Your login password confirms it's you each time/).length).toBeGreaterThan(0);
            fireEvent.input(await screen.findByLabelText("Login password"), { target: { value: "my own password" } });
            fireEvent.click(confirmButton());
            await waitFor(() => expect(part("number").textContent).toContain("4111111111111111"));
            expect(vaultConfirmAnswer).toHaveBeenCalledWith({ id: "card-company", part: "number", action: "revealed", passphrase: "my own password" });
            expect(document.body.innerHTML).not.toContain("my own password");
        });

        it("says how many tries are left after a wrong password", async () => {
            asksPassword();
            vaultConfirmAnswer.mockResolvedValueOnce({ confirmed: false, wrong: true, free: 1, wait_secs: 0 });
            await reveal();
            fireEvent.input(await screen.findByLabelText("Login password"), { target: { value: "not it at all" } });
            fireEvent.click(confirmButton());
            expect((await screen.findByRole("alert")).textContent).toBe("That wasn't right. 1 more tries before a short wait.");
            expect(vaultReveal).not.toHaveBeenCalled();
        });

        it("offers the Vault passphrase while the password is paused, and asks it when chosen", async () => {
            asksPassword(900);
            vaultConfirmBegin.mockResolvedValueOnce({ way: "passphrase", confirmed: false, set: true, wait_secs: 0 });
            await reveal();
            expect((await screen.findByRole("alert")).textContent).toBe("Too many wrong answers. Wait 15 min to try again.");
            fireEvent.click(screen.getByRole("button", { name: "Use my Vault passphrase instead" }));
            expect(await screen.findByLabelText("Vault passphrase")).toBeTruthy();
            expect(vaultConfirmBegin).toHaveBeenLastCalledWith({ id: "card-company", part: "number", action: "revealed", label: "Company card", way: "passphrase" });
        });

        it("offers no passphrase while the password is paused when none is set", async () => {
            vaultConfirmBegin.mockResolvedValueOnce({ way: "password", confirmed: false, wait_secs: 900, passphrase_set: false });
            await reveal();
            expect((await screen.findByRole("alert")).textContent).toBe("Too many wrong answers. Wait 15 min to try again.");
            expect(screen.queryByRole("button", { name: "Use my Vault passphrase instead" })).toBeNull();
        });

        it("shows a system line while it checks, and not the previous one on the next try", async () => {
            asksPassword();
            let resolveAnswer: (v: unknown) => void = () => {};
            vaultConfirmAnswer.mockReturnValueOnce(new Promise((r) => (resolveAnswer = r)));
            await reveal();
            fireEvent.input(await screen.findByLabelText("Login password"), { target: { value: "not it at all" } });
            fireEvent.click(confirmButton());
            expect(await screen.findByText("Checking with your system…")).toBeTruthy();
            resolveAnswer({ confirmed: false, wrong: true, free: 1, wait_secs: 0 });
            await screen.findByRole("alert");
        });

        it("asks the Vault passphrase instead when the system gives no answer", async () => {
            asksPassword();
            vaultConfirmBegin.mockResolvedValueOnce({ way: "passphrase", confirmed: false, set: true, wait_secs: 0 });
            vaultConfirmAnswer.mockResolvedValueOnce({ confirmed: false, unavailable: true });
            await reveal();
            fireEvent.input(await screen.findByLabelText("Login password"), { target: { value: "my own password" } });
            fireEvent.click(confirmButton());
            expect(await screen.findByLabelText("Vault passphrase")).toBeTruthy();
            expect(vaultReveal).not.toHaveBeenCalled();
        });
    });
});

describe("Show code", () => {
    const login: VaultEntryInfo = { ...card, id: "login-intranet", kind: "login", section: "logins", label: "Intranet", parts_set: ["password", "totp"], tail: "" };
    const openLogin = () => render(() => <VaultRevealDialog entry={login} onClose={vi.fn()} />);

    beforeEach(() => {
        setPlatform("win32");
        vaultReveal.mockReset();
        vaultCopy.mockReset();
        vaultConfirmBegin.mockReset();
        vaultConfirmStatus.mockReset();
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase" });
        vaultConfirmBegin.mockResolvedValue({ way: "os", confirmed: true });
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("gives a login with a code key a one-time code row, and a login without one none", async () => {
        openLogin();
        await screen.findByRole("dialog");
        expect(part("code")).not.toBeNull();
        expect(part("totp")).not.toBeNull();
        cleanup();
        render(() => <VaultRevealDialog entry={{ ...login, parts_set: ["password"] }} onClose={vi.fn()} />);
        await screen.findByRole("dialog");
        expect(part("code")).toBeNull();
    });

    it("confirms the person for the code, shows it with the seconds left, and hides it when its step ends", async () => {
        vaultReveal.mockResolvedValue({ value: "492039", left_secs: 4 });
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
        openLogin();
        fireEvent.click(within(part("code")).getByRole("button", { name: /Reveal/ }));
        await vi.advanceTimersByTimeAsync(0);
        expect(vaultConfirmBegin).toHaveBeenCalledWith(expect.objectContaining({ id: "login-intranet", part: "code", action: "revealed" }));
        expect(vaultReveal).toHaveBeenCalledWith({ id: "login-intranet", part: "code", label: "Intranet" });
        expect(part("code").textContent).toContain("492039");
        expect(part("code").textContent).toContain("4 s left");
        await vi.advanceTimersByTimeAsync(3_900);
        expect(part("code").textContent).toContain("492039");
        await vi.advanceTimersByTimeAsync(200);
        expect(part("code").textContent).not.toContain("492039");
    });

    it("copies the code on the host without bringing it into the page", async () => {
        vaultCopy.mockResolvedValue({ clears_in_secs: 30 });
        openLogin();
        await screen.findByRole("dialog");
        fireEvent.click(within(part("code")).getByRole("button", { name: /Copy/ }));
        await waitFor(() => expect(vaultCopy).toHaveBeenCalledWith({ id: "login-intranet", part: "code", label: "Intranet" }));
        expect(vaultReveal).not.toHaveBeenCalled();
    });
});
