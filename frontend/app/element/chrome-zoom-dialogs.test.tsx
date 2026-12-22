// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Task #23943, part 3: the toast stack and the dialogs (window, tab and pane scope) follow chrome zoom, as the
 * operator decided. Neither is anchored to anything, so neither uses `AnchoredPopover`; both use its shape: a shell
 * left unzoomed (placed, or centred, in real pixels) around a body that carries `zoom: var(--zoomfactor)`.
 * jsdom loads no stylesheet, so the rules are read from the source.
 */

import { setChromeZoomSignal } from "@/app/store/chrome-zoom";
import { setNotifications } from "@/app/store/flash-notifications";
import { cleanup, render } from "@solidjs/testing-library";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NotificationBubbles } from "../notification/notificationbubbles";

/** The declarations of the first rule whose selector is exactly `selector`. */
function ruleOf(file: string, selector: string): string {
    const src = readFileSync(join(__dirname, file), "utf8");
    const at = src.indexOf(`${selector} {`);
    expect(at, `${selector} in ${file}`).toBeGreaterThanOrEqual(0);
    return src.slice(at, src.indexOf("\n}", at));
}

describe("dialogs and chrome zoom", () => {
    it("scales the dialog panel, not the overlay around it", () => {
        expect(ruleOf("modal.scss", ".modal-panel")).toContain("zoom: var(--zoomfactor)");
        expect(ruleOf("modal.scss", ".modal-root")).not.toContain("zoom:");
        expect(ruleOf("modal.scss", ".modal-backdrop")).not.toContain("zoom:");
    });

    it("divides a viewport length by the zoom, so a scaled panel still fits the window", () => {
        expect(ruleOf("modal.scss", ".modal-panel")).toMatch(/max-height: calc\(\(100vh - .*\) \/ var\(--zoomfactor\)\)/);
        const palette = ruleOf("../modals/command-palette.scss", ".modal-panel.command-palette-panel");
        expect(palette).toContain("/ var(--zoomfactor)");
        // It hangs from the top edge (6px down, 8px of room each side, all real pixels: the overlay is not zoomed),
        // and keeps 8px of the window each side and 48px of its height, in the panel's own zoomed lengths.
        expect(palette).toMatch(/max-height: calc\(\(100vh - 48px\) \/ var\(--zoomfactor\)\)/);
        expect(palette).toMatch(/max-width: min\(100%, calc\(\(100vw - 16px\) \/ var\(--zoomfactor\)\)\)/);
        expect(readFileSync(join(__dirname, "modal.scss"), "utf8")).toMatch(
            /\[data-placement="dropdown"\] \{[^}]*padding: 6px 8px 0/
        );
        expect(readFileSync(join(__dirname, "modal.scss"), "utf8")).toMatch(/\[data-placement="top"\] \{[^}]*padding-top: 15vh/);
        expect(ruleOf("../view/accounts/accounts-gallery.scss", ".modal-panel.accounts-chooser")).toContain("/ var(--zoomfactor)");
    });
});

