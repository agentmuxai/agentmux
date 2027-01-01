// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The remote pane's composer (RemoteComposer.tsx): watching with a Drive button, driving with a text box, and a
// message the host did not take left in the box with the reason under it.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { RemoteComposer } from "./RemoteComposer";
import { createRemoteDrive } from "./remote-pane-drive";
import { createSignal } from "solid-js";

afterEach(() => cleanup());

function mount(opts: { grant?: string; live?: boolean; answers?: string[] } = {}) {
    const sent: string[] = [];
    const answers = [...(opts.answers ?? [])];
    const drive = createRemoteDrive(
        { computer: "c1", agent: "Posa" },
        {
            send: async (_t, message) => {
                sent.push(message);
                const refusal = answers.shift();
                if (refusal) throw new Error(refusal);
                return { status: "delivered" };
            },
        },
    );
    drive.learn(opts.grant ?? "allowed");
    const [ended, setEnded] = createSignal(false);
    const [held, setHeld] = createSignal<string | undefined>(undefined);
    const view = render(() => <RemoteComposer drive={drive} host={() => "Atrium"} agent={() => "Posa"} live={() => opts.live ?? true} ended={ended} held={held} />);
    return { ...view, drive, sent, end: () => setEnded(true), hold: setHeld };
}

describe("RemoteComposer", () => {
    it("while the other computer holds the view, says that and not that Can drive is off, and keeps unsent text", () => {
        const view = mount();
        view.drive.start();
        fireEvent.input(screen.getByRole("textbox"), { target: { value: "half a thought" } });
        view.drive.learn("off");
        view.hold("Atrium is not letting this computer watch it now.");
        expect(view.container.textContent).toContain("Atrium is not letting this computer watch it now.");
        expect(view.container.textContent).not.toContain("has not let this computer drive");
        expect(screen.queryByRole("button", { name: "Drive" })).toBeNull();
        expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("half a thought");
        view.drive.learn("allowed");
        view.hold(undefined);
        expect(screen.getByRole("button", { name: "Drive" })).toBeTruthy();
    });

    it("opens watching: a Drive button and no text box", () => {
        mount();
        expect(screen.getByRole("button", { name: "Drive" })).toBeTruthy();
        expect(screen.queryByRole("textbox")).toBeNull();
    });

    it("does not offer to drive when the host has not allowed it, and says why", () => {
        const { container } = mount({ grant: "off" });
        expect((screen.getByRole("button", { name: "Drive" }) as HTMLButtonElement).disabled).toBe(true);
        expect(container.textContent).toContain("Atrium has not let this computer drive");
    });

    it("drives on a click, sends on Enter, clears the box, and goes back to watching in one click", async () => {
        const { sent } = mount();
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        const box = screen.getByRole("textbox") as HTMLTextAreaElement;
        fireEvent.input(box, { target: { value: "run the tests" } });
        fireEvent.keyDown(box, { key: "Enter" });
        await waitFor(() => expect(sent).toEqual(["run the tests"]));
        await waitFor(() => expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(""));
        fireEvent.click(screen.getByRole("button", { name: "Stop driving" }));
        expect(screen.queryByRole("textbox")).toBeNull();
    });

    it("keeps Shift+Enter as a new line", () => {
        const { sent } = mount();
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        const box = screen.getByRole("textbox");
        fireEvent.input(box, { target: { value: "a" } });
        fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
        expect(sent).toEqual([]);
    });

    it("leaves a message the host did not take in the box, with the reason under it", async () => {
        const { sent } = mount({ answers: ["Atrium has no such agent any more."] });
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        const box = screen.getByRole("textbox") as HTMLTextAreaElement;
        fireEvent.input(box, { target: { value: "hello" } });
        fireEvent.click(screen.getByRole("button", { name: "Send" }));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Atrium has no such agent any more."));
        expect(sent).toEqual(["hello"]);
        expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("hello");
    });

    it("keeps what was typed when the other computer unticks Drive, and has it in the box again when it ticks it", () => {
        const { drive } = mount();
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        fireEvent.input(screen.getByRole("textbox"), { target: { value: "half a thought" } });

        drive.learn("off");
        expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Stop driving" })).toBeNull();
        const kept = screen.getByRole("textbox") as HTMLTextAreaElement;
        expect([kept.value, kept.readOnly]).toEqual(["half a thought", true]);

        drive.learn("allowed");
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        const box = screen.getByRole("textbox") as HTMLTextAreaElement;
        expect([box.value, box.readOnly]).toEqual(["half a thought", false]);
    });

    it("has no driving foot once the view has ended, and leaves unsent text to be copied", () => {
        const { end, container } = mount();
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        fireEvent.input(screen.getByRole("textbox"), { target: { value: "not sent yet" } });

        end();
        expect(screen.queryByRole("button")).toBeNull();
        expect(container.textContent).not.toContain("Driving");
        const kept = screen.getByRole("textbox") as HTMLTextAreaElement;
        expect([kept.value, kept.readOnly]).toEqual(["not sent yet", true]);
    });

    it("shows nothing to drive in a view that ended while only watching", () => {
        const { end, container } = mount();
        end();
        expect(screen.queryByRole("button")).toBeNull();
        expect(screen.queryByRole("textbox")).toBeNull();
        expect(container.textContent).toBe("");
    });

    it("does not send while the feed is not live, by the button or by Enter", () => {
        const { sent } = mount({ live: false });
        fireEvent.click(screen.getByRole("button", { name: "Drive" }));
        const box = screen.getByRole("textbox");
        fireEvent.input(box, { target: { value: "hello" } });
        expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.keyDown(box, { key: "Enter" });
        expect(sent).toEqual([]);
    });
});
