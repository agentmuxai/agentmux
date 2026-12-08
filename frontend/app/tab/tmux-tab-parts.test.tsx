// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { TmuxChip, TmuxLinkBanner, tmuxLinkDown, tmuxSessionOf } from "./tmux-tab-parts";

afterEach(cleanup);

describe("what marks a tab mirrored from tmux", () => {
    it("reads the session and the link from the tab's meta", () => {
        expect(tmuxSessionOf({ "tmux:session": "work" })).toBe("work");
        expect(tmuxSessionOf({})).toBe("");
        expect(tmuxSessionOf(undefined)).toBe("");
        expect(tmuxLinkDown({ "tmux:link": "down" })).toBe(true);
        expect(tmuxLinkDown({ "tmux:link": "up" })).toBe(false);
    });

    it("draws a chip, with the session in its hover, only for a mirrored tab", () => {
        const plain = render(() => <TmuxChip meta={{ "tab:color": "#fff" }} />);
        expect(plain.container.querySelector(".tab-tmux")).toBeNull();
        cleanup();
        const mirrored = render(() => <TmuxChip meta={{ "tmux:session": "work", "tmux:link": "up" }} />);
        const chip = mirrored.container.querySelector(".tab-tmux");
        expect(chip?.textContent).toBe("tmux");
        expect(chip?.getAttribute("data-hover-tip")).toBe("Mirrored from the tmux session work");
        expect(chip?.classList.contains("tab-tmux-down")).toBe(false);
    });

    it("marks the chip and says so over the panes while the link is down", () => {
        const meta = { "tmux:session": "work", "tmux:link": "down" };
        const chip = render(() => <TmuxChip meta={meta} />);
        expect(chip.container.querySelector(".tab-tmux-down")?.getAttribute("data-hover-tip")).toContain("the link to tmux is down");
        cleanup();
        const banner = render(() => <TmuxLinkBanner meta={meta} />);
        expect(banner.container.querySelector(".tmux-link-banner")?.textContent).toContain("The link to the tmux session work is down");
        cleanup();
        const up = render(() => <TmuxLinkBanner meta={{ "tmux:session": "work", "tmux:link": "up" }} />);
        expect(up.container.querySelector(".tmux-link-banner")).toBeNull();
    });
});
