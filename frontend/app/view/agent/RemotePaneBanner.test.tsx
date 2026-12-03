// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Remote banner (RemotePaneBanner.tsx): "Remote · <host>" and a state word, for every state the feed can be in, the
// words a screen reader gets, and nothing that lets a caller hide it.

import { cleanup, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import { RemotePaneBanner, type RemoteConnectionState } from "./RemotePaneBanner";

afterEach(() => cleanup());

function mount(state: RemoteConnectionState, driving = false, message?: string, host = "Area54", agent = "Posa") {
    return render(() => (
        <RemotePaneBanner host={() => host} agent={() => agent} state={() => state} driving={() => driving} message={() => message} />
    ));
}

const visible = (c: HTMLElement) => c.querySelector(".agent-remote-banner-line")!.textContent;

describe("RemotePaneBanner", () => {
    it("reads Remote · <host> and the state word for each state", () => {
        const cases: Array<[RemoteConnectionState, boolean, string]> = [
            ["connecting", false, "connecting…"],
            ["live", false, "watching"],
            ["live", true, "driving"],
            ["reconnecting", false, "reconnecting…"],
            ["ended", false, "ended"],
        ];
        for (const [state, driving, word] of cases) {
            const { container } = mount(state, driving);
            expect(visible(container), `${state}/${driving}`).toBe(`Remote · Area54${word}`);
            cleanup();
        }
    });

    it("tells a screen reader whose agent it is, where it runs and what happens there, once, as a status", () => {
        const { container } = mount("live");
        const status = screen.getByRole("status");
        expect(status.textContent).toContain("Remote pane. This is Posa running on Area54. What you do here happens on that computer. watching.");
        // the visible line is hidden from the reader, so the words are not read twice
        expect(container.querySelector(".agent-remote-banner-line")!.getAttribute("aria-hidden")).toBe("true");
    });

    it("follows the chrome zoom and marks a feed that is down", () => {
        const [state, setState] = createSignal<RemoteConnectionState>("live");
        const { container } = render(() => (
            <RemotePaneBanner host={() => "Area54"} agent={() => "Posa"} state={state} driving={() => false} />
        ));
        const band = container.querySelector(".agent-remote-banner")!;
        expect(band.getAttribute("data-zoom-scope")).toBe("chrome");
        expect(band.classList.contains("agent-remote-banner--down")).toBe(false);
        setState("reconnecting");
        expect(band.classList.contains("agent-remote-banner--down")).toBe(true);
        expect(band.getAttribute("data-remote-state")).toBe("reconnecting");
    });

    it("shows this computer's own words about why a feed ended, and nothing when there are none", () => {
        const { container } = mount("ended", false, "Access ended by Area54");
        expect(container.querySelector(".agent-remote-banner-message")!.textContent).toBe("Access ended by Area54");
        // The reason and what to do are in the accessibility tree, not hidden with the visible title line.
        expect(container.querySelector(".agent-remote-banner-message")!.closest("[aria-hidden=true]")).toBeNull();
        cleanup();
        const none = mount("ended");
        expect(none.container.querySelector(".agent-remote-banner-message")).toBeNull();
    });

    it("keeps the word Remote and the host's name as text, whatever the host is called", () => {
        const { container } = mount("live", false, undefined, "A-very-long-host-name-that-wraps.example.local");
        expect(visible(container)).toContain("Remote · A-very-long-host-name-that-wraps.example.local");
    });
});
