// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The lock and the error line every Vault dialog shares. */

import { createRoot } from "solid-js";
import { describe, expect, it } from "vitest";

import { createAsyncAction, errorText } from "./vault-action";

describe("errorText", () => {
    it("is an Error's message, and anything else as it prints", () => {
        expect(errorText(new Error("no keychain"))).toBe("no keychain");
        expect(errorText("refused")).toBe("refused");
        expect(errorText(404)).toBe("404");
        expect(errorText(null)).toBe("null");
    });
});

describe("createAsyncAction", () => {
    it("is locked exactly while the call runs, and says it ran through", async () => {
        const a = createRoot(() => createAsyncAction());
        expect(a.busy()).toBe(false);
        let answer!: () => void;
        const done = a.run(() => new Promise<void>((r) => (answer = r)));
        expect(a.busy()).toBe(true);
        answer();
        expect(await done).toBe(true);
        expect(a.busy()).toBe(false);
        expect(a.error()).toBeNull();
    });

    it("starts nothing while a run is going, and takes the next one after", async () => {
        const a = createRoot(() => createAsyncAction());
        let answer!: () => void;
        let calls = 0;
        const what = () => {
            calls++;
            return new Promise<void>((r) => (answer = r));
        };
        const first = a.run(what);
        expect(await a.run(what)).toBe(false);
        expect(calls).toBe(1);
        expect(a.busy()).toBe(true);
        answer();
        expect(await first).toBe(true);
        void a.run(what);
        expect(calls).toBe(2);
    });

    it("takes its first call although it starts locked", async () => {
        const a = createRoot(() => createAsyncAction({ busy: true }));
        expect(await a.run(async () => {})).toBe(true);
    });

    it("overlaps runs where it is asked to", async () => {
        const a = createRoot(() => createAsyncAction({ overlap: true }));
        let calls = 0;
        const answers: (() => void)[] = [];
        const what = () => {
            calls++;
            return new Promise<void>((r) => answers.push(r));
        };
        const both = [a.run(what), a.run(what)];
        expect(calls).toBe(2);
        answers[0]();
        await both[0];
        expect(a.busy(), "one is still going").toBe(true);
        answers[1]();
        await both[1];
        expect(a.busy()).toBe(false);
    });

    it("shows why a call failed, unlocks, and does not throw", async () => {
        const a = createRoot(() => createAsyncAction());
        expect(await a.run(() => Promise.reject(new Error("disk full")))).toBe(false);
        expect(a.error()).toBe("disk full");
        expect(a.busy()).toBe(false);
        expect(await a.run(() => Promise.reject("plain text"))).toBe(false);
        expect(a.error()).toBe("plain text");
    });

    it("catches a throw made before the first await", async () => {
        const a = createRoot(() => createAsyncAction());
        const ok = await a.run(() => {
            throw new Error("thrown at once");
        });
        expect(ok).toBe(false);
        expect(a.error()).toBe("thrown at once");
        expect(a.busy()).toBe(false);
    });

    it("clears the last failure as the next run starts", async () => {
        const a = createRoot(() => createAsyncAction());
        await a.run(() => Promise.reject(new Error("first")));
        let answer!: () => void;
        const done = a.run(() => new Promise<void>((r) => (answer = r)));
        expect(a.error()).toBeNull();
        answer();
        await done;
        expect(a.error()).toBeNull();
    });

    it("with keepError, leaves the last failure on screen until the next answer", async () => {
        const a = createRoot(() => createAsyncAction({ keepError: true }));
        await a.run(() => Promise.reject(new Error("first")));
        let fail!: (e: unknown) => void;
        const done = a.run(() => new Promise<void>((_, r) => (fail = r)));
        expect(a.busy()).toBe(true);
        expect(a.error()).toBe("first");
        fail(new Error("second"));
        await done;
        expect(a.error()).toBe("second");
    });

    it("starts locked when asked, and a dialog's own message is not a run", async () => {
        const a = createRoot(() => createAsyncAction({ busy: true }));
        expect(a.busy()).toBe(true);
        a.setError("choose both parts of the date");
        expect(a.error()).toBe("choose both parts of the date");
        await a.run(() => Promise.resolve());
        expect(a.busy()).toBe(false);
        expect(a.error()).toBeNull();
    });
});
