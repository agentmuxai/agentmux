// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const apiMocks = vi.hoisted(() => ({
    authSubmit: vi.fn().mockResolvedValue(undefined),
    authSave: vi.fn().mockResolvedValue(undefined),
    authCancel: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        browserPanes: {
            authSubmit: apiMocks.authSubmit,
            authSave: apiMocks.authSave,
            authCancel: apiMocks.authCancel,
        },
    }),
}));

import type { ModalLayerApi } from "@/element/modal-layer";
import { createSignInQueue, type AuthChallenge } from "./browser-auth-queue";
import type { BrowserViewModel } from "./browser-model";

const flushMicrotasks = () => new Promise<void>((resolve) => queueMicrotask(resolve));

describe("browser-auth-queue", () => {
    let modalLayer: {
        open: ReturnType<typeof vi.fn>;
        close: ReturnType<typeof vi.fn>;
    };
    let diag: ReturnType<typeof vi.fn<(msg: string) => void>>;
    let model: BrowserViewModel;

    const challenge = (id: string, overrides: Partial<AuthChallenge> = {}): AuthChallenge => ({
        request_id: id,
        origin: "https://example.com",
        host: "example.com",
        port: 443,
        realm: "Admin Area",
        is_proxy: false,
        ...overrides,
    });

    beforeEach(() => {
        vi.clearAllMocks();
        modalLayer = {
            open: vi.fn(),
            close: vi.fn(),
        };
        diag = vi.fn((_msg: string) => {});
        model = { blockId: "block-test-1" } as unknown as BrowserViewModel;
    });

    it("asking() reflects empty, active, queued, and settled states", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        expect(queue.asking()).toBe(false);

        const c1 = challenge("r1");
        queue.add(c1);
        expect(queue.asking()).toBe(true);

        const c2 = challenge("r2");
        queue.add(c2);
        expect(queue.asking()).toBe(true);

        // Resolve c1
        const c1Modal = modalLayer.open.mock.calls[0][0];
        c1Modal.onSubmit("user1", "pass1", false);
        expect(queue.asking()).toBe(true); // c2 still pending/queued

        await flushMicrotasks();
        expect(queue.asking()).toBe(true); // c2 active

        // Cancel c2
        const c2Modal = modalLayer.open.mock.calls[1][0];
        c2Modal.onCancel();
        expect(queue.asking()).toBe(false);

        await flushMicrotasks();
        expect(queue.asking()).toBe(false);
    });

    it("asking() remains true while active modal is closing even if pending was cleared", () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        queue.add(challenge("r1"));
        expect(queue.asking()).toBe(true);

        let askingDuringClose = false;
        modalLayer.close.mockImplementation(() => {
            askingDuringClose = queue.asking();
            modalLayer.open.mock.calls[0][0].onCancel();
        });

        queue.settle(["r1"]);
        expect(askingDuringClose).toBe(true);
        expect(queue.asking()).toBe(false);
    });

    it("falls back to host:port when challenge origin is empty", () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        queue.add(challenge("r1", { origin: "", host: "proxy.internal", port: 8080 }));
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(modalLayer.open.mock.calls[0][0]).toMatchObject({
            kind: "browser-auth",
            blockId: "block-test-1",
            requestId: "r1",
            origin: "proxy.internal:8080",
            realm: "Admin Area",
            isProxy: false,
        });
    });

    it("uses provided origin when present", () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        queue.add(challenge("r1", { origin: "https://auth.service.net", host: "auth.service.net", port: 443 }));
        expect(modalLayer.open.mock.calls[0][0].origin).toBe("https://auth.service.net");
    });

    it("serializes modal prompts and drains queue across microtasks", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1");
        const c2 = challenge("r2");
        const c3 = challenge("r3");

        queue.add(c1);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(modalLayer.open.mock.calls[0][0].requestId).toBe("r1");

        queue.add(c2);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(diag).toHaveBeenCalledWith("auth-queue request_id=r2 depth=1");

        queue.add(c3);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(diag).toHaveBeenCalledWith("auth-queue request_id=r3 depth=2");

        // Submit first prompt
        modalLayer.open.mock.calls[0][0].onSubmit("alice", "pass1", false);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);

        await flushMicrotasks();
        expect(modalLayer.open).toHaveBeenCalledTimes(2);
        expect(modalLayer.open.mock.calls[1][0].requestId).toBe("r2");

        // Cancel second prompt
        modalLayer.open.mock.calls[1][0].onCancel();
        expect(modalLayer.open).toHaveBeenCalledTimes(2);

        await flushMicrotasks();
        expect(modalLayer.open).toHaveBeenCalledTimes(3);
        expect(modalLayer.open.mock.calls[2][0].requestId).toBe("r3");

        // Submit third prompt
        modalLayer.open.mock.calls[2][0].onSubmit("carol", "pass3", false);
        await flushMicrotasks();
        expect(modalLayer.open).toHaveBeenCalledTimes(3);
        expect(queue.asking()).toBe(false);
    });

    it("suppresses duplicate challenges already in-flight or queued", () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1");
        queue.add(c1);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);

        // Add c1 again: ignored
        queue.add(c1);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);

        const c2 = challenge("r2");
        queue.add(c2);
        expect(diag).toHaveBeenCalledWith("auth-queue request_id=r2 depth=1");

        // Add c2 again: ignored
        queue.add(c2);
        expect(diag).toHaveBeenCalledTimes(1); // only the first queue message
    });

    it("settles queued challenge without closing active modal or leaving stale item at index 0", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1");
        const c2 = challenge("r2"); // at queue index 0

        queue.add(c1);
        queue.add(c2);
        expect(queue.asking()).toBe(true);

        // Settle only c2 (index 0 of queue, active is c1)
        queue.settle(["r2"]);
        // activeId is r1, so modalLayer.close must NOT be called
        expect(modalLayer.close).not.toHaveBeenCalled();

        // When c1 finishes, queue should have been spliced clean (i >= 0),
        // so drain does not process c2 and asking becomes false immediately.
        modalLayer.open.mock.calls[0][0].onSubmit("u1", "p1", false);
        expect(queue.asking()).toBe(false);

        await flushMicrotasks();
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(queue.asking()).toBe(false);
    });

    it("maintains active lock during drain scheduling so concurrent add is queued", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1");
        const c2 = challenge("r2");
        const c3 = challenge("r3");

        queue.add(c1);
        queue.add(c2);

        // Submit c1: drain shifts c2 and sets active = true before queueMicrotask
        modalLayer.open.mock.calls[0][0].onSubmit("u1", "p1", false);

        // Before microtask fires, active must be true so adding c3 queues it rather than opening immediately
        queue.add(c3);
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(diag).toHaveBeenCalledWith("auth-queue request_id=r3 depth=1");

        await flushMicrotasks();
        // Now c2 is opened
        expect(modalLayer.open).toHaveBeenCalledTimes(2);
        expect(modalLayer.open.mock.calls[1][0].requestId).toBe("r2");

        modalLayer.open.mock.calls[1][0].onCancel();
        await flushMicrotasks();
        // Now c3 is opened
        expect(modalLayer.open).toHaveBeenCalledTimes(3);
        expect(modalLayer.open.mock.calls[2][0].requestId).toBe("r3");
    });

    it("settles challenges without triggering host authCancel", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1");
        const c2 = challenge("r2");
        const c3 = challenge("r3");

        queue.add(c1);
        queue.add(c2);
        queue.add(c3);

        // Settle active challenge c1 and queued c2
        modalLayer.close.mockImplementation(() => {
            // While modalLayer is closing, active is still true even though pending was cleared by settle
            expect(queue.asking()).toBe(true);
            // When modalLayer closes, it runs modal's onCancel cleanup
            modalLayer.open.mock.calls[0][0].onCancel();
        });

        queue.settle(["r1", "r2"]);
        expect(modalLayer.close).toHaveBeenCalledTimes(1);
        expect(apiMocks.authCancel).not.toHaveBeenCalled();

        // c1 and c2 are settled, draining should skip c2 and open c3
        await flushMicrotasks();
        expect(modalLayer.open).toHaveBeenCalledTimes(2);
        expect(modalLayer.open.mock.calls[1][0].requestId).toBe("r3");

        // Normal cancellation of c3 calls authCancel
        modalLayer.open.mock.calls[1][0].onCancel();
        expect(apiMocks.authCancel).toHaveBeenCalledWith("r3");
        expect(diag).toHaveBeenCalledWith("auth-cancel request_id=r3");
    });

    it("does not open a queued box that was settled between two boxes", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1");
        const c2 = challenge("r2");
        const c3 = challenge("r3");

        queue.add(c1);
        queue.add(c2);
        queue.add(c3);

        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(modalLayer.open.mock.calls[0][0].requestId).toBe("r1");

        // Answer r1: drain shifts r2 and schedules queueMicrotask
        modalLayer.open.mock.calls[0][0].onSubmit("u1", "p1", false);

        // BEFORE the microtask runs, host settles r2
        queue.settle(["r2"]);

        // Now run the microtask: r2 is no longer pending, so open(next) must NOT be called for r2.
        // Instead, drain must skip r2 and open r3!
        await flushMicrotasks();
        expect(modalLayer.open).toHaveBeenCalledTimes(2);
        expect(modalLayer.open.mock.calls[1][0].requestId).toBe("r3");
    });

    it("dispose cancels each waiting challenge exactly once and nothing opens afterwards", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        queue.add(challenge("r1"));
        queue.add(challenge("r2"));
        queue.add(challenge("r3"));

        // Answer r1, drain is in-flight
        modalLayer.open.mock.calls[0][0].onSubmit("u1", "p1", false);

        // Dispose between boxes
        queue.dispose();

        // Exactly once for each waiting challenge (r2 and r3, since r1 was already submitted)
        expect(apiMocks.authCancel).toHaveBeenCalledTimes(2);
        expect(apiMocks.authCancel).toHaveBeenNthCalledWith(1, "r2");
        expect(apiMocks.authCancel).toHaveBeenNthCalledWith(2, "r3");
        expect(queue.asking()).toBe(false);

        await flushMicrotasks();
        // Nothing opens after dispose
        expect(modalLayer.open).toHaveBeenCalledTimes(1);
    });

    it("dispose cancels the active on-screen box and waiting queue, without duplicate cancel on modal close", () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        queue.add(challenge("r1")); // r1 is on screen (active)
        queue.add(challenge("r2")); // r2 is waiting in queue

        expect(modalLayer.open).toHaveBeenCalledTimes(1);
        expect(modalLayer.open.mock.calls[0][0].requestId).toBe("r1");

        // Dispose with r1 on screen and r2 waiting
        queue.dispose();

        // r1 and r2 are each cancelled exactly once
        expect(apiMocks.authCancel).toHaveBeenCalledTimes(2);
        expect(apiMocks.authCancel).toHaveBeenNthCalledWith(1, "r1");
        expect(apiMocks.authCancel).toHaveBeenNthCalledWith(2, "r2");
        expect(queue.asking()).toBe(false);

        // When the on-screen box then unmounts/closes and runs its onCancel cleanup,
        // pending was already cleared so no second authCancel is sent for r1
        modalLayer.open.mock.calls[0][0].onCancel();
        expect(apiMocks.authCancel).toHaveBeenCalledTimes(2);
    });

    it("forwards is_proxy flag to both the modal dialog and authSave", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const cProxy = challenge("r-proxy", { is_proxy: true });
        queue.add(cProxy);

        expect(modalLayer.open).toHaveBeenCalledWith(
            expect.objectContaining({ isProxy: true })
        );

        modalLayer.open.mock.calls[0][0].onSubmit("proxy_user", "proxy_pass", true);

        expect(apiMocks.authSave).toHaveBeenCalledWith(
            expect.objectContaining({ isProxy: true })
        );
    });

    it("isolates authSave payload and calls it only when save is true", async () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const c1 = challenge("r1", { is_proxy: true, realm: "Corporate Proxy" });
        queue.add(c1);

        // Submit without saving
        modalLayer.open.mock.calls[0][0].onSubmit("user_no_save", "pass_no_save", false);
        expect(apiMocks.authSubmit).toHaveBeenCalledWith("r1", "user_no_save", "pass_no_save");
        expect(apiMocks.authSave).not.toHaveBeenCalled();

        await flushMicrotasks();

        // Add second challenge and submit with save = true
        const c2 = challenge("r2", { is_proxy: false, realm: "Member Area" });
        queue.add(c2);
        await flushMicrotasks();

        modalLayer.open.mock.calls[1][0].onSubmit("user_save", "pass_save", true);
        expect(apiMocks.authSubmit).toHaveBeenCalledWith("r2", "user_save", "pass_save");
        expect(apiMocks.authSave).toHaveBeenCalledWith({
            blockId: "block-test-1",
            origin: "https://example.com",
            realm: "Member Area",
            isProxy: false,
            username: "user_save",
            password: "pass_save",
        });
    });

    it("handles and logs authSubmit and authSave rejections without leaking credentials", async () => {
        apiMocks.authSubmit.mockRejectedValueOnce(new Error("network failure"));
        apiMocks.authSave.mockRejectedValueOnce(new Error("disk full"));

        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const sensitiveUser = "top_secret_failed_user";
        const sensitivePass = "top_secret_failed_pass";

        queue.add(challenge("r1"));
        modalLayer.open.mock.calls[0][0].onSubmit(sensitiveUser, sensitivePass, true);

        await flushMicrotasks();
        await flushMicrotasks();

        expect(diag).toHaveBeenCalledWith(expect.stringContaining("auth-submit-failed err=Error: network failure"));
        expect(diag).toHaveBeenCalledWith(expect.stringContaining("auth-save-failed err=Error: disk full"));

        for (const [msg] of diag.mock.calls) {
            expect(msg).not.toContain(sensitiveUser);
            expect(msg).not.toContain(sensitivePass);
        }
    });

    it("redacts username and password from diag messages", () => {
        const queue = createSignInQueue({
            model,
            modalLayer: modalLayer as unknown as ModalLayerApi,
            diag,
        });

        const sensitiveUser = "super_secret_user_xyz";
        const sensitivePass = "super_secret_pass_123";

        queue.add(challenge("r1"));
        queue.add(challenge("r2"));

        modalLayer.open.mock.calls[0][0].onSubmit(sensitiveUser, sensitivePass, true);

        for (const [msg] of diag.mock.calls) {
            expect(msg).not.toContain(sensitiveUser);
            expect(msg).not.toContain(sensitivePass);
        }

        expect(diag).toHaveBeenCalledWith("auth-submit request_id=r1 save=true");
        expect(diag).toHaveBeenCalledWith("auth-queue request_id=r2 depth=1");
    });
});
