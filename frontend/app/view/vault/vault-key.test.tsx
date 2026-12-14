// Vault key backup and restore through the host: the page names a place/file by the host's id, never a
// path, and the host's answers map to what the dialogs show (tasks #50130, #50188).

import { beforeEach, describe, expect, it, vi } from "vitest";

const { vaultKeyBackup, vaultKeyRestore } = vi.hoisted(() => ({
    vaultKeyBackup: vi.fn(async (_args: Record<string, unknown>) => ({}) as Record<string, unknown>),
    vaultKeyRestore: vi.fn(async (_args: Record<string, unknown>) => ({}) as Record<string, unknown>),
}));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vaultKeyBackup, vaultKeyRestore } }) }));

import {
    cancelKeyBackup,
    cancelKeyRestore,
    chooseKeyBackupPlace,
    chooseKeyRestoreFile,
    restoreVaultKey,
    writeKeyBackup,
} from "./vault-store";

beforeEach(() => {
    vaultKeyBackup.mockReset();
    vaultKeyRestore.mockReset();
});

describe("the Vault key backup host calls", () => {
    it("chooses a place by the host's id, keeps the synced folder, and writes with the passphrase only", async () => {
        vaultKeyBackup.mockResolvedValueOnce({
            pick_id: "pick-1",
            file_name: "agentmux-vault-key.vaultkey",
            folder: "C:/Users/a/Documents",
            synced_folder: "OneDrive",
        });
        const place = await chooseKeyBackupPlace("agentmux-vault-key-2026-12-14");
        expect(vaultKeyBackup).toHaveBeenCalledWith({ default_name: "agentmux-vault-key-2026-12-14" });
        expect(place).toEqual({
            pickId: "pick-1",
            fileName: "agentmux-vault-key.vaultkey",
            folder: "C:/Users/a/Documents",
            syncedFolder: "OneDrive",
        });
        vaultKeyBackup.mockResolvedValueOnce({ file_name: "agentmux-vault-key.vaultkey" });
        await writeKeyBackup(place!, "correct horse battery");
        expect(vaultKeyBackup).toHaveBeenLastCalledWith({ pick_id: "pick-1", passphrase: "correct horse battery" });
        expect(JSON.stringify(vaultKeyBackup.mock.calls)).not.toContain("Users/a");
    });

    it("answers null when the dialog is cancelled, and forgets the place when closed", async () => {
        vaultKeyBackup.mockResolvedValueOnce({ cancelled: true });
        expect(await chooseKeyBackupPlace("x")).toBeNull();
        vaultKeyBackup.mockResolvedValueOnce({});
        await cancelKeyBackup();
        expect(vaultKeyBackup).toHaveBeenLastCalledWith({ cancel: true });
    });
});

describe("the Vault key restore host calls", () => {
    it("picks the backup file by id and restores with its passphrase, reporting what happened", async () => {
        vaultKeyRestore.mockResolvedValueOnce({ pick_id: "pick-2", file_name: "agentmux-vault-key.vaultkey" });
        const file = await chooseKeyRestoreFile();
        expect(vaultKeyRestore).toHaveBeenCalledWith({});
        expect(file).toEqual({ pickId: "pick-2", fileName: "agentmux-vault-key.vaultkey" });
        vaultKeyRestore.mockResolvedValueOnce({ status: "restored", replaced: false, checked: 7 });
        expect(await restoreVaultKey(file!, "correct horse battery")).toEqual({ status: "restored", replaced: false, checked: 7 });
        expect(vaultKeyRestore).toHaveBeenLastCalledWith({ pick_id: "pick-2", passphrase: "correct horse battery" });
        vaultKeyRestore.mockResolvedValueOnce({ status: "already" });
        expect((await restoreVaultKey(file!, "x")).status).toBe("already");
    });

    it("answers null when no file is chosen, and forgets the file when closed", async () => {
        vaultKeyRestore.mockResolvedValueOnce({ cancelled: true });
        expect(await chooseKeyRestoreFile()).toBeNull();
        vaultKeyRestore.mockResolvedValueOnce({});
        await cancelKeyRestore();
        expect(vaultKeyRestore).toHaveBeenLastCalledWith({ pick_id: "", cancel: true });
    });
});
