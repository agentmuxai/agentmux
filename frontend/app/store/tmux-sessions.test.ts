// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const settings = vi.hoisted(() => ({ value: {} as Record<string, unknown> }));
const rpc = vi.hoisted(() => ({
    TmuxSessionsCommand: vi.fn(),
    TmuxAttachCommand: vi.fn(),
    TmuxDetachCommand: vi.fn(),
}));
const pushNotification = vi.hoisted(() => vi.fn());

vi.mock("@/app/store/config-signals", () => ({ settingsAtom: () => settings.value }));
vi.mock("@/app/store/global", () => ({ atoms: { workspace: () => ({ oid: "ws-1" }) } }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { attachTmuxSession, refreshTmuxSessions, tmuxSessionEntries } from "./tmux-sessions";

const SESSIONS = {
    sessions: [
        { name: "work", windows: 3, attached: false },
        { name: "logs", windows: 1, attached: true },
    ],
};

beforeEach(() => {
    vi.clearAllMocks();
    settings.value = {};
    rpc.TmuxSessionsCommand.mockResolvedValue(SESSIONS);
    rpc.TmuxAttachCommand.mockResolvedValue({ changed: true });
    rpc.TmuxDetachCommand.mockResolvedValue({ changed: true });
});

describe("the palette's tmux rows", () => {
    it("are empty with tmux:control off, and tmux is not asked", async () => {
        expect(tmuxSessionEntries()).toEqual([]);
        await Promise.resolve();
        expect(rpc.TmuxSessionsCommand).not.toHaveBeenCalled();
    });

    it("list each session once tmux:control is on: attach for one not mirrored, detach for one that is", async () => {
        settings.value = { "tmux:control": true };
        await refreshTmuxSessions(true);
        const rows = tmuxSessionEntries().map((e) => [e.id, e.label, e.detail]);
        expect(rows).toEqual([
            ["tmux:attach:work", "Attach tmux session: work", "3 windows"],
            ["tmux:detach:logs", "Detach tmux session: logs", "1 window"],
        ]);
    });

    it("attach into the workspace in view, and say why when it fails", async () => {
        settings.value = { "tmux:control": true };
        await refreshTmuxSessions(true);
        const [attach] = tmuxSessionEntries();
        await attach.execute();
        expect(rpc.TmuxAttachCommand).toHaveBeenCalledWith(expect.anything(), {
            connection: "local",
            session: "work",
            workspaceId: "ws-1",
        });
        rpc.TmuxAttachCommand.mockRejectedValue("the tmux session work does not exist");
        await attachTmuxSession("work");
        expect(pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ title: "Couldn't attach work", message: "the tmux session work does not exist" })
        );
    });

    it("are empty when tmux cannot be asked", async () => {
        settings.value = { "tmux:control": true };
        rpc.TmuxSessionsCommand.mockRejectedValue("no tmux");
        await refreshTmuxSessions(true);
        expect(tmuxSessionEntries()).toEqual([]);
    });
});
