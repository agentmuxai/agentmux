// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings › Lobby: requests as the person's alone, and accepting one. */

import { PRIVATE_SELECTOR } from "@/app/capture/capture-mask";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ContactsView } from "@/types/rpc/ContactsView";

const view = vi.fn();
const accept = vi.fn();
const ignore = vi.fn();
const block = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ContactsViewCommand: (...args: unknown[]) => view(...args),
        ContactsAcceptCommand: (...args: unknown[]) => accept(...args),
        ContactsIgnoreCommand: (...args: unknown[]) => ignore(...args),
        ContactsBlockCommand: (...args: unknown[]) => block(...args),
        ListAgentDefinitionsCommand: () => Promise.resolve([{ name: "Front" }, { name: "Other" }]),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: () => {} }));

import { ContactLobby } from "./contact-lobby";

const NOW = Math.floor(Date.now() / 1000);
const empty: ContactsView = { requests: [], contacts: [], blocked: [] };
const one: ContactsView = {
    ...empty,
    requests: [
        {
            id: 7,
            instance_key: "key-a",
            fingerprint: "aaaaaaaaaa",
            name: "Dana",
            intro: "<img src=x onerror=alert(1)> May I write?",
            invited: false,
            received_at: NOW - 60,
            from_sender: 1,
            name_in_use: true,
        },
    ],
};

beforeEach(() => {
    view.mockResolvedValue(one);
    accept.mockResolvedValue(empty);
    ignore.mockResolvedValue(empty);
    block.mockResolvedValue(empty);
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("ContactLobby", () => {
    it("shows a request's words as text, in a section agents can neither read nor capture", async () => {
        const { container } = render(() => <ContactLobby />);
        await screen.findByText("Dana");
        expect(container.querySelector("img")).toBeNull();
        expect(screen.getByText("<img src=x onerror=alert(1)> May I write?")).toBeTruthy();
        const section = container.querySelector("#setting-devices\\.lobby")!;
        expect(section.hasAttribute("data-operator-only")).toBe(true);
        expect(section.hasAttribute("data-agent-hidden")).toBe(true);
        expect(section.matches(PRIVATE_SELECTOR), "blacked out in a window picture").toBe(true);
    });

    it("makes no link of an address, closes up blank lines and keeps the key beside the name", async () => {
        view.mockResolvedValue({ ...one, requests: [{ ...one.requests[0], intro: `see https://example.com${"\n".repeat(400)}and www.example.com` }] });
        const { container } = render(() => <ContactLobby />);
        await screen.findByText("Dana");
        await waitFor(() => expect(container.querySelector("blockquote")!.textContent).toBe("see https://example.com\n\nand www.example.com"));
        expect(container.querySelector("a")).toBeNull();
        expect(screen.getByText("Dana").closest(".setting-pin-name")!.textContent).toContain("aaaaaaaaaa");
    });

    it("shows the taken name as a warning, not as another grey line", async () => {
        view.mockResolvedValue({ ...one, requests: [{ ...one.requests[0], name_in_use: true }] });
        const { container } = render(() => <ContactLobby />);
        await screen.findByText("Dana");
        expect(container.querySelector(".setting-lobby-warning")!.getAttribute("role")).toBe("status");
    });

    it("accepts only with an agent the person chose", async () => {
        render(() => <ContactLobby />);
        fireEvent.click(await screen.findByRole("button", { name: "Accept" }));
        await screen.findByRole("option", { name: "Front" });
        const confirm = () => screen.getAllByRole("button", { name: "Accept" }).at(-1)!;
        const name = screen.getByLabelText("Name");
        const agent = screen.getByLabelText("Agent they may reach");
        fireEvent.click(confirm());
        // The error sits on the field that is missing, and on no other.
        await screen.findByText("Choose an agent.");
        expect(agent.getAttribute("aria-invalid")).toBe("true");
        expect(name.getAttribute("aria-invalid")).not.toBe("true");
        expect(accept).not.toHaveBeenCalled();
        fireEvent.input(name, { target: { value: " " } });
        await screen.findByText("Give a name.");
        expect(name.getAttribute("aria-invalid")).toBe("true");
        fireEvent.input(name, { target: { value: "Dana" } });
        fireEvent.change(agent, { target: { value: "Front" } });
        expect(screen.queryByText("Choose an agent.")).toBeNull();
        fireEvent.click(confirm());
        await waitFor(() => expect(accept).toHaveBeenCalledTimes(1));
        expect(accept.mock.calls[0][1]).toEqual({ request_id: 7, name: "Dana", agents: ["Front"], ceiling: "coord", days: 365 });
    });

    it("asks before blocking, and ignores without asking", async () => {
        render(() => <ContactLobby />);
        fireEvent.click(await screen.findByRole("button", { name: "Block" }));
        expect(block).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        fireEvent.click(await screen.findByRole("button", { name: "Ignore" }));
        await waitFor(() => expect(ignore).toHaveBeenCalledWith({}, { request_id: 7 }));
        expect(block).not.toHaveBeenCalled();
    });
});
