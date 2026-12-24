// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The header strip of an agent-driven browser pane: the red Auto-approve button
 * next to Take over, its confirmation, and the red strip while it lasts
 * (docs/specs/SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §3); the Log and Pause
 * (PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md §5).
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const all = vi.hoisted(() => ({ paused: false, by: null as string | null, resume: vi.fn(async () => {}) }));
vi.mock("@/app/store/browser-pause-all", () => ({
    browserPauseAll: () => ({ paused: all.paused, since_ms: null, by: all.by }),
    pausedLabel: (p: { by: string | null }) => `Agent browsing paused by ${p.by ?? "you"}`,
    setAgentBrowsingPaused: all.resume,
}));

import type { BrowserViewModel } from "./browser-model";
import { ActionLogStrip, DrivenByStrip } from "./driven-by-strip";

afterEach(() => {
    cleanup();
    all.paused = false;
    all.by = null;
    all.resume.mockClear();
});

function fakeModel(over: Partial<Record<string, unknown>> = {}) {
    const [bypass, setBypassMeta] = createSignal<BrowserBypass | undefined>(undefined);
    const [ended, setEnded] = createSignal<string | undefined>(undefined);
    const setBypass = vi.fn(async () => {});
    const [actions, setActions] = createSignal<BrowserActions>({ count: 0, entries: [] });
    const [paused, setPausedMeta] = createSignal(false);
    const setPaused = vi.fn(async () => {});
    const model = {
        actionsAtom: actions,
        pausedAtom: paused,
        setPaused,
        allowedOriginsAtom: () => [] as string[],
        tookControlAtom: () => false,
        bypassAtom: bypass,
        bypassEndedAtom: ended,
        bypassPaused: () => false,
        bypassMinutesLeft: () => 42,
        bypassOriginsPreview: () => ["https://github.com"],
        driverAgentAtom: () => "naki",
        setBypass,
        takeOver: vi.fn(async () => {}),
        ...over,
    } as unknown as BrowserViewModel;
    return { model, setBypass, setBypassMeta, setEnded, setActions, setPausedMeta, setPaused };
}

describe("the strip's icon and message are one unit", () => {
    const scss = readFileSync(resolve(process.cwd(), "frontend/app/view/browser/browser-view.scss"), "utf8");

    it("every strip holds its icon and its message in one `who` group, with the buttons outside it", () => {
        const { model } = fakeModel();
        const strips = [
            render(() => <DrivenByStrip model={model} agent="Naki" />).container,
            render(() => <ActionLogStrip model={model} />).container,
        ];
        for (const strip of strips) {
            const who = strip.querySelector(".browser-driven-by-who")!;
            expect(who, strip.innerHTML).not.toBeNull();
            expect(who.querySelector(":scope > i")).not.toBeNull();
            expect(who.querySelector(":scope > .browser-driven-by-message")).not.toBeNull();
            // The icon is never a direct child of the strip, where it could wrap alone; the buttons are not in the unit.
            expect(strip.querySelector(".browser-driven-by > i")).toBeNull();
            expect(who.querySelector(".browser-driven-by-actions")).toBeNull();
            expect(strip.querySelector(".browser-driven-by > .browser-driven-by-actions")).not.toBeNull();
        }
    });

    it("the unit wraps as one flex item with the text beside its icon, and the buttons are right-aligned on their own line", () => {
        const who = scss.match(/\.browser-driven-by-who \{([^}]*)\}/)![1];
        expect(who).toMatch(/flex:\s*1 1 18em/);
        expect(who).toMatch(/display:\s*flex/);
        // The message inside it takes the rest of the unit; it no longer carries its own 18em basis.
        expect(scss.match(/\.browser-driven-by-message \{([^}]*)\}/)![1]).toMatch(/flex:\s*1 1 auto/);
        const actions = scss.match(/^ {4}\.browser-driven-by-actions \{([^}]*)\}/m)![1];
        expect(actions).toMatch(/justify-content:\s*flex-end/);
        expect(actions).toMatch(/margin-left:\s*auto/);
    });
});

