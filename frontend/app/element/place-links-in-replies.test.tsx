// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Place links in what agents and people write (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R16, R20,
// G4, G8): drawn in the agent form in a conversation, never a link in a file's preview, never opened by the generic
// link handlers.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const opened = vi.hoisted(() => [] as string[]);
vi.mock("@/app/deeplinks/open", () => ({
    openDestination: vi.fn(async (link: { canonical: string }) => {
        opened.push(link.canonical);
        return { outcome: "opened", label: "" };
    }),
}));

import { onLinkAuxClick, onLinkClick } from "./link-open";
import { LinkifiedText } from "./linkified-text";
import { Markdown } from "./markdown";
import { PlaceLink } from "./PlaceLink";

const conversation = { author: { kind: "agent" as const, id: "blk", confined: false } };

beforeEach(() => {
    opened.length = 0;
});
afterEach(cleanup);

describe("place links in a conversation", () => {
    it("draws a Markdown place link in the agent form: its words, then the real place when they differ (R20)", async () => {
        render(() => <Markdown text="See [the docs](agentmux://vault) for it." entities={conversation} />);
        const a = await screen.findByRole("link", { name: "the docs" });
        expect(a.classList.contains("place-link")).toBe(true);
        expect(screen.getByTestId("place-link-real").textContent).toBe(" (Vault)");
        fireEvent.click(a);
        expect(opened).toEqual(["agentmux://vault"]);
    });

    it("links a bare place address, leaving the sentence's full stop out, and leaves an address that isn't a place as text", async () => {
        render(() => <LinkifiedText places text="Set it at agentmux://settings/recording. Not agentmux://nowhere/at/all either." />);
        const a = screen.getByRole("link");
        expect(a.getAttribute("href")).toBe("agentmux://settings/recording");
        expect(a.textContent).toBe("agentmux://settings/recording");
        expect(screen.queryByTestId("place-link-real")).not.toBeNull();
        expect(document.body.textContent).toContain("Not agentmux://nowhere/at/all either.");
        expect(screen.getAllByRole("link")).toHaveLength(1);
    });

    it("in shell output, a place address stays text like everything a command prints (G4c)", () => {
        const { container } = render(() => <LinkifiedText text="printed agentmux://vault and https://example.com" />);
        expect(container.querySelector('a[href^="agentmux:"]')).toBeNull();
        expect(container.textContent).toBe("printed agentmux://vault and https://example.com");
        expect(screen.getByRole("link").getAttribute("href")).toBe("https://example.com");
    });

    it("in a file's preview, where nothing is linked beyond web addresses, a place is its words and no link (G4)", async () => {
        const { container } = render(() => <Markdown text="See [the docs](agentmux://vault), agentmux://task/123 and https://example.com" />);
        await screen.findByRole("link", { name: "https://example.com" });
        expect(container.querySelector('a[href^="agentmux:"]')).toBeNull();
        expect(container.textContent).toContain("See the docs, agentmux://task/123 and");
    });

    it("is never opened by the generic link handlers, where a link from a web page also arrives (G4d)", () => {
        const click = new MouseEvent("click", { cancelable: true });
        onLinkClick(click, "agentmux://settings/recording");
        onLinkAuxClick(new MouseEvent("auxclick", { button: 1, cancelable: true }), "agentmux://settings/recording");
        expect(click.defaultPrevented).toBe(true);
        expect(opened).toEqual([]);
    });
});

describe("a link's words (G8)", () => {
    it("drops bidirectional overrides and zero-width characters", () => {
        render(() => <PlaceLink to="vault" text={"Va‮ult​"} form="agent" />);
        expect(screen.getByRole("link").textContent).toBe("Vault");
    });

    it("shows the real address when the words spell another agentmux: address, even with a word joiner in them", () => {
        render(() => (
            <>
                <PlaceLink to="vault" text="agentmux://settings/recording" form="agent" />
                <PlaceLink to="vault" text={"agent⁠mux://settings/recording"} form="agent" />
            </>
        ));
        expect(screen.getAllByRole("link").map((a) => a.textContent)).toEqual(["agentmux://vault", "agentmux://vault"]);
    });

    it("draws a streamed place link again when its words change, so the real place beside them follows (R20)", async () => {
        const [text, setText] = createSignal("[Vault](agentmux://vault)");
        render(() => <Markdown text={text()} streaming entities={conversation} />);
        await screen.findByRole("link", { name: "Vault" });
        expect(screen.queryByTestId("place-link-real")).toBeNull();
        setText("[Settings](agentmux://vault)");
        await screen.findByRole("link", { name: "Settings" });
        expect(screen.getByTestId("place-link-real").textContent).toBe(" (Vault)");
    });
});
