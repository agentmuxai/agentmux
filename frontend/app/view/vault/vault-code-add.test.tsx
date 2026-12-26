// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Add one-time code": a pasted link or key, an image read in the pane, the accounts listed with no key, the person's
// ticks and picks, and what is kept.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setPlatform } from "@/util/platformutil";
import type { CodeCommitted, CodeFound } from "./vault-store";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

const inspectCodes = vi.fn<(texts: string[], password?: string) => Promise<CodeFound>>();
const commitCodes = vi.fn<(token: string, picks: { id: string; entry: string }[]) => Promise<CodeCommitted>>();
const cancelCodes = vi.fn<(token: string) => Promise<unknown>>();
const readQrCodes = vi.fn<(image: Blob) => Promise<string[]>>();

const login = (id: string, label: string, username: string, tags: string[] = [], parts: string[] = ["password"]): VaultEntryInfo =>
    ({ id, kind: "login", section: "logins", label, vault_id: "personal", fields: { username, site: "https://example.com" }, tags, parts_set: parts, grants: [], tail: "", versions: 0, created_at: 1, updated_at: 1, last_used_at: 0 }) as VaultEntryInfo;

vi.mock("./vault-store", () => ({
    vaultEntries: () => [login("github", "GitHub", "alex"), login("bank", "Bank", "alex", ["master"]), login("other", "Other", "bo"), login("coded", "Has a code", "cy", [], ["password", "totp"])],
    inspectCodes: (texts: string[], password?: string) => (password === undefined ? inspectCodes(texts) : inspectCodes(texts, password)),
    commitCodes: (token: string, picks: { id: string; entry: string }[]) => commitCodes(token, picks),
    cancelCodes: (token: string) => cancelCodes(token),
}));
vi.mock("./vault-qr", () => ({ readQrCodes: (image: Blob) => readQrCodes(image) }));

import { VaultCodeAdd } from "./vault-code-add";
import { exportLink } from "./vault-qr-fixtures";

const found: CodeFound = {
    token: "t1",
    accounts: [
        { id: "a0", issuer: "GitHub", account: "alex", skipped: "", matches: [{ entry: "github", label: "GitHub", site: "https://github.com", username: "alex", has_code: false, master: false }], suggested: "github" },
        { id: "a1", issuer: "Elsewhere", account: "bo", skipped: "", matches: [], suggested: "" },
        { id: "a2", issuer: "Old", account: "me", skipped: "counter-based codes (HOTP) are not supported", matches: [], suggested: "" },
    ],
};

const typeKey = (text: string) => fireEvent.input(screen.getByRole("textbox"), { target: { value: text } });
const row = (id: string) => { const el = document.querySelector(`[data-account="${id}"]`); if (!el) throw new Error("no row"); return el; };
const press = (name: RegExp) => fireEvent.click(screen.getByRole("button", { name }));

