// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The banners a browser pane draws over its page, pinned as markup: the attention request in each of
 * its kinds (and what each button sends), the popup-window list, and the "popup from" note. The real
 * BrowserViewComponent is mounted over a stand-in model; the native-pane hooks and the strips around
 * the banners are stubbed, because this is about what the banners look like. A refactor of the view
 * must leave the committed snapshots as they are; regenerate with `vitest -u` only for a change meant
 * to look different.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";

vi.mock("@/element/modal-layer", () => ({ useModalLayer: () => ({}) }));
vi.mock("@/app/block/pane-tab-visibility", () => ({ usePaneTabVisibility: () => () => "active", useInFrontOfWindowTab: () => () => true }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabId: () => "t1" }));
vi.mock("@/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: () => {} }));
vi.mock("@/app/platform/pane-overlay", () => ({ usePaneOverlay: () => {} }));
vi.mock("./use-pane-rect-sync", () => ({
    usePaneRectSync: () => ({ paneCreated: () => true, createPane: async () => {}, paneRect: () => null }),
}));
vi.mock("./use-freeze-frame", () => ({ useFreezeFrame: () => ({ freezeSnapshot: () => null, freezeStyle: () => ({}) }) }));
vi.mock("./use-drag-snapshot", () => ({ useDragSnapshot: () => ({ take: async () => null }) }));
vi.mock("./browser-signin-area", () => ({ BrowserSignInArea: (p: { children: unknown }) => p.children }));
vi.mock("./browser-nav-bar", () => ({ BrowserNavBar: () => <div class="stub-nav" /> }));
vi.mock("./browser-signin-offer", () => ({ BrowserSigninOffer: () => null, BrowserSigninPending: () => null }));
vi.mock("./download-strip", () => ({ DownloadStrip: () => null }));
vi.mock("./driven-by-strip", () => ({ ActionLogStrip: () => null, DrivenByStrip: () => null }));
vi.mock("@/app/drag/drag-session", () => ({ ELEMENT_DRAG_KINDS: [], isAnyUnderway: () => false }));
vi.mock("@/app/element/BrainSpinner", () => ({ BrainSpinner: () => null }));

import { BrowserViewComponent } from "./browser-view";

type Attention = BrowserAttention;
const att = (over: Partial<Attention>): Attention => ({ id: "a1", kind: "handoff", ...over }) as Attention;

function mount(init: { attention?: Attention; popups?: { id: string; url: string }[]; popupFrom?: string; canGoBack?: boolean } = {}) {
    const [attention, setAttention] = createSignal<Attention | undefined>(init.attention);
    const [popups, setPopups] = createSignal(init.popups ?? []);
    const [popupFrom, setPopupFrom] = createSignal<string | undefined>(init.popupFrom);
    const [url, setUrl] = createSignal("https://example.com/");
    const calls: string[] = [];
    const facts: { seconds: number; changed: boolean }[] = [];
    const call = (name: string) => async (...a: unknown[]) => {
        calls.push([name, ...a.map(String)].join(" "));
    };
    const asked: (string | undefined)[] = [];
    const resolveCall = async (decision: unknown, handoff?: { seconds: number; changed: boolean }, id?: string) => {
        calls.push(`resolve ${String(decision)}`);
        if (handoff) facts.push(handoff);
        asked.push(id);
    };
    const atoms: Record<string, () => unknown> = {
        urlAtom: url,
        loadingAtom: () => false,
        sleepAtom: () => undefined,
        keepAwakeAtom: () => false,
        driverAgentAtom: () => undefined,
        bypassAtom: () => undefined,
        errorAtom: () => undefined,
        actionsAtom: () => ({ count: 0, entries: [] }),
        canGoBackAtom: () => init.canGoBack ?? true,
        attentionAtom: attention,
        popupWindowsAtom: popups,
        popupFromAtom: popupFrom,
        meta: () => ({}),
    };
    const model = new Proxy(
        { blockId: "blk-1234567", closed: false, resolveAttention: resolveCall, showPopup: call("show"), closePopup: call("close") } as Record<string, unknown>,
        { get: (t, k: string) => (k in t ? t[k] : k in atoms ? atoms[k] : () => undefined) },
    );
    const r = render(() => <BrowserViewComponent model={model as never} />);
    const banner = () => r.container.querySelector(".browser-attention");
    return { ...r, calls, facts, asked, setAttention, setPopups, setPopupFrom, setUrl, banner };
}

function mountRefusing(reason: string) {
    const [attention] = createSignal<Attention | undefined>(att({ kind: "handoff", agent: "Korp", reason: "sign in" }));
    const [url, setUrl] = createSignal("https://example.com/");
    const atoms: Record<string, () => unknown> = {
        urlAtom: url,
        loadingAtom: () => false,
        sleepAtom: () => undefined,
        keepAwakeAtom: () => false,
        driverAgentAtom: () => undefined,
        bypassAtom: () => undefined,
        errorAtom: () => undefined,
        actionsAtom: () => ({ count: 0, entries: [] }),
        canGoBackAtom: () => true,
        attentionAtom: attention,
        popupWindowsAtom: () => [],
        popupFromAtom: () => undefined,
        meta: () => ({}),
    };
    const model = new Proxy(
        { blockId: "blk-1234567", closed: false, resolveAttention: () => Promise.reject(reason) } as Record<string, unknown>,
        { get: (t, k: string) => (k in t ? t[k] : k in atoms ? atoms[k] : () => undefined) },
    );
    const r = render(() => <BrowserViewComponent model={model as never} />);
    return { ...r, setUrl, banner: () => r.container.querySelector(".browser-attention") };
}

/** One element per line, so a snapshot diff points at the element that changed. */
const markup = (el: Element | null): string => (el ? el.outerHTML : "(absent)").replace(/></g, ">\n<") + "\n";
const snap = (name: string) => `./__snapshots__/browser-view.banners.${name}.html`;

beforeEach(() => {
    window.api = makeTestHostApi({}, { nativeBrowserPane: true });
});
afterEach(() => cleanup());

describe("the attention banner", () => {
    const kinds: [string, Attention][] = [
        ["handoff", att({ kind: "handoff", agent: "Korp", reason: "sign in to the portal" })],
        ["notice", att({ kind: "notice", url: "https://blocked.example/y", origin: "https://blocked.example", sites: ["https://a.example", "https://b.example"], why: "It is not on the list.", allow: true })],
        ["bypass", att({ kind: "bypass", agent: "Korp", origins: ["https://a.example", "https://b.example"], minutes: 90 })],
        ["bypass-terminal", att({ kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60, powers: ["terminal"], local: false })],
        ["bypass-terminal-ask", att({ kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60, powers: ["terminal_ask"], local: false })],
        ["bypass-enter-space", att({ kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60, powers: ["enter_space"], local: false })],
        ["bypass-uploads", att({ kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60, powers: ["uploads"], local: false })],
        [
            "line",
            att({
                kind: "line",
                agent: "Korp",
                origin: "https://shell.example",
                reason: "list the buckets",
                line: "user@host:~$ gsutil ls",
                rows: ["user@host:~$ gsutil ls"],
            }),
        ],
        ["dialog-alert", att({ kind: "dialog", dialogKind: "alert", origin: "https://a.example", message: "Saved!" })],
        [
            "approval",
            att({
                kind: "approval",
                agent: "Korp",
                what: 'Click "Submit"',
                description: "x".repeat(230),
                why: "it submits a form",
                action: "https://a.example/post",
                fields: [["email", "a@b.c"], ["password", "••••"]],
                window: "https://pop.example/",
            }),
        ],
    ];

    it.each(kinds)("draws a %s request", async (name, a) => {
        const v = mount({ attention: a });
        await expect(markup(v.banner())).toMatchFileSnapshot(snap(name));
    });

    it("marks the values the page already had when it lists what a click sends", () => {
        const fields: [string, string, boolean][] = [["Business name", "Acme", true], ["Country", "US", false], ["Language", "en", false]];
        const v = mount({ attention: att({ kind: "approval", agent: "Korp", what: 'Click "Save"', why: "it submits a form", fields }) });
        const rows = [...v.container.querySelectorAll(".browser-attention-fields tr")];
        expect(rows).toHaveLength(3);
        expect(rows[0].classList.contains("browser-attention-field-kept")).toBe(false);
        expect(rows[0].textContent).not.toContain("already on the page");
        for (const r of rows.slice(1)) {
            expect(r.classList.contains("browser-attention-field-kept")).toBe(true);
            expect(r.textContent).toContain("already on the page");
        }
    });

    it("shows the canvas of a click or drag in it, with its point marked, only as a JPEG data URL", () => {
        const jpeg = "data:image/jpeg;base64,/9j/4AAQ";
        const v = mount({ attention: att({ kind: "approval", agent: "Korp", what: "Click at (412, 188) in a canvas", why: "it always asks", image: jpeg }) });
        const img = v.container.querySelector("img.browser-attention-picture") as HTMLImageElement;
        expect(img.getAttribute("src")).toBe(jpeg);
        expect(img.getAttribute("alt")).toContain("canvas");
        // An address a page could name is not a picture of ours.
        for (const image of ["https://evil.example/x.png", "data:image/svg+xml;base64,PHN2Zz4=", "javascript:alert(1)"]) {
            const w = mount({ attention: att({ kind: "approval", agent: "Korp", what: "Click at (1, 2) in a canvas", image }) });
            expect(w.container.querySelector("img.browser-attention-picture")).toBeNull();
        }
    });

    it("sends the answer each button stands for", async () => {
        const bypass = () => att({ kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60 });
        const labels = [...mount({ attention: bypass() }).container.querySelectorAll(".browser-attention-actions button")].map((b) => b.textContent?.trim());
        expect(labels).toEqual(["Allow auto-approve", "Always for Korp on this site", "No"]);
        for (const [i, sent] of ["resolve approve", "resolve approve_always", "resolve cancel"].entries()) {
            cleanup();
            const v = mount({ attention: bypass() });
            fireEvent.click(v.container.querySelectorAll(".browser-attention-actions button")[i]);
            await vi.waitFor(() => expect(v.calls).toEqual([sent]));
        }
    });

    it("names the request the person answered, so an answer never goes to one that took its place", async () => {
        const v = mount({ attention: att({ id: "req-7", kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60 }) });
        fireEvent.click(v.container.querySelectorAll(".browser-attention-actions button")[0]);
        // A notice takes the banner's place before the answer is sent, after the next frame.
        v.setAttention(att({ id: "n-9", kind: "notice", url: "https://x.example/", origin: "https://x.example", sites: [], why: "Stopped.", allow: true }));
        await vi.waitFor(() => expect(v.calls).toEqual(["resolve approve"]));
        expect(v.asked).toEqual(["req-7"]);
    });

    it("asks for each terminal line, and sends Run it or Don't run", async () => {
        const line = () => att({ kind: "line", agent: "Korp", origin: "https://shell.example", line: "$ ls", rows: ["$ ls"] });
        const labels = [...mount({ attention: line() }).container.querySelectorAll(".browser-attention-actions button")].map((b) => b.textContent?.trim());
        expect(labels).toEqual(["Run it", "Don't run"]);
        for (const [i, sent] of ["resolve approve", "resolve cancel"].entries()) {
            cleanup();
            const v = mount({ attention: line() });
            fireEvent.click(v.container.querySelectorAll(".browser-attention-actions button")[i]);
            await vi.waitFor(() => expect(v.calls).toEqual([sent]));
        }
    });

    it("keeps Run it off until a long line has been shown in full", () => {
        const line = `echo ${"a".repeat(400)}`;
        const v = mount({ attention: att({ kind: "line", agent: "Korp", origin: "https://shell.example", line, long: true, rows: [] }) });
        const button = (label: string) =>
            [...v.container.querySelectorAll(".browser-attention-actions button")].find((b) => b.textContent?.trim().startsWith(label)) as HTMLButtonElement;
        expect(button("Run it").disabled).toBe(true);
        expect(v.container.querySelector(".browser-attention-line")?.textContent).toHaveLength(301);
        fireEvent.click(button("Show all"));
        expect(button("Run it").disabled).toBe(false);
        expect(v.container.querySelector(".browser-attention-line")?.textContent).toBe(line);
    });

    it("lets the person allow the terminal while seeing each line", async () => {
        const v = mount({ attention: att({ kind: "bypass", agent: "Korp", origins: ["https://a.example"], minutes: 60, powers: ["terminal"], local: false }) });
        const buttons = [...v.container.querySelectorAll(".browser-attention-actions button")];
        expect(buttons.map((b) => b.textContent?.trim())).toEqual([
            "Allow auto-approve",
            "Allow, but show me each line",
            "Always for Korp on this site",
            "No",
        ]);
        fireEvent.click(buttons[1]);
        await vi.waitFor(() => expect(v.calls).toEqual(["resolve approve_ask"]));
    });

    // The person's press is answered in its own frame; the work follows it (#49553).
    it("hides the banner at the click, takes no second answer, and sends the answer only after the next frame", async () => {
        const v = mount({ attention: att({ kind: "handoff", agent: "Korp", reason: "sign in" }) });
        v.setUrl("https://example.com/signed-in");
        const done = [...v.container.querySelectorAll(".browser-attention-actions button")].find((b) => b.textContent?.trim() === "Done") as HTMLButtonElement;
        fireEvent.click(done);
        // Same task as the click: the banner is already answering, nothing has been sent, and the buttons are off.
        expect(v.banner()?.classList.contains("browser-attention--answering")).toBe(true);
        expect(v.calls).toEqual([]);
        expect([...v.container.querySelectorAll(".browser-attention-actions button")].every((b) => (b as HTMLButtonElement).disabled)).toBe(true);
        fireEvent.click(done);
        await vi.waitFor(() => expect(v.calls).toEqual(["resolve done"]));
        expect(v.banner()?.classList.contains("browser-attention--gone")).toBe(true);
    });

    it("is no trouble when the request is cleared (the host's update) before the fade and the answer are done", async () => {
        const failures: unknown[] = [];
        const onRejection = (e: unknown) => failures.push(e);
        process.on("unhandledRejection", onRejection);
        try {
            const v = mount({ attention: att({ kind: "handoff", agent: "Korp", reason: "sign in" }) });
            v.setUrl("https://example.com/signed-in");
            fireEvent.click([...v.container.querySelectorAll(".browser-attention-actions button")].find((b) => b.textContent?.trim() === "Done")!);
            v.setAttention(undefined);
            expect(v.banner()).toBeNull();
            await vi.waitFor(() => expect(v.calls).toEqual(["resolve done"]));
            await new Promise((r) => setTimeout(r, 30));
            expect(failures).toEqual([]);
        } finally {
            process.off("unhandledRejection", onRejection);
        }
    });

    it("shows a second request in the same banner at full strength, not under the first one's finished fade", async () => {
        const v = mount({ attention: att({ id: "a1", kind: "handoff", agent: "Korp", reason: "first" }) });
        const cancelled: string[] = [];
        // What a browser keeps after a fade that filled forwards: a finished animation that only a cancel clears.
        (v.banner() as HTMLElement).getAnimations = (() => [{ cancel: () => cancelled.push("fade") }]) as never;
        v.setUrl("https://example.com/signed-in");
        fireEvent.click([...v.container.querySelectorAll(".browser-attention-actions button")].find((b) => b.textContent?.trim() === "Done")!);
        await vi.waitFor(() => expect(v.calls).toEqual(["resolve done"]));
        expect(cancelled).toEqual([]);
        v.setAttention(att({ id: "a2", kind: "handoff", agent: "Korp", reason: "second" }));
        expect(cancelled).toEqual(["fade"]);
        expect(v.banner()?.classList.contains("browser-attention--answering")).toBe(false);
        expect(v.banner()?.classList.contains("browser-attention--gone")).toBe(false);
    });

    it("brings the banner back with the reason when the answer is refused", async () => {
        const v = mountRefusing("srv refused the answer: no such request");
        v.setUrl("https://example.com/signed-in");
        fireEvent.click([...v.container.querySelectorAll(".browser-attention-actions button")].find((b) => b.textContent?.trim() === "Done")!);
        await vi.waitFor(() => expect(v.banner()?.querySelector(".browser-attention-error")?.textContent).toContain("srv refused the answer: no such request"));
        expect(v.banner()?.classList.contains("browser-attention--answering")).toBe(false);
        expect(v.banner()?.classList.contains("browser-attention--gone")).toBe(false);
        expect([...v.container.querySelectorAll(".browser-attention-actions button")].every((b) => !(b as HTMLButtonElement).disabled)).toBe(true);
    });

    // Spec SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §4: Done is checked against something having happened.
    describe("the hand-off's Done", () => {
        const button = (v: { container: HTMLElement }, label: string) =>
            [...v.container.querySelectorAll("button")].find((b) => b.textContent?.trim() === label) as HTMLButtonElement | undefined;
        const handoff = () => mount({ attention: att({ kind: "handoff", agent: "Korp", reason: "type your password" }) });

        it("is a Your turn card whose first line says what to do, with one Done and a Cancel", () => {
            const v = handoff();
            expect(v.banner()?.getAttribute("data-prompt-class")).toBe("your-turn");
            expect(v.banner()?.querySelector(".prompt-frame__label")?.textContent).toBe("Your turn");
            expect(v.banner()?.textContent).toContain("type your password");
            expect(v.banner()?.textContent).toContain("Do it in the page, then press Done.");
            expect([...v.container.querySelectorAll(".browser-attention-actions button")].map((b) => b.textContent?.trim())).toEqual(["Done", "Cancel"]);
        });

        it("asks 'Did you finish?' in the card, and sends nothing, when nothing in the page has changed", async () => {
            const v = handoff();
            fireEvent.click(button(v, "Done")!);
            expect(v.banner()?.querySelector(".browser-attention-check")?.textContent).toContain("Nothing in the page has changed yet. Did you finish?");
            expect(v.banner()?.classList.contains("browser-attention--answering")).toBe(false);
            expect(v.container.querySelector('[role="dialog"]')).toBeNull();
            await new Promise((r) => setTimeout(r, 30));
            expect(v.calls).toEqual([]);
        });

        it("goes back to the card on 'Not yet', and sends Done on 'Yes, I finished'", async () => {
            const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
            try {
                const v = handoff();
                fireEvent.click(button(v, "Done")!);
                fireEvent.click(button(v, "Not yet")!);
                expect(v.banner()?.querySelector(".browser-attention-check")).toBeNull();
                expect(button(v, "Done")).toBeDefined();
                fireEvent.click(button(v, "Done")!);
                fireEvent.click(button(v, "Yes, I finished")!);
                await vi.waitFor(() => expect(v.calls).toEqual(["resolve done"]));
                expect(warn).toHaveBeenCalledWith(expect.stringMatching(/\[browser-handoff\] a1 pressed Done after \d+ s; page unchanged, confirmed/));
            } finally {
                warn.mockRestore();
            }
        });

        it("goes straight through when the page's address has changed, and logs it as changed", async () => {
            const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
            try {
                const v = handoff();
                v.setUrl("https://example.com/after-sign-in");
                fireEvent.click(button(v, "Done")!);
                expect(v.banner()?.querySelector(".browser-attention-check")).toBeNull();
                await vi.waitFor(() => expect(v.calls).toEqual(["resolve done"]));
                expect(warn).toHaveBeenCalledWith(expect.stringMatching(/pressed Done after \d+ s; page changed/));
                // The same facts go with the answer, so the agent is told, not just the log.
                expect(v.facts).toEqual([expect.objectContaining({ changed: true })]);
            } finally {
                warn.mockRestore();
            }
        });

        it("sends how Done was given with the confirmed answer too", async () => {
            const v = handoff();
            fireEvent.click(button(v, "Done")!);
            fireEvent.click(button(v, "Yes, I finished")!);
            await vi.waitFor(() => expect(v.calls).toEqual(["resolve done"]));
            expect(v.facts).toEqual([expect.objectContaining({ changed: false })]);
            expect(typeof v.facts[0]?.seconds).toBe("number");
        });

        it("starts a second hand-off in the same banner afresh, with its own baseline", async () => {
            const v = handoff();
            fireEvent.click(button(v, "Done")!);
            expect(v.banner()?.querySelector(".browser-attention-check")).not.toBeNull();
            v.setUrl("https://example.com/step-two");
            v.setAttention(att({ id: "a2", kind: "handoff", agent: "Korp", reason: "solve the captcha" }));
            expect(v.banner()?.querySelector(".browser-attention-check")).toBeNull();
            fireEvent.click(button(v, "Done")!);
            expect(v.banner()?.querySelector(".browser-attention-check")).not.toBeNull();
            await new Promise((r) => setTimeout(r, 30));
            expect(v.calls).toEqual([]);
        });

        it("never puts the check on a card that is not a hand-off", async () => {
            const v = mount({ attention: att({ kind: "take", agent: "Korp" }) });
            fireEvent.click(button(v, "Allow")!);
            await vi.waitFor(() => expect(v.calls).toEqual(["resolve approve"]));
            expect(v.banner()?.querySelector(".browser-attention-check")).toBeNull();
        });
    });

    it("a notice offers Back, which the model can refuse", () => {
        const v = mount({ attention: att({ kind: "notice", url: "https://x.example", why: "no" }), canGoBack: false });
        const back = [...v.container.querySelectorAll(".browser-attention-actions button")].find((b) => b.textContent?.trim() === "Back") as HTMLButtonElement;
        expect(back.disabled).toBe(true);
    });

    it("a cancelled file chooser says why and how to answer it, with Dismiss and no Back or Allow", () => {
        const v = mount({ attention: att({ kind: "notice", chooser: "choose a file" }) });
        const banner = v.banner() as HTMLElement;
        expect(banner.textContent).toContain("The page asked to choose a file, but an agent drives this pane, so AgentMux cancelled it. Use Take over");
        const labels = [...banner.querySelectorAll(".browser-attention-actions button")].map((b) => b.textContent?.trim());
        expect(labels).toEqual(["Dismiss"]);
    });

    it("is gone when nothing is asked", () => {
        const v = mount({ attention: att({ kind: "handoff", reason: "x" }) });
        expect(v.banner()).not.toBeNull();
        v.setAttention(undefined);
        expect(v.banner()).toBeNull();
    });
});

describe("popup windows", () => {
    it("lists each popup with Show and Close, and says where one came from", async () => {
        const v = mount({ popups: [{ id: "p1", url: "https://pop.example/a" }, { id: "p2", url: "https://pop.example/b" }], popupFrom: "https://opener.example" });
        await expect(markup(v.container.querySelector(".browser-popup-windows"))).toMatchFileSnapshot(snap("popup-list"));
        await expect(markup(v.container.querySelector(".browser-popup-from"))).toMatchFileSnapshot(snap("popup-from"));
        const buttons = [...v.container.querySelectorAll(".browser-popup-window button")];
        fireEvent.click(buttons[0]);
        fireEvent.click(buttons[3]);
        expect(v.calls).toEqual(["show p1", "close p2"]);
    });

    it("draws neither with no popups", () => {
        const v = mount();
        expect(v.container.querySelector(".browser-popup-windows")).toBeNull();
        expect(v.container.querySelector(".browser-popup-from")).toBeNull();
    });
});