describe("tab and pane dialogs and chrome zoom", () => {
    const scss = readFileSync(join(__dirname, "modal.scss"), "utf8");

    // The root is not zoomed and the panel is: `%` in the panel's cap is the root's real room (it reads as room / zoom in
    // the panel's own lengths), and a px length in it is scaled by the zoom. Measured on a 765px pane at 150%: the cap came out
    // 645px, the room less 120, because the flat 48px was scaled (72px) and not the 24px each side it stands for.
    const capOf = (zoom: number, room: number, source: string): number => {
        // The stylesheet writes the 48px as `#{2 * 24px}`, twice the root's padding.
        const m = /max-height: calc\(100% - (\d+)px \/ var\(--zoomfactor\)\)/.exec(source.replace("#{2 * 24px}", "48px"));
        expect(m, "the cap is the room less a length divided by the zoom").not.toBeNull();
        return zoom * (room / zoom - Number(m![1]) / zoom);
    };

    it("leaves the same 24px each side of the pane at 100%, 150% and 200%", () => {
        const rule = ruleOf("modal.scss", '.modal-root[data-scope="tab"] .modal-panel,\n.modal-root[data-scope="pane"] .modal-panel');
        for (const zoom of [1, 1.5, 2]) expect(capOf(zoom, 717, rule)).toBeCloseTo(717 - 48, 6);
        expect(rule).not.toMatch(/max-height: calc\(100% - (48px|#\{2 \* 24px\})\)/);
    });

    it("subtracts the compact padding in the panel's lengths too", () => {
        const at = scss.indexOf("Recompute max-height for the smaller compact root padding");
        expect(at).toBeGreaterThan(0);
        const rule = scss.slice(scss.indexOf(".modal-panel {", at), scss.indexOf("}", scss.indexOf(".modal-panel {", at)));
        for (const zoom of [1, 1.5, 2]) expect(capOf(zoom, 717, rule)).toBeCloseTo(717 - 2, 6);
    });

    it("keeps a footer in view and scrolls the body between the header and the footer", () => {
        const start = scss.indexOf(".modal-panel:has(> .modal-panel-footer) {");
        expect(start, "the footer rule").toBeGreaterThan(0);
        const block = scss.slice(start, scss.indexOf("\n}\n", start));
        expect(block).toMatch(/display: flex;\s*flex-direction: column;/);
        expect(block).toMatch(/> \.modal-panel-header,\s*> \.modal-panel-footer \{\s*flex: none;/);
        expect(block).toMatch(/> \.modal-panel-body \{\s*flex: 1 1 auto;\s*min-height: 0;\s*overflow: auto;/);
        // The panel is still the scroller for whatever does not shrink, and a panel with no footer is unchanged.
        expect(ruleOf("modal.scss", ".modal-panel")).toContain("overflow: auto");
    });
});

describe("dialog bodies and chrome zoom", () => {
    it("divides a viewport length in a dialog body by the zoom, like the panel's own cap", () => {
        // Inside the zoomed panel 60vh is 60vh times the zoom in real pixels: at 150% the body outgrows the panel.
        const src = readFileSync(join(__dirname, "../view/bundle/components/BundleImportModal.scss"), "utf8");
        expect(src).toContain("max-height: calc(60vh / var(--zoomfactor))");
        expect(src).not.toMatch(/max-height: 60vh/);
    });
});

describe("toasts and chrome zoom", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });
    afterEach(() => {
        cleanup();
        setNotifications([]);
        setChromeZoomSignal(1);
        document.body.innerHTML = "";
        vi.useRealTimers();
    });

    it("keeps the stack's shell unzoomed and scrolls that shell in real pixels", () => {
        const body = ruleOf("../notification/notificationbubbles.scss", ".notification-bubbles-body");
        expect(body).toContain("zoom: var(--zoomfactor)");
        // A max-height on the zoomed body is painted larger than the room it names, and overflow-x: hidden
        // there would make the body its own scrollport, so the stack bar would stick to the body instead of
        // the shell. The cap and both overflows live on the unzoomed shell.
        expect(body).not.toContain("max-height");
        expect(body).not.toContain("overflow");
        const shellRule = ruleOf("../notification/notificationbubbles.scss", ".notification-bubbles");
        expect(shellRule).toContain("overflow-y: auto");
        expect(shellRule).toContain("overflow-x: hidden");
        expect(shellRule).toContain("max-height: max(0px, calc(100vh - 80px * var(--zoomfactor)))");
        const src = readFileSync(join(__dirname, "../notification/notificationbubbles.scss"), "utf8");
        expect(src).not.toMatch(/\.notification-bubbles \{[^}]*zoom:/);

        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        render(() => <NotificationBubbles />);
        const shell = document.querySelector(".notification-bubbles") as HTMLElement;
        expect(shell.querySelector(":scope > .notification-bubbles-body")).not.toBeNull();
    });

    it("places the stack's gaps in real pixels: the usual ones times the zoom, so it still clears the status bar", () => {
        const stack = () => document.querySelector(".notification-bubbles") as HTMLElement;
        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        render(() => <NotificationBubbles />);
        vi.advanceTimersByTime(50);
        expect([stack().style.right, stack().style.bottom]).toEqual(["58px", "34px"]);

        setChromeZoomSignal(1.5);
        vi.advanceTimersByTime(50);
        expect([stack().style.right, stack().style.bottom]).toEqual(["87px", "51px"]);
    });

    it("keeps clear of the status bar however tall it is", () => {
        // The usual bottom gap is one row of the bar times the zoom; the bar itself is marked, so a taller bar moves
        // the stack up instead of being covered.
        const bar = readFileSync(join(__dirname, "../statusbar/StatusBar.tsx"), "utf8");
        expect(bar).toMatch(/<div class="status-bar" data-toast-avoid[^>]*ref=/);
    });

    it("opens at the current zoom's gaps when the zoom changed while no toast showed", () => {
        render(() => <NotificationBubbles />);
        setChromeZoomSignal(1.5);
        setNotifications([{ id: "t", icon: "bell", title: "t", message: "", timestamp: "" }]);
        const stack = document.querySelector(".notification-bubbles") as HTMLElement;
        // Before any measure (a frame later): already the 1.5 gaps, not the 1x bottom beside a 1.5 right.
        expect([stack.style.right, stack.style.bottom]).toEqual(["87px", "51px"]);
    });
});
