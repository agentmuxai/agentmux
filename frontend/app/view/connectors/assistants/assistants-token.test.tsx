// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A connection token is shown to the person only: an agent query returns none of it, and a copy clears. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal, Show } from "solid-js";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { agentReach } from "@/app/statusbar/person-only-reach.test.util";
import { PRIVATE_PANELS } from "@/app/capture/capture-mask";

const TOKEN = "amct_fake_shown_once";

const { writeText, readText, clip, mint } = vi.hoisted(() => {
    const clip = { text: "" };
    return {
        clip,
        writeText: vi.fn(async (text: string) => {
            clip.text = text;
        }),
        readText: vi.fn(async () => clip.text),
        mint: vi.fn(),
    };
});
vi.mock("@/util/clipboard", () => ({ writeText, readText }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AssistantMintCommand: (...args: unknown[]) => mint(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { copyThenClear, TOKEN_ON_SCREEN_MS, TOKEN_SCOPES, tokenExpiresOn, tokenNameOk } from "./assistants-token";
import { AssistantTokenOnce } from "./assistants-token-panel";
import { ConnectCard } from "./assistants-connect";

type Query = (selector: string, limit: number, blockId: string) => { matches: { text: string }[] };
type Boxes = (clip: { x: number; y: number; width: number; height: number }) => number[][];

const helpers = (): { query: Query; boxes: Boxes } => {
    const win = window as unknown as { __amq_query: Query; __amq_hidden_boxes: Boxes };
    return { query: win.__amq_query, boxes: win.__amq_hidden_boxes };
};

function box(el: HTMLElement, x: number, y: number, width: number, height: number) {
    el.getBoundingClientRect = () => ({ x, y, width, height, top: y, left: x, right: x + width, bottom: y + height, toJSON: () => ({}) }) as DOMRect;
}

beforeAll(() => {
    agentReach("agent-pane");
});

afterEach(() => {
    cleanup();
    clip.text = "";
    writeText.mockClear();
    readText.mockClear();
    mint.mockReset();
    vi.restoreAllMocks();
});

describe("copying a connection token", () => {
    it("clears the clipboard after 30 seconds only while it still holds the token", async () => {
        let run: (() => void) | undefined;
        const secs = await copyThenClear(TOKEN, writeText, readText, (ms, later) => {
            expect(ms).toBe(30_000);
            run = later;
        });
        expect(secs).toBe(30);
        expect(clip.text).toBe(TOKEN);
        run?.();
        await Promise.resolve();
        await Promise.resolve();
        expect(clip.text).toBe("");
    });

    it("leaves a newer copy alone", async () => {
        let run: (() => void) | undefined;
        await copyThenClear(TOKEN, writeText, readText, (_ms, later) => {
            run = later;
        });
        clip.text = "the person copied something else";
        run?.();
        await Promise.resolve();
        await Promise.resolve();
        expect(clip.text).toBe("the person copied something else");
    });
});

describe("the token panel", () => {
    const renderToken = (expiresAt: number | null = 1_800_000_000) => {
        const dismiss = vi.fn();
        render(() => (
            <section class="assistants-connect">
                <code class="assistants-address-url">https://cloud.example.test/api/assistant/mcp</code>
                <AssistantTokenOnce token={TOKEN} expiresAt={expiresAt} onDismiss={dismiss} />
            </section>
        ));
        return dismiss;
    };

    it("is on the capture mask, and an agent read of the panel and of the card gets no token", () => {
        expect(PRIVATE_PANELS.some((p) => p.selector === ".assistants-token" && p.file.endsWith("assistants-token-panel.tsx"))).toBe(true);
        renderToken();
        const panel = document.querySelector(".assistants-token") as HTMLElement;
        expect(panel.getAttribute("data-operator-only")).toBe("Ask the person. This is shown to them once.");
        expect(panel.getAttribute("data-agent-hidden")).toBe("assistant-token");
        const { query } = helpers();
        const dumped = JSON.stringify([".assistants-token", ".assistants-connect", "code", "button", "body"].map((sel) => query(sel, 0, "agent-pane")));
        expect(dumped).not.toContain(TOKEN);
        expect(query(".assistants-token", 0, "agent-pane").matches).toEqual([]);
        expect(query(".assistants-connect", 0, "agent-pane").matches).toEqual([]);
        expect(query("body", 0, "agent-pane").matches).toEqual([]);
        const address = query(".assistants-address-url", 0, "agent-pane");
        expect(address.matches[0].text).toContain("cloud.example.test");
        expect(address.matches[0].text).not.toContain(TOKEN);
        expect(agentReach("agent-pane").click("button")).toEqual({ operatorOnly: true, hint: "Ask the person. This is shown to them once." });
    });

    it("is blacked out of an agent screenshot where the panel is drawn", () => {
        renderToken();
        const panel = document.querySelector(".assistants-token") as HTMLElement;
        box(panel, 20, 30, 240, 80);
        expect(helpers().boxes({ x: 0, y: 0, width: 400, height: 300 })).toEqual([[20, 30, 240, 80]]);
    });

    it("tells the person when it stops, and drops the token when they are done", () => {
        const [open, setOpen] = createSignal(true);
        const dismiss = vi.fn(() => setOpen(false));
        render(() => (
            <Show when={open()}>
                <AssistantTokenOnce token={TOKEN} expiresAt={1_800_000_000} onDismiss={dismiss} />
            </Show>
        ));
        expect(screen.getByText(`It stops working on ${tokenExpiresOn(1_800_000_000)}.`)).toBeTruthy();
        expect(document.body.textContent).toContain(TOKEN);
        fireEvent.click(screen.getByRole("button", { name: "Done" }));
        expect(dismiss).toHaveBeenCalledOnce();
        expect(document.body.textContent ?? "").not.toContain(TOKEN);
    });

    it("copies the token and says it will clear, without putting the token in that notice", async () => {
        const timers: Array<() => void> = [];
        const real = window.setTimeout.bind(window);
        vi.spyOn(window, "setTimeout").mockImplementation(((fn: TimerHandler, ms?: number, ...rest: unknown[]) => {
            if (ms === 30_000) {
                timers.push(fn as () => void);
                return 0;
            }
            return real(fn, ms, ...rest);
        }) as typeof setTimeout);
        renderToken(null);
        expect(screen.queryByText(/stops working/)).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Copy token" }));
        expect(await screen.findByText("Copied. It clears from the clipboard in 30 seconds if this window stays open. A clipboard history can keep it.")).toBeTruthy();
        expect(screen.getByRole("status").textContent).not.toContain(TOKEN);
        expect(clip.text).toBe(TOKEN);
        timers[0]();
        await waitFor(() => expect(clip.text).toBe(""));
    });
});

const URL = "https://cloud.example.test/api/assistant/mcp";

function answer() {
    mint.mockResolvedValue({ id: "conn_FakeMint1234", token: TOKEN, expires_at: 1_800_000_000 });
}

async function mintFor(vendorLabel: string, vendorId: string) {
    render(() => <ConnectCard url={URL} onClose={() => {}} />);
    expect(screen.queryByRole("button", { name: "Create a connection token" })).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: vendorLabel }));
    const name = screen.getByLabelText("Name") as HTMLInputElement;
    fireEvent.input(name, { target: { value: "Desk Grok" } });
    fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
    await waitFor(() => expect(mint).toHaveBeenCalledWith({}, { name: "Desk Grok", vendor: vendorId, scopes: [...TOKEN_SCOPES] }));
}

