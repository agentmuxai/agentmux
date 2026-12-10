// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The SSH question in the pane that asked (or, naming none, in the app's card): only in that place, operator-only, answered through the host, a secret sent
// only with OK, and gone when the host says it is over.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const listeners = new Map<string, (payload: unknown) => void>();
const decideSsh = vi.fn<(id: string, approve: boolean, text: string, checkbox: boolean) => Promise<void>>();
const pendingSsh = vi.fn<() => Promise<unknown>>();
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        listen: (name: string, cb: (payload: unknown) => void) => {
            listeners.set(name, cb);
            return Promise.resolve(() => listeners.delete(name));
        },
        approvals: { decideSsh, pendingSsh },
    }),
}));

import { __resetSshApprovals, AppSshApprovals, SshApprovalPanels } from "./ssh-approvals";

const consent = {
    approval_id: "a1",
    block_id: "pane-1",
    kind: "consent",
    title: "Agent access to area54",
    message: "korp wants to run this on area54:\n\nuptime",
    checkbox: "Always allow korp on area54",
    ok_label: "Allow",
    cancel_label: "Deny",
};
const secret = { approval_id: "a2", block_id: "pane-1", kind: "secret", title: "SSH: area54", message: "Password:", checkbox: "", ok_label: "OK", cancel_label: "Cancel" };

const panels = () => document.querySelectorAll(".ssh-approval-panel");
const ask = (payload: object) => listeners.get("ssh-approval-ask")?.(payload);
const show = (blockId = "pane-1") => render(() => <SshApprovalPanels blockId={blockId} />);

describe("SSH approvals in the pane", () => {
    beforeEach(() => {
        decideSsh.mockReset().mockResolvedValue(undefined);
        pendingSsh.mockReset().mockResolvedValue([]);
        listeners.clear();
        __resetSshApprovals();
    });
    afterEach(cleanup);

    it("shows a question in the pane that asked and in no other, marked for the person only", () => {
        const mine = show("pane-1");
        const other = show("pane-2");
        ask(consent);
        expect(mine.container.querySelectorAll(".ssh-approval-panel")).toHaveLength(1);
        expect(other.container.querySelectorAll(".ssh-approval-panel")).toHaveLength(0);
        expect(document.querySelector(".ssh-approvals")?.hasAttribute("data-operator-only")).toBe(true);
        expect(document.querySelector(".ssh-approvals")?.getAttribute("data-agent-hidden")).toBe("ssh-approval");
        expect(document.querySelector(".modal")).toBeNull();
    });

    it("draws a question that was already waiting when the window loaded", async () => {
        pendingSsh.mockResolvedValue([consent]);
        show();
        await waitFor(() => expect(panels()).toHaveLength(1));
    });

    it("answers Allow and Deny through the host", async () => {
        show();
        ask(consent);
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(decideSsh).toHaveBeenCalledWith("a1", true, "", false));
        await waitFor(() => expect(panels()).toHaveLength(0));
        ask({ ...consent, approval_id: "a3" });
        fireEvent.click(screen.getByRole("button", { name: "Deny" }));
        await waitFor(() => expect(decideSsh).toHaveBeenCalledWith("a3", false, "", false));
    });

    it("sends a typed secret with Enter, and not with Cancel", async () => {
        show();
        ask(secret);
        const box = document.querySelector<HTMLInputElement>('input[type="password"]')!;
        fireEvent.input(box, { target: { value: "hunter2" } });
        fireEvent.keyDown(box, { key: "Enter" });
        await waitFor(() => expect(decideSsh).toHaveBeenCalledWith("a2", true, "hunter2", false));
        await waitFor(() => expect(panels()).toHaveLength(0));
        ask({ ...secret, approval_id: "a4" });
        fireEvent.input(document.querySelector<HTMLInputElement>('input[type="password"]')!, { target: { value: "hunter2" } });
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(decideSsh).toHaveBeenCalledWith("a4", false, "", false));
    });

    it("puts the caret in the secret's box, and leaves it in a line being typed", async () => {
        show();
        ask(secret);
        await waitFor(() => expect(document.activeElement).toBe(document.querySelector('input[type="password"]')));
        cleanup();
        __resetSshApprovals();
        const composer = document.body.appendChild(document.createElement("textarea"));
        composer.focus();
        show();
        ask({ ...secret, approval_id: "a5" });
        await waitFor(() => expect(panels()).toHaveLength(1));
        await Promise.resolve();
        await waitFor(() => expect(document.activeElement).toBe(composer));
        composer.remove();
    });

    it("takes the question down when the host says it is over", () => {
        show();
        ask(consent);
        listeners.get("ssh-approval-clear")?.({ approval_id: "a1" });
        expect(panels()).toHaveLength(0);
        expect(decideSsh).not.toHaveBeenCalled();
    });

    it("draws a question that names no pane as the app's card, and in no pane", async () => {
        const pane = show("pane-1");
        const app = render(() => <AppSshApprovals />);
        expect(app.container.querySelector(".ssh-approvals-dock")).toBeNull();
        ask({ ...consent, approval_id: "a6", block_id: "" });
        expect(pane.container.querySelectorAll(".ssh-approval-panel")).toHaveLength(0);
        const card = app.container.querySelector(".ssh-approvals--app")!;
        expect(card.querySelectorAll(".ssh-approval-panel")).toHaveLength(1);
        expect(card.hasAttribute("data-operator-only")).toBe(true);
        expect(card.getAttribute("data-agent-hidden")).toBe("ssh-approval");
        expect(card.hasAttribute("data-pane-overlay")).toBe(true);
        fireEvent.click(screen.getByRole("button", { name: "Deny" }));
        await waitFor(() => expect(decideSsh).toHaveBeenCalledWith("a6", false, "", false));
        await waitFor(() => expect(app.container.querySelector(".ssh-approvals-dock")).toBeNull());
    });

    it("keeps a pane's question out of the app's card", () => {
        const app = render(() => <AppSshApprovals />);
        ask(consent);
        expect(app.container.querySelector(".ssh-approvals-dock")).toBeNull();
    });
});
