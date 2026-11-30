// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The link component (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R19 to R22, R26).

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const opened = vi.hoisted(() => [] as { link: string; options: Record<string, unknown> }[]);
const shown = vi.hoisted(() => ({ refusals: [] as [unknown, string][], next: null as null | Record<string, unknown> }));
vi.mock("@/app/deeplinks/open", () => ({
    openDestination: vi.fn(async (link: { canonical: string }, options: Record<string, unknown>) => {
        opened.push({ link: link.canonical, options });
        return shown.next ?? { outcome: "opened", label: "" };
    }),
}));
vi.mock("@/app/deeplinks/refusal-notice", () => ({ showRefusal: (out: unknown, label: string) => void shown.refusals.push([out, label]) }));

import { NotificationItem } from "@/app/notification/notificationitem";
import { PlaceLink, PlaceText } from "./PlaceLink";

beforeEach(() => {
    opened.length = 0;
    shown.refusals.length = 0;
    shown.next = null;
});
afterEach(cleanup);

describe("PlaceLink", () => {
    it("is a real link, reachable by keyboard, with the hand pointer's class and the place's label as its description", () => {
        render(() => <PlaceLink to="settings/recording#recording.engine" text="the engine setting" />);
        const a = screen.getByRole("link", { name: "the engine setting" });
        expect(a.tagName).toBe("A");
        expect(a.getAttribute("href")).toBe("agentmux://settings/recording#recording.engine");
        expect(a.classList.contains("place-link")).toBe(true);
        expect(a.getAttribute("aria-description")).toBe("Settings › Recording");
        expect(a.getAttribute("data-hover-tip")).toBe("Settings › Recording");
        expect(a.getAttribute("style")).toBeNull();
    });

    it("shows the registry's label when it is given no words", () => {
        render(() => <PlaceLink to="agentmux://settings/recording" />);
        expect(screen.getByRole("link").textContent).toBe("Settings › Recording");
    });

    it("opens through the resolver as the person's click; Ctrl or Cmd floats it, the middle button opens a new pane (R22)", () => {
        let parentClicks = 0;
        render(() => (
            <div onClick={() => parentClicks++}>
                <PlaceLink to="settings/recording" />
            </div>
        ));
        const a = screen.getByRole("link");
        fireEvent.click(a);
        fireEvent.click(a, { ctrlKey: true });
        fireEvent.click(a, { metaKey: true });
        a.dispatchEvent(new MouseEvent("auxclick", { button: 1, bubbles: true }));
        expect(opened.map((o) => o.options)).toEqual([
            { source: { kind: "person", via: "click" } },
            { source: { kind: "person", via: "click" }, floating: true },
            { source: { kind: "person", via: "click" }, floating: true },
            { source: { kind: "person", via: "click" }, newPane: true },
        ]);
        expect(opened.every((o) => o.link === "agentmux://settings/recording")).toBe(true);
        // A link in a toast or a card is its own click.
        expect(parentClicks).toBe(0);
    });

    it("hands the open's answer to the refusal notice, with the place's label (a refused click says why)", async () => {
        const refusal = { outcome: "refused", label: "Kanban › Task", reason: { code: "on_another_computer", text: "That place is on laptop." } };
        shown.next = refusal;
        render(() => <PlaceLink to="agentmux://kanban/task/12" text="the task" />);
        const a = screen.getByRole("link", { name: "the task" });
        fireEvent.click(a);
        await vi.waitFor(() => expect(shown.refusals).toEqual([[refusal, a.getAttribute("aria-description")]]));
    });

    it("in an agent's words that name the place otherwise, shows the real place beside them (R20)", () => {
        render(() => <PlaceLink to="vault" text="the docs" form="agent" />);
        expect(screen.getByRole("link").textContent).toBe("the docs");
        expect(screen.getByTestId("place-link-real").textContent).toBe(" (Vault)");
    });

    it("shows nothing extra when an agent's words are the place's label, or the app drew the link", () => {
        render(() => (
            <>
                <PlaceLink to="vault" text="vault" form="agent" />
                <PlaceLink to="vault" text="the docs" />
            </>
        ));
        expect(screen.queryByTestId("place-link-real")).toBeNull();
    });

    it("draws a link that isn't a place as its words only", () => {
        render(() => <PlaceLink to="nowhere/at/all" text="somewhere" />);
        expect(screen.queryByRole("link")).toBeNull();
        expect(screen.getByText("somewhere").tagName).toBe("SPAN");
    });
});

describe("PlaceText and the voice texts (R24, R26)", () => {
    it("draws the voice toast's message with a link to the setting that fixes it", () => {
        render(() => <PlaceText k="voice.notSetUp.message" via="toast" />);
        const a = screen.getByRole("link", { name: "Settings › Recording" });
        expect(a.getAttribute("href")).toBe("agentmux://settings/recording#recording.engine");
        expect(a.parentElement?.textContent).toBe("It needs a transcription engine: choose one in Settings › Recording.");
        fireEvent.click(a);
        expect(opened[0].options).toEqual({ source: { kind: "person", via: "toast" } });
    });

    it("draws a toast's message from its key with the link, and its plain message otherwise", () => {
        const toast = (n: Partial<NotificationType>) => (
            <NotificationItem
                notification={{ id: "t", icon: "bell", title: "Voice", message: "plain words", timestamp: "", ...n }}
                onRemove={() => {}}
                onCopy={() => {}}
                onActionClick={() => {}}
                formatTimestamp={() => ""}
                isBubble={false}
            />
        );
        render(() => toast({ messageKey: "voice.notSetUp.message" }));
        expect(screen.getByRole("link", { name: "Settings › Recording" })).toBeTruthy();
        cleanup();
        render(() => toast({ message: 'agent words <place to="vault"/>' }));
        expect(screen.queryByRole("link")).toBeNull();
        expect(screen.getByText('agent words <place to="vault"/>')).toBeTruthy();
    });
});
