// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The composer's account chip for an account whose sign-in reports no address: "add email", the panel, the hover. */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AgentComposerStrip } from "./AgentComposerStrip";
import { type AddressControl, isTypedAddress } from "./typed-address";

afterEach(cleanup);

const baseProps = { logOpen: false, onToggleLog: () => {}, providerId: "claude", authStatus: "authenticated" as const };

/** A control whose panel opens and closes as the hook's does. */
function control(over: Partial<AddressControl> = {}) {
    const [open, setOpen] = createSignal(false);
    const save = vi.fn<(email: string) => Promise<unknown>>(async () => ({}));
    const value: AddressControl = {
        missing: true,
        value: "",
        get open() {
            return open();
        },
        openPanel: () => setOpen(true),
        close: () => setOpen(false),
        save,
        ...over,
    };
    return { value, save, open };
}

const chip = (c: HTMLElement) => c.querySelector(".agent-composer-strip-auth")!;
const link = (c: HTMLElement) => chip(c).querySelector<HTMLButtonElement>("button");
const panel = (c: HTMLElement) => c.querySelector<HTMLFormElement>("form.agent-composer-strip-address");
const field = (c: HTMLElement) => panel(c)!.querySelector("input")!;
const hover = (c: HTMLElement) => chip(c).getAttribute("data-hover-tip");

describe("the account chip with no address", () => {
    it("says to add one, names the provider, and a click opens the field", () => {
        const a = control();
        const { container } = render(() => <AgentComposerStrip {...baseProps} address={a.value} />);
        expect(chip(container)).toHaveTextContent("Claude account: add email");
        expect(hover(container)).toBe("No address is known for this Claude account. Click to add one.");
        expect(panel(container)).toBeNull();
        fireEvent.click(link(container)!);
        expect(panel(container)).not.toBeNull();
    });

    it("opens the field rather than the account menu, and the panel still reaches the menu", () => {
        const a = control();
        const onSwitchAccount = vi.fn();
        const { container, getByText } = render(() => (
            <AgentComposerStrip
                {...baseProps}
                address={a.value}
                canSwitchAccount={true}
                onSwitchAccount={onSwitchAccount}
            />
        ));
        fireEvent.click(link(container)!);
        expect(onSwitchAccount).not.toHaveBeenCalled();
        fireEvent.click(getByText("Switch account"));
        expect(onSwitchAccount).toHaveBeenCalledTimes(1);
    });

    it("offers none for a sign-in with no account record: there is nowhere to save it", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} />);
        expect(chip(container)).toHaveTextContent("Claude account (email unknown)");
        expect(link(container)).toBeNull();
    });

    it("offers none while signed out, or for a run on something other than the linked account", () => {
        const a = control();
        const out = render(() => <AgentComposerStrip {...baseProps} authStatus="unauthenticated" address={a.value} />);
        expect(chip(out.container)).toHaveTextContent("Not logged in");
        cleanup();
        const run = render(() => (
            <AgentComposerStrip {...baseProps} providerId="agy" runIdentity={{ source: "api_key" }} address={a.value} />
        ));
        expect(chip(run.container)).not.toHaveTextContent("add email");
        expect(link(run.container)).toBeNull();
    });
});