describe("Add one-time code", () => {
    beforeEach(() => {
        for (const f of [inspectCodes, commitCodes, cancelCodes, readQrCodes]) f.mockReset();
        inspectCodes.mockResolvedValue(found);
        commitCodes.mockResolvedValue({ added: [{ id: "a0", entry: "github", label: "GitHub", replaced: false }], refused: [] });
        cancelCodes.mockResolvedValue({});
    });
    afterEach(cleanup);

    it("sends what was pasted to srv, lists the accounts it holds, and keeps no key on the page afterwards", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        expect((screen.getByRole("button", { name: /Continue/ }) as HTMLButtonElement).disabled).toBe(true);
        typeKey("otpauth://totp/GitHub:alex?secret=GEZDGNBVGY3TQOJQ");
        press(/Continue/);
        await waitFor(() => expect(row("a0")).toBeTruthy());
        expect(inspectCodes).toHaveBeenCalledWith(["otpauth://totp/GitHub:alex?secret=GEZDGNBVGY3TQOJQ"]);
        expect(document.body.textContent).not.toContain("GEZDGNBVGY3TQOJQ");
        expect(document.body.textContent).toContain("Not added: counter-based codes (HOTP) are not supported");
    });

    it("ticks the account with a clear fit, adds only ticked accounts with a login, and says what was added", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        typeKey("some link");
        press(/Continue/);
        await waitFor(() => expect(row("a0")).toBeTruthy());
        const ticks = screen.getAllByRole("checkbox") as HTMLInputElement[];
        expect(ticks.map((t) => t.checked)).toEqual([true, false]);
        press(/Add \(1\)/);
        await waitFor(() => expect(commitCodes).toHaveBeenCalledWith("t1", [{ id: "a0", entry: "github" }]));
        await waitFor(() => expect(screen.getByText("Added 1 code.")).toBeTruthy());
    });

    it("keeps the accounts that were refused on screen for another try, and does not send the ones already added again", async () => {
        commitCodes.mockResolvedValueOnce({ added: [{ id: "a0", entry: "github", label: "GitHub", replaced: false }], refused: [{ id: "a1", why: "another account of this batch goes to the same login" }] });
        commitCodes.mockResolvedValueOnce({ added: [{ id: "a1", entry: "other", label: "Other", replaced: false }], refused: [] });
        render(() => <VaultCodeAdd onDone={() => {}} />);
        typeKey("some link");
        press(/Continue/);
        await waitFor(() => expect(row("a1")).toBeTruthy());
        fireEvent.change(row("a1").querySelector("select") as HTMLSelectElement, { target: { value: "github" } });
        press(/Add \(2\)/);
        await waitFor(() => expect(document.body.textContent).toContain("another account of this batch goes to the same login"));
        expect(document.body.textContent).toContain("Added 1 code.");
        expect(document.querySelector('[data-account="a0"]')).toBeNull();
        fireEvent.change(row("a1").querySelector("select") as HTMLSelectElement, { target: { value: "other" } });
        press(/Add \(1\)/);
        await waitFor(() => expect(commitCodes).toHaveBeenLastCalledWith("t1", [{ id: "a1", entry: "other" }]));
        await waitFor(() => expect(screen.getByText("Added 2 codes.")).toBeTruthy());
    });

    it("offers no master login and leaves an account with no login unticked", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        typeKey("some link");
        press(/Continue/);
        await waitFor(() => expect(row("a1")).toBeTruthy());
        const choices = [...document.querySelectorAll('[data-account="a1"] option')].map((o) => o.textContent);
        expect(choices).toContain("Other · bo");
        expect(choices.join(" ")).not.toContain("Bank");
    });

    it("says a chosen login that holds a code already will have it replaced, suggested or not", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        typeKey("some link");
        press(/Continue/);
        await waitFor(() => expect(row("a1")).toBeTruthy());
        const pick = row("a1").querySelector("select") as HTMLSelectElement;
        expect(row("a1").textContent).not.toContain("replaced");
        fireEvent.change(pick, { target: { value: "coded" } });
        await waitFor(() => expect(row("a1").textContent).toContain("replaced"));
    });

    it("reads images in the pane and sends only the text of their codes", async () => {
        readQrCodes.mockResolvedValue(["otpauth-migration://offline?data=AAAA"]);
        render(() => <VaultCodeAdd onDone={() => {}} />);
        const file = new File(["x"], "shot.png", { type: "image/png" });
        const input = document.querySelector('input[type="file"]') as HTMLInputElement;
        fireEvent.change(input, { target: { files: [file] } });
        await waitFor(() => expect(screen.getByText("Read 1 QR code from an image.")).toBeTruthy());
        press(/Continue/);
        await waitFor(() => expect(inspectCodes).toHaveBeenCalledWith(["otpauth-migration://offline?data=AAAA"]));
    });

    it("says which codes of an authenticator export are still to add", async () => {
        const parts = [0, 1, 2, 3, 4].map((i) => exportLink(7, 5, i));
        readQrCodes.mockResolvedValueOnce([parts[0]]);
        render(() => <VaultCodeAdd onDone={() => {}} />);
        const input = document.querySelector('input[type="file"]') as HTMLInputElement;
        fireEvent.change(input, { target: { files: [new File(["x"], "one.png", { type: "image/png" })] } });
        await waitFor(() => expect(screen.getByText("Read 1 of 5 export codes: add 2, 3, 4, 5.")).toBeTruthy());
        readQrCodes.mockResolvedValueOnce(parts.slice(1));
        fireEvent.change(input, { target: { files: [new File(["x"], "rest.png", { type: "image/png" })] } });
        await waitFor(() => expect(screen.getByText("All 5 export codes were read.")).toBeTruthy());
        expect(screen.queryByText(/of 5 export codes: add/)).toBeNull();
    });

    it("counts export links pasted as text along with the codes read from pictures", async () => {
        const parts = [0, 1, 2, 3, 4].map((i) => exportLink(7, 5, i));
        readQrCodes.mockResolvedValueOnce(parts.slice(0, 3));
        render(() => <VaultCodeAdd onDone={() => {}} />);
        const input = document.querySelector('input[type="file"]') as HTMLInputElement;
        fireEvent.change(input, { target: { files: [new File(["x"], "some.png", { type: "image/png" })] } });
        await waitFor(() => expect(screen.getByText("Read 3 of 5 export codes: add 4, 5.")).toBeTruthy());
        fireEvent.input(document.querySelector("textarea")!, { target: { value: `${parts[3]}\n${parts[4]}` } });
        await waitFor(() => expect(screen.getByText("All 5 export codes were read.")).toBeTruthy());
    });

    it("names the paste shortcut of the platform", () => {
        setPlatform("darwin");
        render(() => <VaultCodeAdd onDone={() => {}} />);
        expect(screen.getByText(/\(⌘V\)/)).toBeTruthy();
        cleanup();
        setPlatform("linux");
        render(() => <VaultCodeAdd onDone={() => {}} />);
        expect(screen.getByText(/\(Ctrl\+V\)/)).toBeTruthy();
        setPlatform("darwin");
    });

    it("tells the limit, and says when an image holds more codes than that", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        expect(screen.getByText(/One image can hold up to 12 QR codes\./)).toBeTruthy();
        readQrCodes.mockResolvedValueOnce(Array.from({ length: 13 }, (_, i) => `otpauth://totp/Made%20Up:person${i}?secret=AAAAAAAA`));
        const input = document.querySelector('input[type="file"]') as HTMLInputElement;
        fireEvent.change(input, { target: { files: [new File(["x"], "many.png", { type: "image/png" })] } });
        await waitFor(() => expect(screen.getByText("Read 12; add the rest in another screenshot.")).toBeTruthy());
        expect(screen.getByText("Read 12 QR codes from an image.")).toBeTruthy();
        press(/Continue/);
        await waitFor(() => expect(inspectCodes.mock.calls[0][0]).toHaveLength(12));
    });

    it("says when an image holds no QR code", async () => {
        readQrCodes.mockResolvedValue([]);
        render(() => <VaultCodeAdd onDone={() => {}} />);
        const input = document.querySelector('input[type="file"]') as HTMLInputElement;
        fireEvent.change(input, { target: { files: [new File(["x"], "shot.png", { type: "image/png" })] } });
        await waitFor(() => expect(screen.getByText("No QR code was found in that image.")).toBeTruthy());
    });

    it("tells srv to forget the keys when the panel is closed before they are added", async () => {
        const { unmount } = render(() => <VaultCodeAdd onDone={() => {}} />);
        typeKey("some link");
        press(/Continue/);
        await waitFor(() => expect(row("a0")).toBeTruthy());
        unmount();
        expect(cancelCodes).toHaveBeenCalledWith("t1");
    });

    const keyFile = (name: string, text: string, type = "application/json") => {
        const file = new File([text], name, { type });
        Object.defineProperty(file, "text", { value: async () => text });
        return file;
    };
    const chooseFile = (file: File) => fireEvent.change(document.querySelector('input[type="file"]') as HTMLInputElement, { target: { files: [file] } });
    const SEALED = '{"version":1,"header":{"slots":[]},"db":"c2VhbGVk"}';
    const PLAIN_BACKUP = '{"services":[{"name":"Other","secret":"MFRGGZDFMZTWQ2LKNNWG23TPOA","otp":{"account":"me"}}]}';

    it("sends a text file or a plain backup as it is, with no password asked for", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        chooseFile(keyFile("backup.json", PLAIN_BACKUP));
        await waitFor(() => expect(screen.getByText("Read the file backup.json.")).toBeTruthy());
        expect(screen.queryByLabelText(/Password of the backup/)).toBeNull();
        press(/Continue/);
        await waitFor(() => expect(inspectCodes).toHaveBeenCalledWith([PLAIN_BACKUP]));
    });

    it("asks for the password of a protected backup before anything is sent, sends it once, and keeps none of it", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        chooseFile(keyFile("aegis.json", SEALED));
        await waitFor(() => expect(screen.getByText("aegis.json is protected by a password: type it below.")).toBeTruthy());
        const continueButton = screen.getByRole("button", { name: /Continue/ }) as HTMLButtonElement;
        expect(continueButton.disabled).toBe(true);
        const field = document.querySelector('input[type="password"]') as HTMLInputElement;
        expect(field).toBeTruthy();
        fireEvent.input(field, { target: { value: "made up password" } });
        expect(continueButton.disabled).toBe(false);
        press(/Continue/);
        await waitFor(() => expect(inspectCodes).toHaveBeenCalledWith([SEALED], "made up password"));
        await waitFor(() => expect(row("a0")).toBeTruthy());
        expect(document.body.textContent).not.toContain("made up password");
        expect(document.body.textContent).not.toContain("c2VhbGVk");
    });

    it("keeps what was added when the password is wrong, shows why, and lets the person type it again", async () => {
        inspectCodes.mockRejectedValueOnce(new Error("that password does not open the backup (or the backup is damaged)"));
        render(() => <VaultCodeAdd onDone={() => {}} />);
        chooseFile(keyFile("2fas.json", '{"services":[],"servicesEncrypted":"YQ==:Yg==:Yw=="}'));
        await waitFor(() => expect(document.querySelector('input[type="password"]')).toBeTruthy());
        fireEvent.input(document.querySelector('input[type="password"]') as HTMLInputElement, { target: { value: "wrong" } });
        press(/Continue/);
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("does not open the backup"));
        expect(document.querySelector('input[type="password"]')).toBeTruthy();
        fireEvent.input(document.querySelector('input[type="password"]') as HTMLInputElement, { target: { value: "right" } });
        press(/Continue/);
        await waitFor(() => expect(inspectCodes).toHaveBeenLastCalledWith(['{"services":[],"servicesEncrypted":"YQ==:Yg==:Yw=="}'], "right"));
    });

    it("refuses a file that is too large without reading it, and ignores a file that is neither text nor a picture", async () => {
        render(() => <VaultCodeAdd onDone={() => {}} />);
        const big = keyFile("huge.json", "x");
        Object.defineProperty(big, "size", { value: 300 * 1024 });
        chooseFile(big);
        await waitFor(() => expect(screen.getByText("huge.json is too large (at most 256 KB): add the keys in smaller files.")).toBeTruthy());
        chooseFile(keyFile("movie.mp4", "x", "video/mp4"));
        expect((screen.getByRole("button", { name: /Continue/ }) as HTMLButtonElement).disabled).toBe(true);
    });
});
