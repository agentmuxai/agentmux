// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AgentRuntime } from "@/types/rpc/AgentRuntime";

vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [] }) }));
const openAt = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/audit/open-audit", () => ({ openAuditAtSound: openAt }));
const reveal = vi.hoisted(() => vi.fn());
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: reveal }));

import { __resetPlayedSounds, noteSound } from "@/app/notification/sound/sound-history";
import { LAST_SOUND_TIP, LastSoundStatus, SOUND_REFRESH_MS } from "./LastSoundStatus";

afterEach(() => {
    cleanup();
    __resetPlayedSounds();
    vi.clearAllMocks();
});

// An agent's id is its UID; the item names it by what the person calls it.
const agent = (name: string, block_id: string): AgentRuntime => ({
    agent_id: `6b6e9e6a-125d-47de-9594-${name}`,
    block_id,
    state: "working",
    desired: "running",
    name,
    provider: "claude",
    icon: "",
    runtime: "host",
});

describe("LastSoundStatus", () => {
    it("shows nothing until a sound plays", () => {
        const { container } = render(() => <LastSoundStatus rows={() => []} />);
        expect(container.querySelector(".status-last-sound")).toBeNull();
    });

    it("says who made the last sound and how long ago, as it plays", async () => {
        render(() => <LastSoundStatus rows={() => [agent("korp", "blk-korp")]} />);
        noteSound({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() });
        await waitFor(() => expect(screen.getByRole("button", { name: /^korp · Bash · \d+s ago\./ })).toBeInTheDocument());
        expect(screen.getByRole("button").getAttribute("data-tip")).toMatch(new RegExp(`^korp · Bash · \\d+s ago\\. ${LAST_SOUND_TIP}$`));
    });

    it("keeps the agent and the time, and only the words between them are cut", async () => {
        render(() => <LastSoundStatus rows={() => [agent("Ghari", "blk-ghari")]} />);
        const tool = 'Execute `Set-Location "C:\\repo"; git diff --stat b19692bb9c origin/main`';
        noteSound({ blockId: "blk-ghari", event: "tool", tool, at: Date.now() });
        const item = await screen.findByRole("button");
        expect(item.querySelector(".status-last-sound-name")?.textContent).toBe("Ghari");
        expect(item.querySelector(".status-last-sound-age")?.textContent).toMatch(/^\d+s ago$/);
        const what = item.querySelector(".status-last-sound-what")?.textContent ?? "";
        expect(what.length).toBeLessThanOrEqual(60);
        // The whole line is in the tooltip, so cutting it in the bar loses nothing.
        expect(item.getAttribute("data-tip")).toContain("git diff --stat b19692bb9c origin/main");
        expect(item.getAttribute("aria-label")).toContain("git diff --stat b19692bb9c origin/main");
        expect(item.getAttribute("aria-label")).toMatch(/^Ghari · Execute .* · \d+s ago\. /);
    });

    it("keeps the harness's description whole in the tooltip, where the item shows the short words", async () => {
        render(() => <LastSoundStatus rows={() => [agent("Tester", "blk-t")]} />);
        const full = "Running the full srv test suite with the new settings and the long filter name";
        noteSound({ blockId: "blk-t", event: "tool", tool: "Running the full srv test suite with th…", full, at: Date.now() });
        const item = await screen.findByRole("button");
        expect(item.querySelector(".status-last-sound-what")?.textContent).toBe("Running the full srv test suite with th…");
        expect(item.getAttribute("data-tip")).toContain(full);
        expect(item.getAttribute("aria-label")).toContain(full);
    });

    it("leaves the agent out when no running agent has the pane", async () => {
        render(() => <LastSoundStatus rows={() => []} />);
        noteSound({ blockId: "blk-gone", event: "agent.turn.complete", at: Date.now() });
        await waitFor(() => expect(screen.getByRole("button").textContent).toMatch(/^Agent turn completed · \d+s ago$/));
    });

    it("has the bar fit again as it comes, since a hidden slot changes no size the bar watches", async () => {
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => (cb(0), 0));
        const bar = document.createElement("div");
        bar.className = "status-bar";
        bar.setAttribute("data-fit", "2");
        document.body.append(bar);
        try {
            render(() => <LastSoundStatus rows={() => []} />, { container: bar });
            expect(bar.getAttribute("data-fit")).toBe("2");
            noteSound({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() });
            await waitFor(() => expect(bar.hasAttribute("data-fit")).toBe(false));
        } finally {
            bar.remove();
            vi.unstubAllGlobals();
        }
    });

    it("does not have the bar fit again for each new sound while one is already shown", async () => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => (cb(0), 0));
        const bar = document.createElement("div");
        bar.className = "status-bar";
        document.body.append(bar);
        try {
            render(() => <LastSoundStatus rows={() => []} />, { container: bar });
            noteSound({ blockId: "blk-a", event: "tool", tool: "Bash", at: Date.now() });
            expect(bar.querySelector(".status-last-sound")?.textContent).toMatch(/Bash/);
            bar.setAttribute("data-fit", "2"); // what a fit would take away
            for (const tool of ["Read", "Edit"]) {
                noteSound({ blockId: "blk-a", event: "tool", tool, at: Date.now() });
                vi.advanceTimersByTime(SOUND_REFRESH_MS);
                expect(bar.querySelector(".status-last-sound")?.textContent).toMatch(new RegExp(tool));
            }
            expect(bar.getAttribute("data-fit")).toBe("2");
        } finally {
            bar.remove();
            vi.unstubAllGlobals();
            vi.useRealTimers();
        }
    });

    it("draws the first sound at once and the sounds after it once a second, however many play", async () => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
        try {
            const { container } = render(() => <LastSoundStatus rows={() => []} />);
            const text = () => container.querySelector(".status-last-sound")?.textContent ?? "";
            noteSound({ blockId: "blk-a", event: "tool", tool: "Bash", at: Date.now() });
            expect(text()).toMatch(/Bash/);
            for (const tool of ["Read", "Edit", "Grep"]) noteSound({ blockId: "blk-a", event: "tool", tool, at: Date.now() });
            expect(text()).toMatch(/Bash/);
            vi.advanceTimersByTime(SOUND_REFRESH_MS - 1);
            expect(text()).toMatch(/Bash/);
            vi.advanceTimersByTime(1);
            expect(text()).toMatch(/Grep/);
        } finally {
            vi.useRealTimers();
        }
    });

    it("stops waiting for the interval when the item goes away", () => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
        try {
            const { unmount } = render(() => <LastSoundStatus rows={() => []} />);
            noteSound({ blockId: "blk-a", event: "tool", tool: "Bash", at: Date.now() });
            noteSound({ blockId: "blk-a", event: "tool", tool: "Read", at: Date.now() });
            expect(vi.getTimerCount()).toBe(1);
            unmount();
            expect(vi.getTimerCount()).toBe(0);
        } finally {
            vi.useRealTimers();
        }
    });

    it("goes away a minute after the sound", async () => {
        const { container } = render(() => <LastSoundStatus rows={() => []} />);
        noteSound({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() - 61_000 });
        await new Promise((r) => setTimeout(r, 0));
        expect(container.querySelector(".status-last-sound")).toBeNull();
    });

    it("opens the Audit at the sound's row on a click, and the agent's pane on a shift-click", async () => {
        render(() => <LastSoundStatus rows={() => [agent("korp", "blk-korp")]} />);
        const sound = { blockId: "blk-korp", event: "tool" as const, tool: "Bash", at: Date.now() };
        noteSound(sound);
        const item = await screen.findByRole("button");
        fireEvent.click(item);
        expect(openAt).toHaveBeenCalledWith(sound);
        expect(reveal).not.toHaveBeenCalled();
        fireEvent.click(item, { shiftKey: true });
        expect(reveal).toHaveBeenCalledWith("blk-korp", { source: "audit" });
        expect(openAt).toHaveBeenCalledTimes(1);
    });
});
