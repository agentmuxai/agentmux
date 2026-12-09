// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: () => {},
    agentRoster: () => [
        { id: "uid-1", slug: "jory", name: "Jory" },
        { id: "uid-2", slug: "pell", name: "Pell" },
    ],
}));

import { setChatClient } from "./chat-client";
import { createFakeChat, type FakeChat } from "./chat-fake-client";
import { ChatNew } from "./chat-new";
import { chatSelf, resetChatStore, retainChat } from "./chat-store";

let fake: FakeChat;
let release: () => void;
const onDone = vi.fn();
const onCancel = vi.fn();

const create = () => screen.getByRole("button", { name: "Create" }) as HTMLButtonElement;
const pick = (name: string) => fireEvent.click(screen.getByRole("button", { name: new RegExp(name) }));

beforeEach(async () => {
    fake = createFakeChat([]);
    fake.peopleList = [
        { principal: { kind: "person", id: "acct_kit", name: "Kit Lee" }, reachable: false, can_chat: true },
        { principal: { kind: "person", id: "acct_bo", name: "Bo" }, reachable: true, can_chat: false },
    ];
    setChatClient(fake);
    release = retainChat();
    await vi.waitFor(() => expect(chatSelf()).not.toBeNull());
    onDone.mockClear();
    onCancel.mockClear();
});

afterEach(() => {
    cleanup();
    release();
    setChatClient(null);
    resetChatStore();
});

describe("a new conversation", () => {
    it("is a message to one: Create waits for one pick, and a second pick replaces the first", async () => {
        render(() => <ChatNew onDone={onDone} onCancel={onCancel} />);
        expect(create().disabled).toBe(true);
        expect(screen.getByText("Pick one person or agent.")).toBeTruthy();
        pick("Jory");
        pick("Pell");
        expect(create().disabled).toBe(false);
        fireEvent.click(create());
        await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
        const made = fake.conversations[0];
        expect(made.kind).toBe("dm");
        expect(made.members.slice(1).map((m) => m.principal.id)).toEqual(["pell"]);
        expect(onDone).toHaveBeenCalledWith(made.id);
    });

    it("is a group of two or more, with a name it may leave out", async () => {
        render(() => <ChatNew onDone={onDone} onCancel={onCancel} />);
        fireEvent.click(screen.getByRole("radio", { name: "Group" }));
        pick("Jory");
        expect(create().disabled).toBe(true);
        pick("Pell");
        expect(create().disabled).toBe(false);
        fireEvent.click(create());
        await waitFor(() => expect(onDone).toHaveBeenCalled());
        expect(fake.conversations[0]).toMatchObject({ kind: "group", name: "" });
        expect(fake.conversations[0].members.length).toBe(3);
    });

    it("is a channel that needs a name, and may have no one else in it", async () => {
        render(() => <ChatNew onDone={onDone} onCancel={onCancel} />);
        fireEvent.click(screen.getByRole("radio", { name: "Channel" }));
        expect(create().disabled).toBe(true);
        expect(screen.getByText("Give the channel a name.")).toBeTruthy();
        fireEvent.input(screen.getByRole("textbox"), { target: { value: " dev " } });
        expect(create().disabled).toBe(false);
        fireEvent.click(create());
        await waitFor(() => expect(onDone).toHaveBeenCalled());
        expect(fake.conversations[0]).toMatchObject({ kind: "channel", name: "dev" });
    });

    it("shows a person of another machine who cannot be sealed to, and cannot be picked", async () => {
        render(() => <ChatNew onDone={onDone} onCancel={onCancel} />);
        const bo = await screen.findByRole("button", { name: /Bo/ });
        expect((bo as HTMLButtonElement).disabled).toBe(true);
        expect(bo.textContent).toContain("Pair with a code to chat");
        const kit = screen.getByRole("button", { name: /Kit Lee/ });
        expect((kit as HTMLButtonElement).disabled).toBe(false);
        expect(kit.textContent).toContain("offline");
    });

    it("says why srv refused, keeps what was picked, and does not open anything", async () => {
        render(() => <ChatNew onDone={onDone} onCancel={onCancel} />);
        pick("Jory");
        fake.refuseAction = "no home for that";
        fireEvent.click(create());
        await screen.findByText("Couldn't start it: no home for that");
        expect(onDone).not.toHaveBeenCalled();
        expect(create().disabled).toBe(false);
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(onCancel).toHaveBeenCalledTimes(1);
    });
});