describe("the panel where an address is typed", () => {
    const opened = (over: Partial<AddressControl> = {}) => {
        const a = control(over);
        a.value.openPanel();
        const view = render(() => <AgentComposerStrip {...baseProps} address={a.value} />);
        return { ...a, ...view };
    };

    it("saves what was typed, trimmed, and closes", async () => {
        const p = opened();
        fireEvent.input(field(p.container), { target: { value: "  made@up.example " } });
        fireEvent.submit(panel(p.container)!);
        await waitFor(() => expect(panel(p.container)).toBeNull());
        expect(p.save).toHaveBeenCalledWith("made@up.example");
    });

    it("saves nothing that is not an address, and says so", () => {
        const p = opened();
        fireEvent.input(field(p.container), { target: { value: "not an address" } });
        fireEvent.submit(panel(p.container)!);
        expect(panel(p.container)).toHaveTextContent("Enter an email address.");
        expect(p.save).not.toHaveBeenCalled();
    });

    it("takes a typed address off when saved empty", async () => {
        const p = opened({ missing: false, value: "made@up.example", by: null });
        expect(field(p.container).value).toBe("made@up.example");
        fireEvent.input(field(p.container), { target: { value: "" } });
        fireEvent.submit(panel(p.container)!);
        await waitFor(() => expect(p.save).toHaveBeenCalledWith(""));
    });

    // A save records who added the address: Save on an untouched field must not take it over from an agent.
    it("sends nothing when saved as it was opened", async () => {
        const p = opened({ missing: false, value: "made@up.example", by: "korp" });
        fireEvent.submit(panel(p.container)!);
        await waitFor(() => expect(panel(p.container)).toBeNull());
        expect(p.save).not.toHaveBeenCalled();
    });

    it("keeps an address an agent added while the panel was open", async () => {
        const p = opened();
        const [value, setValue] = createSignal("");
        Object.defineProperty(p.value, "value", { get: value });
        cleanup();
        const view = render(() => <AgentComposerStrip {...baseProps} address={p.value} />);
        setValue("made@up.example");
        fireEvent.submit(panel(view.container)!);
        await waitFor(() => expect(panel(view.container)).toBeNull());
        expect(p.save).not.toHaveBeenCalled();
    });

    it("closes on Escape without saving", () => {
        const p = opened();
        fireEvent.input(field(p.container), { target: { value: "made@up.example" } });
        fireEvent.keyDown(field(p.container), { key: "Escape" });
        expect(panel(p.container)).toBeNull();
        expect(p.save).not.toHaveBeenCalled();
    });

    it("stays open with what the server said when the save is refused", async () => {
        const p = opened();
        p.save.mockRejectedValueOnce(new Error("the provider reports an address"));
        fireEvent.input(field(p.container), { target: { value: "made@up.example" } });
        fireEvent.submit(panel(p.container)!);
        await waitFor(() => expect(panel(p.container)).toHaveTextContent("Not saved: the provider reports an address"));
    });
});

describe("a typed address never looks proven", () => {
    const shown = (by: string | null) => {
        const a = control({ missing: false, value: "made@up.example", by });
        return render(() => <AgentComposerStrip {...baseProps} authEmail="made@up.example" address={a.value} />);
    };

    it("says in the hover that the person added it", () => {
        const { container } = shown(null);
        expect(chip(container)).toHaveTextContent("made@up.example");
        expect(hover(container)).toContain("Address you added. AgentMux did not check it.");
        expect(hover(container)).toContain("Account made@up.example");
        expect(hover(container)).not.toContain("Signed in as");
    });

    it("says which agent added it", () => {
        expect(hover(shown("helper").container)).toContain("Added by helper. AgentMux did not check it.");
    });

    it("does not tell the kind of Google account from a typed address", () => {
        const shownAs = (typed: boolean) => {
            const address = typed ? control({ missing: false, value: "made@gmail.com", by: null }).value : undefined;
            return hover(render(() => <AgentComposerStrip {...baseProps} providerId="agy" authEmail="made@gmail.com" address={address} />).container);
        };
        const reported = shownAs(false);
        cleanup();
        expect(shownAs(true)).not.toContain("personal");
        expect(reported).toContain("personal");
    });

    it("says nothing of the kind for an address the provider reports", () => {
        const { container } = render(() => <AgentComposerStrip {...baseProps} authEmail="made@up.example" />);
        expect(hover(container)).not.toContain("did not check");
    });
});

describe("the hover's words besides the address", () => {
    const hovered = (props: Partial<Parameters<typeof AgentComposerStrip>[0]>) =>
        hover(render(() => <AgentComposerStrip {...baseProps} {...props} />).container);

    it("names the user of a login that reports no address, with a typed address and without", () => {
        expect(hovered({ providerId: "copilot", address: control().value, userName: "octo" })).toContain("User name: octo.");
        cleanup();
        const typed = control({ missing: false, value: "made@up.example", by: null }).value;
        expect(hovered({ providerId: "copilot", authEmail: "made@up.example", address: typed, userName: "octo" })).toContain("User name: octo.");
    });

    it("says what a click does while a switch is being prepared, not that it adds an address", () => {
        const text = hovered({ address: control().value, pendingAccountLabel: "b@up.example", prepCountdown: "switching · 9s" });
        expect(text).toContain("b@up.example");
        expect(text).not.toContain("Click to add one");
    });
});

describe("isTypedAddress", () => {
    it("takes one @ with something on both sides, no spaces, at most an address's length", () => {
        expect(isTypedAddress("a@b")).toBe(true);
        for (const bad of ["", "a", "@b", "a@", "a@b@c", "a b@c", `${"a".repeat(250)}@b.example`]) {
            expect(isTypedAddress(bad), bad).toBe(false);
        }
    });
});