describe("DrivenByStrip", () => {
    it("says when the agent driving the pane took control of it rather than opened it", () => {
        const { model } = fakeModel();
        const { container } = render(() => <DrivenByStrip model={model} agent="Naki" />);
        expect(container.textContent).toContain("Driven by Naki");
        expect(container.textContent).not.toContain("took control");
        cleanup();
        const taken = fakeModel({ tookControlAtom: () => true });
        const again = render(() => <DrivenByStrip model={taken.model} agent="Naki" />);
        expect(again.container.textContent).toContain("Driven by Naki (took control)");
        // One nowrap span, so a narrow pane never breaks "(took control)" across two lines.
        expect(again.container.querySelector(".browser-took-control")?.textContent).toBe("(took control)");
    });

    it("shows the host's worded failure to stop auto-approve once, with no lead-in in front of it", async () => {
        const text = "Couldn't reach AgentMux to stop auto-approve. Nothing was changed. Try again in a moment.";
        const { model, setBypass, setBypassMeta } = fakeModel();
        setBypass.mockRejectedValueOnce(new Error(text));
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
        fireEvent.click(screen.getByText("Stop auto-approve"));
        expect((await screen.findByRole("alert")).textContent).toBe(text);
    });

    it("shows the host's worded failure to pause once, with no lead-in in front of it", async () => {
        const text =
            "AgentMux didn't answer in time when asked to pause the agent, so it isn't certain it was done. Check this pane; if it isn't, try again: repeating it is safe.";
        const { model, setPaused } = fakeModel();
        setPaused.mockRejectedValueOnce(new Error(text));
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        fireEvent.click(screen.getByText("Pause"), { detail: 0 });
        expect((await screen.findByRole("alert")).textContent).toBe(text);
    });

    it("says plainly that it couldn't reach AgentMux, never the system's own words", async () => {
        const raw =
            "read from srv: A connection attempt failed because the connected party did not properly respond after a period of time (os error 10060)";
        const { model, setBypass } = fakeModel();
        setBypass.mockRejectedValue(new Error(raw));
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        fireEvent.click(screen.getByText("Auto-approve"));
        fireEvent.click(screen.getByText("Turn on auto-approve").closest("button")!, { detail: 1 });
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("AgentMux didn't answer in time when asked to turn on auto-approve");
        expect(alert.textContent).toContain("isn't certain it was done");
        expect(alert.textContent).not.toMatch(/os error|srv:|connection attempt/i);
        // Still on the confirmation, so a second click tries again.
        expect(screen.getByRole("dialog", { name: "Turn on auto-approve" })).toBeTruthy();
    });

    it("puts a red Auto-approve button next to Take over", () => {
        const { model } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        const bypass = screen.getByText("Auto-approve").closest("button")!;
        const takeOver = screen.getByText("Take over").closest("button")!;
        expect(bypass.className).toContain("ui-tone-danger");
        expect(bypass.nextElementSibling).toBe(takeOver);
    });

    it("confirms with the sites and a duration, and grants only on a pointer click", () => {
        const { model, setBypass } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        fireEvent.click(screen.getByText("Auto-approve"));
        expect(screen.getByRole("dialog", { name: "Turn on auto-approve" }).textContent).toContain("github.com");
        fireEvent.click(screen.getByText("4 hours"));
        const turnOn = screen.getByText("Turn on auto-approve").closest("button")!;
        // A key press on the focused button (detail 0) doesn't grant it.
        fireEvent.click(turnOn, { detail: 0 });
        expect(setBypass).not.toHaveBeenCalled();
        fireEvent.click(turnOn, { detail: 1 });
        expect(setBypass).toHaveBeenCalledWith(true, 240, { agent: "naki", origins: ["https://github.com"] });
    });

    it("grants what the confirmation showed, and closes it when the page's sites or the driving agent change under it", () => {
        const [preview, setPreview] = createSignal(["https://github.com"]);
        const [driver, setDriver] = createSignal("naki");
        const { model, setBypass } = fakeModel({ bypassOriginsPreview: () => preview(), driverAgentAtom: driver });
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        const dialog = () => screen.queryByRole("dialog", { name: "Turn on auto-approve" });
        fireEvent.click(screen.getByText("Auto-approve"));
        expect(dialog()!.textContent).toContain("github.com");
        // The page goes to another site before the click: the confirmation the person read is gone.
        setPreview(["https://other.example"]);
        expect(dialog()).toBeNull();
        expect(setBypass).not.toHaveBeenCalled();
        // Opened again, it names the new site, and grants that.
        fireEvent.click(screen.getByText("Auto-approve"));
        expect(dialog()!.textContent).toContain("other.example");
        // Another agent takes the pane: it closes again.
        setDriver("lark");
        expect(dialog()).toBeNull();
        fireEvent.click(screen.getByText("Auto-approve"));
        fireEvent.click(screen.getByText("Turn on auto-approve").closest("button")!, { detail: 1 });
        expect(setBypass).toHaveBeenCalledWith(true, 60, { agent: "lark", origins: ["https://other.example"] });
    });

    it("shows a red strip with Stop auto-approve while it lasts", () => {
        const { model, setBypass, setBypassMeta } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
        const strip = screen.getByRole("status");
        expect(strip.className).toContain("browser-driven-by--bypass");
        // The sites are a count in the strip, never a sentence that wraps it.
        expect(strip.textContent).toContain("Auto-approve on: Naki");
        expect(strip.textContent).toContain("1 site");
        expect(strip.textContent).not.toContain("github.com");
        expect(strip.textContent).toContain("42 min left");
        expect(screen.queryByText("Auto-approve")).toBeNull();
        fireEvent.click(screen.getByText("Stop auto-approve"));
        expect(setBypass).toHaveBeenCalledWith(false);
    });

    it("lists every site, one a line, in a popover that opens at once on the chip and stays when clicked", () => {
        const { model, setBypassMeta } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        const origins = ["https://console.cloud.google.com", "https://*.google.com", "https://accounts.google.com", "https://*.gstatic.com", "https://*.googleusercontent.com", "https://accounts.youtube.com"];
        setBypassMeta({ agent: "Naki", origins, minutes: 60, expires_at: Date.now() + 3_600_000 });
        const chip = screen.getByText("6 sites");
        expect(screen.queryByRole("group", { name: /clicks go through/ })).toBeNull();
        // The pointer on the chip: open with no rest first, gone when it leaves.
        fireEvent.pointerEnter(chip);
        const popover = screen.getByRole("group", { name: "Naki's clicks go through without asking on:" });
        const rows = [...popover.querySelectorAll("li")].map((li) => li.textContent);
        expect(rows).toEqual(["console.cloud.google.com", "*.google.com", "accounts.google.com", "*.gstatic.com", "*.googleusercontent.com", "accounts.youtube.com"]);
        fireEvent.pointerLeave(chip);
        expect(screen.queryByRole("group", { name: /clicks go through/ })).toBeNull();
        // Keyboard focus opens it too; a click keeps it open after the focus is gone.
        fireEvent.focus(chip);
        expect(screen.getByRole("group", { name: /clicks go through/ })).toBeTruthy();
        fireEvent.click(chip);
        fireEvent.blur(chip);
        expect(screen.getByRole("group", { name: /clicks go through/ })).toBeTruthy();
        fireEvent.click(chip);
        expect(screen.queryByRole("group", { name: /clicks go through/ })).toBeNull();
    });

    it("closes the sites popover on Esc, an outside press or a second click even while the chip has focus and the pointer", () => {
        const { model, setBypassMeta } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setBypassMeta({ agent: "Naki", origins: ["https://github.com", "https://*.example.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
        const chip = screen.getByText("2 sites");
        const isOpen = () => screen.queryByRole("group", { name: /clicks go through/ }) !== null;
        // A real click: the pointer is on the chip, the click gives it focus, and it pins the list.
        fireEvent.pointerEnter(chip);
        fireEvent.focus(chip);
        fireEvent.click(chip);
        expect(isOpen()).toBe(true);
        // Esc wins over the focus and the pointer still on the chip.
        fireEvent.keyDown(document.body, { key: "Escape" });
        expect(isOpen()).toBe(false);
        // The pointer coming back opens it anew; a click pins it and the next click closes it, pointer and focus still there.
        fireEvent.pointerLeave(chip);
        fireEvent.pointerEnter(chip);
        expect(isOpen()).toBe(true);
        fireEvent.click(chip);
        fireEvent.click(chip);
        expect(isOpen()).toBe(false);
        // An outside press closes it too.
        fireEvent.pointerLeave(chip);
        fireEvent.pointerEnter(chip);
        expect(isOpen()).toBe(true);
        fireEvent.mouseDown(document.body);
        expect(isOpen()).toBe(false);
        // A click on the chip, still focused and under the pointer, opens it again.
        fireEvent.click(chip);
        expect(isOpen()).toBe(true);
    });

    it("says each power beyond clicks as a chip in the strip, not only in a list", () => {
        const { model, setBypassMeta } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000, powers: ["clicks", "terminal_ask", "uploads"] });
        const strip = screen.getByRole("status");
        expect(strip.textContent).toContain("Terminal, asks");
        expect(strip.textContent).toContain("Uploads");
        expect(strip.textContent).not.toContain("Enter and Space");
    });

    describe("in a narrow pane", () => {
        let width: (px: number) => void;
        beforeEach(() => {
            let callback: ResizeObserverCallback = () => {};
            vi.stubGlobal(
                "ResizeObserver",
                class {
                    constructor(cb: ResizeObserverCallback) {
                        callback = cb;
                    }
                    observe() {}
                    disconnect() {}
                },
            );
            width = (px) => callback([{ contentRect: { width: px } } as ResizeObserverEntry], {} as ResizeObserver);
        });
        afterEach(() => vi.unstubAllGlobals());

        it("turns Log, Pause and Take over into icons with their names, and Stop into one word, then back when wide", () => {
            const { model, setBypassMeta } = fakeModel();
            render(() => <DrivenByStrip model={model} agent="Naki" />);
            setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
            const strip = screen.getByRole("status");
            width(900);
            expect(strip.className).not.toContain("browser-driven-by--narrow");
            expect(strip.textContent).toContain("Pause");
            expect(strip.textContent).toContain("Stop auto-approve");
            width(480);
            expect(strip.className).toContain("browser-driven-by--narrow");
            // Icons, but still named for a screen reader and a tooltip; the sites and the time stay.
            expect(strip.textContent).not.toContain("Pause");
            expect(strip.textContent).not.toContain("Take over");
            expect(screen.getByRole("button", { name: "Pause" }).getAttribute("title")).toContain("Hold Naki's actions");
            expect(screen.getByRole("button", { name: "Log (0)" })).toBeTruthy();
            expect(screen.getByRole("button", { name: "Take over" })).toBeTruthy();
            expect(strip.textContent).toContain("1 site");
            expect(strip.textContent).toContain("42 min left");
            // Stop keeps a word, red, and its full name for the tooltip.
            const stop = screen.getByRole("button", { name: "Stop auto-approve" });
            expect(stop.textContent?.trim()).toBe("Stop");
            expect(stop.className).toContain("ui-tone-danger");
            width(900);
            expect(screen.getByText("Stop auto-approve").className).toContain("ui-tone-danger");
        });

        it("folds several powers into one chip when narrow, and lists them all in its tip", () => {
            const { model, setBypassMeta } = fakeModel();
            render(() => <DrivenByStrip model={model} agent="Naki" />);
            setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000, powers: ["clicks", "terminal", "enter_space", "uploads"] });
            const strip = screen.getByRole("status");
            width(900);
            expect(strip.textContent).toContain("Enter and Space");
            width(480);
            expect(strip.textContent).toContain("3 powers");
            // The labels are folded away; each power is still said, in full, in the chip's description.
            expect(strip.textContent).not.toContain("Terminal");
            expect(strip.textContent).not.toContain("Uploads");
            expect(strip.textContent).toContain("It presses Enter and Space, each as the click it is");
            // One power stays as itself.
            setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000, powers: ["clicks", "uploads"] });
            expect(strip.textContent).toContain("Uploads");
            expect(strip.textContent).not.toContain("1 power");
        });

        it("keeps the last look while the strip measures nothing, as in a hidden tab", () => {
            const { model, setBypassMeta } = fakeModel();
            render(() => <DrivenByStrip model={model} agent="Naki" />);
            setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
            width(480);
            width(0);
            expect(screen.getByRole("status").className).toContain("browser-driven-by--narrow");
        });
    });

    it("shows a failed Stop auto-approve in the red strip", async () => {
        const { model, setBypass, setBypassMeta } = fakeModel();
        setBypass.mockRejectedValueOnce(new Error("srv is down"));
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
        fireEvent.click(screen.getByText("Stop auto-approve"));
        expect((await screen.findByRole("alert")).textContent).toBe("Couldn't stop auto-approve: srv is down");
    });

    it("counts the log and opens it in the pane's flow, newest first, never as a popover", () => {
        const { model, setActions } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setActions({
            count: 2,
            entries: [
                { ts: Date.UTC(2026, 9, 17, 9, 0, 0), agent: "Naki", kind: "fill", target: "e4", how: "allowed" },
                {
                    ts: Date.UTC(2026, 9, 17, 9, 0, 5),
                    agent: "Naki",
                    kind: "click",
                    target: '"Delete draft"',
                    how: "auto-approved",
                    url: "https://github.com/example/repo/issues/1?tab=x",
                    detail: "ref e9",
                },
            ],
        });
        const log = screen.getByText("Log (2)").closest("button")!;
        expect(screen.queryByRole("log")).toBeNull();
        fireEvent.click(log);
        const panel = screen.getByRole("log", { name: "What Naki did in this pane" });
        // A sibling of the strip in the pane's flow, not inside a popover.
        expect(panel.parentElement).toBe(screen.getByRole("status").parentElement);
        const rows = panel.querySelectorAll("li");
        expect(rows).toHaveLength(2);
        expect(rows[0].textContent).toContain('"Delete draft" · ref e9');
        expect(rows[0].textContent).toContain("auto-approved");
        expect(rows[0].textContent).toContain("github.com/example/repo/issues/1");
        expect(rows[0].textContent).not.toContain("?tab=x");
        expect(rows[1].textContent).toContain("fill");
        fireEvent.click(screen.getByText("Close"));
        expect(screen.queryByRole("log")).toBeNull();
    });

    it("pauses, says so in the strip, and resumes only on a pointer click", () => {
        const { model, setPaused, setPausedMeta } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        fireEvent.click(screen.getByText("Pause"), { detail: 0 });
        expect(setPaused).toHaveBeenCalledWith(true);
        setPausedMeta(true);
        const strip = screen.getByRole("status");
        expect(strip.className).toContain("browser-driven-by--held");
        expect(strip.textContent).toContain("Paused: Naki's actions here wait until you resume");
        const resume = screen.getByText("Resume").closest("button")!;
        fireEvent.click(resume, { detail: 0 });
        expect(setPaused).toHaveBeenCalledTimes(1);
        fireEvent.click(resume, { detail: 1 });
        expect(setPaused).toHaveBeenLastCalledWith(false);
    });

    it("when everything is paused, says so and Resume turns that off for every pane", () => {
        all.paused = true;
        all.by = "Loap";
        const { model, setPaused, setPausedMeta } = fakeModel();
        setPausedMeta(true);
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        // The tooltip names who paused, not always the person.
        expect(screen.getByText("Resume").closest("button")!.getAttribute("title")).toContain("paused by Loap");
        expect(screen.getByRole("status").textContent).toContain("Paused for every pane: Naki's actions here wait until you resume");
        fireEvent.click(screen.getByText("Resume").closest("button")!, { detail: 1 });
        expect(all.resume).toHaveBeenCalledWith(false);
        expect(setPaused).not.toHaveBeenCalled();
    });

    it("keeps the log reachable after Take over, in a slim strip with only Log", () => {
        const { model, setActions } = fakeModel();
        setActions({
            count: 1,
            entries: [{ ts: Date.UTC(2026, 9, 17, 9, 0, 0), agent: "Naki", kind: "click", target: "e2", how: "allowed" }],
        });
        render(() => <ActionLogStrip model={model} />);
        const strip = screen.getByRole("status");
        expect(strip.textContent).toContain("Naki's actions here");
        expect(screen.queryByText("Take over")).toBeNull();
        expect(screen.queryByText("Pause")).toBeNull();
        expect(screen.queryByText("Auto-approve")).toBeNull();
        fireEvent.click(screen.getByText("Log (1)"));
        const panel = screen.getByRole("log", { name: "What Naki did in this pane" });
        expect(panel.parentElement).toBe(strip.parentElement);
        expect(panel.querySelectorAll("li")).toHaveLength(1);
    });

    it("says why srv ended auto-approve, until the next grant", () => {
        const { model, setBypassMeta, setEnded } = fakeModel();
        render(() => <DrivenByStrip model={model} agent="Naki" />);
        setEnded("no activity for 15 minutes");
        expect(screen.getByRole("status").textContent).toContain("Auto-approve ended: no activity for 15 minutes");
        setBypassMeta({ agent: "Naki", origins: ["https://github.com"], minutes: 60, expires_at: Date.now() + 3_600_000 });
        expect(screen.getByRole("status").textContent).not.toContain("Auto-approve ended");
    });
});
