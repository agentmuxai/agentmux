// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The window's notices: what a run publishes, the one toast at start (only for what is new, only when nothing holds it back),
// and snooze and dismiss going to srv with what they name.

import type { NoticeStateRow } from "@/types/rpc/NoticeStateRow";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: vi.fn() }));
vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/window/window-focus", () => ({ makeWindowFocusSignal: () => () => true }));
vi.mock("@/util/app-api", () => ({ getApi: () => undefined }));
vi.mock("./attention-toast", () => ({ noticesPaused: () => false }));
vi.mock("./usenotification", () => ({ setNotificationAction: vi.fn() }));

import { createNotices, NOTICES_TOAST_ID, toastFor, type NoticeDeps } from "./notices";
import type { Finding, Notice } from "./notice-checks";

const finding: Finding = {
    key: "vault-review",
    subjects: ["a", "b"],
    severity: "info",
    titleKey: "t",
    messageKey: "m",
    params: {},
    action: { kind: "open-vault", section: "review" },
    snooze: ["1d", "1w", "version"],
};

function setup(over: Partial<NoticeDeps> = {}, startStates: NoticeStateRow[] = [], told = 2) {
    const published: Notice[][] = [];
    const sets: unknown[] = [];
    let states = startStates;
    const toast = vi.fn();
    const deps: NoticeDeps = {
        run: async () => [finding],
        readStates: async () => states,
        set: async (req) => {
            sets.push(req);
            if (req.op === "dismiss") states = [{ key: req.key, told: req.subjects ?? [], dismissed: req.subjects ?? [], snooze_until_ms: 0, snooze_version: "" }];
            if (req.op === "snooze") states = [{ key: req.key, told: [], dismissed: [], snooze_until_ms: req.until_ms ?? 0, snooze_version: req.version ?? "" }];
            return { rows: states, fresh: req.op === "told" ? told : 0 };
        },
        publish: (l) => published.push(l),
        version: () => "1.0",
        now: () => 1000,
        enabled: () => true,
        toastEnabled: () => true,
        paused: () => false,
        inFront: () => true,
        toast,
        ...over,
    };
    return { notices: createNotices(deps), published, sets, toast };
}

describe("a run", () => {
    it("publishes the notices that are open", async () => {
        const { notices, published } = setup();
        await notices.refresh(false);
        expect(published.at(-1)?.map((n) => n.key)).toEqual(["vault-review"]);
    });

    it("publishes nothing, and runs no check, while notify:notices is off", async () => {
        const run = vi.fn(async () => [finding]);
        const { notices, published } = setup({ enabled: () => false, run });
        await notices.refresh(true);
        expect(run).not.toHaveBeenCalled();
        expect(published.at(-1)).toEqual([]);
    });

    it("keeps what it had when srv cannot be read", async () => {
        const { notices, published } = setup({ readStates: async () => Promise.reject(new Error("srv is away")) });
        await notices.refresh(false);
        expect(published.at(-1)).toHaveLength(1);
    });
});

describe("the toast at start", () => {
    it("says how many things there are, once, for a notice srv counts as new", async () => {
        const { notices, toast, sets } = setup();
        await notices.refresh(true);
        expect(sets).toEqual([{ key: "vault-review", op: "told", subjects: ["a", "b"] }]);
        expect(toast).toHaveBeenCalledTimes(1);
        expect(toast).toHaveBeenCalledWith(1);
    });

    it("is not said for a notice srv says the person was told about (another window said it)", async () => {
        const { notices, toast } = setup({}, [], 0);
        await notices.refresh(true);
        expect(toast).not.toHaveBeenCalled();
    });

    it("is not said for a notice whose subjects were all told before", async () => {
        const { notices, toast, sets } = setup({}, [{ key: "vault-review", told: ["a", "b"], dismissed: [], snooze_until_ms: 0, snooze_version: "" }]);
        await notices.refresh(true);
        expect(sets).toEqual([]);
        expect(toast).not.toHaveBeenCalled();
    });

    it("waits while Do Not Disturb is on, while no window is in front and while its setting is off, and tells srv nothing", async () => {
        for (const held of [{ paused: () => true }, { inFront: () => false }, { toastEnabled: () => false }]) {
            const { notices, toast, sets } = setup(held);
            await notices.refresh(true);
            expect(toast).not.toHaveBeenCalled();
            expect(sets).toEqual([]);
        }
    });

    it("is for the run at start only", async () => {
        const { notices, toast } = setup();
        await notices.refresh(false);
        expect(toast).not.toHaveBeenCalled();
    });
});

describe("what the person does with a notice", () => {
    it("dismisses it for the subjects it names now, and it goes", async () => {
        const { notices, published, sets } = setup();
        await notices.refresh(false);
        await notices.dismiss("vault-review");
        expect(sets.at(-1)).toEqual({ key: "vault-review", op: "dismiss", subjects: ["a", "b"] });
        expect(published.at(-1)).toEqual([]);
    });

    it("snoozes it for a day, a week or until the version changes, and it goes", async () => {
        const { notices, published, sets } = setup();
        await notices.refresh(false);
        await notices.snooze("vault-review", "1d");
        expect(sets.at(-1)).toEqual({ key: "vault-review", op: "snooze", until_ms: 1000 + 24 * 60 * 60 * 1000 });
        expect(published.at(-1)).toEqual([]);
        await notices.snooze("vault-review", "version");
        expect(sets.at(-1)).toEqual({ key: "vault-review", op: "snooze", version: "1.0" });
    });

    it("follows another window: what srv keeps changed, so the notice is read again", async () => {
        let states: NoticeStateRow[] = [];
        const { notices, published } = setup({ readStates: async () => states });
        await notices.refresh(false);
        expect(published.at(-1)).toHaveLength(1);
        states = [{ key: "vault-review", told: [], dismissed: ["a", "b"], snooze_until_ms: 0, snooze_version: "" }];
        await notices.reread();
        expect(published.at(-1)).toEqual([]);
    });
});

describe("the toast", () => {
  it("has one fixed id, is not kept in the history, says how many, and goes after its ten seconds although it has a button", () => {
    const toast = toastFor(3);
    expect(toast.id).toBe(NOTICES_TOAST_ID);
    expect(toast.history).toBe(false);
    expect(toast.title).toContain("3");
    expect(toast.expiresWithActions).toBe(true);
    expect(toast.expiration).toBeGreaterThan(Date.now());
    expect(toast.actions).toHaveLength(1);
  });
});