describe("a connection token's name", () => {
    it("accepts 2 to 60 characters and nothing outside that", () => {
        expect(tokenNameOk("ab")).toBe(true);
        expect(tokenNameOk("  ab  ")).toBe(true);
        expect(tokenNameOk("a")).toBe(false);
        expect(tokenNameOk("n".repeat(61))).toBe(false);
    });
});

describe("the connect card", () => {
    it("shows the token only after a mint, inside the person-only panel", async () => {
        answer();
        await mintFor("Grok", "grok");
        expect(document.querySelector(".assistants-connect .assistants-token")).not.toBeNull();
        expect(screen.getByText(TOKEN)).toBeTruthy();
        const { query } = helpers();
        expect(JSON.stringify(query(".assistants-connect", 0, "agent-pane"))).not.toContain(TOKEN);
    });

    it("sends Meta Muse as the token command's vendor id", async () => {
        answer();
        await mintFor("Meta Muse", "meta-muse");
    });

    it("refuses a short name and does not ask for a token", async () => {
        render(() => <ConnectCard url={URL} onClose={() => {}} />);
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "x" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        expect(await screen.findByText("The name is 2 to 60 characters.")).toBeTruthy();
        expect(mint).not.toHaveBeenCalled();
    });

    it("disables the button while a mint is in flight, and shows a refusal without the token", async () => {
        let finish: (value: unknown) => void = () => {};
        mint.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
        render(() => <ConnectCard url={URL} onClose={() => {}} />);
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        const button = screen.getByRole("button", { name: "Create a connection token" });
        fireEvent.click(button);
        await waitFor(() => expect(button).toHaveProperty("disabled", true));
        expect(screen.getByRole("radio", { name: "Grok" })).toHaveProperty("disabled", true);
        fireEvent.click(screen.getByRole("radio", { name: "Meta Muse" }));
        fireEvent.click(button);
        expect(mint).toHaveBeenCalledTimes(1);
        finish({ id: "conn_FakeMint1234", token: TOKEN, expires_at: 1_800_000_000 });
        expect(await screen.findByText(TOKEN)).toBeTruthy();
        expect(screen.getByRole("radio", { name: "Meta Muse" })).toHaveProperty("disabled", true);
        cleanup();

        mint.mockRejectedValue(new Error("CONFLICT: five connections made with a token are already live; revoke one first"));
        render(() => <ConnectCard url={URL} onClose={() => {}} />);
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        expect(await screen.findByText("five connections made with a token are already live; revoke one first")).toBeTruthy();
        expect(document.body.textContent).not.toContain(TOKEN);
        expect(document.querySelector(".assistants-token")).toBeNull();
    });

    it("drops the token on Done, after two minutes, and when the section is no longer shown", async () => {
        answer();
        const timers: (() => void)[] = [];
        const real = window.setTimeout;
        vi.spyOn(window, "setTimeout").mockImplementation(((fn: TimerHandler, ms?: number, ...rest: unknown[]) => {
            if (ms === TOKEN_ON_SCREEN_MS) {
                timers.push(fn as () => void);
                return 0;
            }
            return real(fn as () => void, ms, ...rest);
        }) as typeof setTimeout);
        const [alive, setAlive] = createSignal(true);
        render(() => <ConnectCard url={URL} alive={alive} onClose={() => {}} />);
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        expect(await screen.findByText(TOKEN)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Done" }));
        expect(screen.queryByText(TOKEN)).toBeNull();

        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        expect(await screen.findByText(TOKEN)).toBeTruthy();
        expect(timers.length).toBeGreaterThan(0);
        timers.at(-1)!();
        await waitFor(() => expect(screen.queryByText(TOKEN)).toBeNull());

        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        expect(await screen.findByText(TOKEN)).toBeTruthy();
        setAlive(false);
        await waitFor(() => expect(screen.queryByText(TOKEN)).toBeNull());
    });

    it("starts a fresh name when the vendor changes", () => {
        render(() => <ConnectCard url={URL} onClose={() => {}} />);
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("radio", { name: "Meta Muse" }));
        expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("");
    });

    it("drops an answer that arrives after the card closes", async () => {
        let finish: (value: unknown) => void = () => {};
        mint.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
        const [open, setOpen] = createSignal(true);
        const shown: boolean[] = [];
        render(() => (
            <Show when={open()}>
                <ConnectCard url={URL} onClose={() => setOpen(false)} onTokenShown={(value) => shown.push(value)} />
            </Show>
        ));
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        await waitFor(() => expect(mint).toHaveBeenCalled());
        expect(shown.at(-1)).toBe(true);
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
        finish({ id: "conn_FakeMint1234", token: TOKEN, expires_at: 1_800_000_000 });
        await Promise.resolve();
        await Promise.resolve();
        expect(document.body.textContent ?? "").not.toContain(TOKEN);
        expect(shown.at(-1)).toBe(false);
    });
});
