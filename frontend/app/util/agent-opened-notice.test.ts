// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/notification/usenotification", () => ({ setNotificationAction: vi.fn() }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}) }));
vi.mock("@/app/store/global", () => ({ pushNotification: vi.fn() }));
vi.mock("@/app/util/reveal-block", () => ({ loadObject: vi.fn(), revealBlock: vi.fn() }));

import { withToastLifetime } from "@/app/notification/toast-live";
import { handleAgentOpened, isOnScreen, type AgentOpenedDeps } from "./agent-opened-notice";

const event = { block_id: "b1", tab_id: "t-agent", view: "settings" };

function fakes(over: Partial<AgentOpenedDeps> = {}) {
    const pushed: NotificationType[] = [];
    const actions = new Map<string, () => void>();
    const shown: string[][] = [];
    const deps: AgentOpenedDeps = {
        focused: () => true,
        isShowing: async () => false,
        nameOf: async () => undefined,
        show: (b, t) => void shown.push([b, t]),
        push: (n) => void pushed.push(n),
        onAction: (k, fn) => void actions.set(k, fn),
        ...over,
    };
    return { deps, pushed, actions, shown };
}

describe("handleAgentOpened", () => {
    it("puts a quiet notice with a Show button in the window the person is in", async () => {
        const { deps, pushed, actions, shown } = fakes();
        expect(await handleAgentOpened({ ...event, title: "Vault" }, deps)).toBe(true);
        expect(pushed).toHaveLength(1);
        expect(pushed[0]).toMatchObject({ id: "agent-opened:b1", title: "Vault opened", type: "info" });
        expect(pushed[0].persistent).toBeFalsy();
        // It goes away by itself, button and all.
        expect(withToastLifetime(pushed[0], Date.now()).expiration).toBeGreaterThan(Date.now());
        expect(pushed[0].actions?.map((a) => a.label)).toEqual(["Show"]);
        actions.get("agent-opened:b1:show")!();
        expect(shown).toEqual([["b1", "t-agent"]]);
    });

    it("says nothing in a window the person is not in, or when the pane is on screen (a hidden stacked or covered pane is not)", async () => {
        const away = fakes({ focused: () => false });
        expect(await handleAgentOpened(event, away.deps)).toBe(false);
        const here = fakes({ isShowing: async () => true });
        expect(await handleAgentOpened(event, here.deps)).toBe(false);
        expect(await handleAgentOpened(undefined, here.deps)).toBe(false);
        expect([...away.pushed, ...here.pushed]).toEqual([]);
    });

    it("says it when the new pane held the focus for a moment as the event came", async () => {
        let back = false;
        const { deps, pushed } = fakes({
            focused: () => back,
            isShowing: async () => {
                back = true;
                return false;
            },
        });
        expect(await handleAgentOpened(event, deps)).toBe(true);
        expect(pushed).toHaveLength(1);
    });

    it("says nothing in a window the person left while the pane was drawing", async () => {
        let here = true;
        const { deps, pushed } = fakes({
            focused: () => here,
            isShowing: async () => {
                here = false;
                return false;
            },
        });
        expect(await handleAgentOpened(event, deps)).toBe(false);
        expect(pushed).toEqual([]);
    });

    it("names the pane by the agent's title, else its own name, else its view", async () => {
        const named = fakes({ nameOf: async () => "Parlo" });
        await handleAgentOpened({ ...event, view: "agent" }, named.deps);
        expect(named.pushed[0].title).toBe("Parlo opened");
        const plain = fakes();
        await handleAgentOpened({ ...event, title: "  " }, plain.deps);
        expect(plain.pushed[0].title).toBe("Settings opened");
    });
});

describe("isOnScreen", () => {
    // jsdom lays nothing out and has no checkVisibility: give the pane a box, and answer from the styles above it.
    function paneUnder(tabStyle: string): boolean {
        document.body.innerHTML = `<div style="${tabStyle}"><div data-blockid="b1"></div></div>`;
        const el = document.querySelector<HTMLElement>("[data-blockid]")!;
        el.getClientRects = () => [{}] as unknown as DOMRectList;
        Object.defineProperty(el, "offsetParent", { get: () => document.body });
        el.checkVisibility = (o?: CheckVisibilityOptions) => {
            for (let n: HTMLElement | null = el; n; n = n.parentElement) {
                if (o?.checkVisibilityCSS && n.style.visibility === "hidden") return false;
                if (o?.checkOpacity && n.style.opacity === "0") return false;
            }
            return true;
        };
        return isOnScreen("b1");
    }

    it("does not count a pane in a background tab, which stays laid out without being painted", () => {
        expect(paneUnder("")).toBe(true);
        expect(paneUnder("opacity: 0")).toBe(false);
        expect(paneUnder("visibility: hidden")).toBe(false);
    });
});
