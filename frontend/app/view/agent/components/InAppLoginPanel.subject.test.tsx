// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The sign-in panel names the provider the person signs in to, and offers an API key where the provider takes one. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({
    getApi: () => ({ openExternal: vi.fn(), setProviderAuth: vi.fn() }),
}));
vi.mock("@/util/clipboard", () => ({ readText: vi.fn(), writeText: vi.fn() }));

import { InAppLoginPanel } from "./InAppLoginPanel";
import type { LoginSubject } from "../flows/login-subject";

afterEach(cleanup);

const COPILOT: LoginSubject = { label: "GitHub Copilot", harness: "Pi", signInOnlyVia: "GitHub" };
const OPENAI: LoginSubject = { label: "ChatGPT (Codex)", harness: "Pi", apiKeyService: "openai" };
const LINK = "https://github.com/login/device?user_code=17F8-B565";

function panel(subject: LoginSubject, keyEntry?: { onSave: (k: string, name: string) => Promise<string | null>; onUseSaved: () => Promise<string | null>; savedKeyName?: string }) {
    render(() => (
        <InAppLoginPanel
            providerId="pi"
            providerLabel="Pi"
            authUrl={LINK}
            phase="waiting-authorize"
            subject={subject}
            keyEntry={keyEntry}
            onCancel={() => {}}
            onUseTerminal={() => {}}
        />
    ));
}

describe("the sign-in panel's title", () => {
    it("names the provider, not the harness, and keeps the harness as a line under it", () => {
        panel(COPILOT);
        expect(screen.getByText(/Sign in to GitHub Copilot/)).toBeInTheDocument();
        expect(screen.queryByText(/Sign in to Pi/)).toBeNull();
        expect(screen.getByText("Through Pi")).toBeInTheDocument();
    });

    it("is the harness's own name for a sign-in with no provider pick", () => {
        render(() => <InAppLoginPanel providerId="claude" providerLabel="Claude" authUrl={LINK} phase="waiting-authorize" onCancel={() => {}} onUseTerminal={() => {}} />);
        expect(screen.getByText(/Sign in to Claude/)).toBeInTheDocument();
        expect(screen.queryByText(/^Through /)).toBeNull();
    });
});

describe("a plain note under the panel's own text", () => {
    it("is shown for a Claude pick in Pi, which takes a key and no subscription", () => {
        panel({
            label: "Claude",
            harness: "Pi",
            apiKeyService: "anthropic",
            keyOnly: true,
            note: "A Claude model in Pi goes by an Anthropic API key or a cloud provider, not a Claude subscription.",
        });
        expect(screen.getByText(/goes by an Anthropic API key or a cloud provider/)).toBeInTheDocument();
    });

    it("is absent when the pick has none", () => {
        panel(OPENAI);
        expect(screen.queryByText(/cloud provider/)).toBeNull();
    });
});

describe("an API key in place of the sign-in", () => {
    it("is not offered for GitHub Copilot, which says it signs in through GitHub only", () => {
        panel(COPILOT, { onSave: async () => null, onUseSaved: async () => null });
        expect(screen.getByText("GitHub Copilot signs in through GitHub only.")).toBeInTheDocument();
        expect(screen.queryByText("Use an API key instead")).toBeNull();
    });

    it("opens a masked box with Save beside it, which clears after saving and shows no key in the panel", async () => {
        const onSave = vi.fn().mockResolvedValue(null);
        panel(OPENAI, { onSave, onUseSaved: async () => null });
        fireEvent.click(screen.getByText("Use an API key instead"));
        const box = screen.getByLabelText("OpenAI API key") as HTMLInputElement;
        expect(box.type).toBe("password");
        const save = screen.getByText("Save").closest("button") as HTMLButtonElement;
        expect(save.disabled).toBe(true);
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Work key" } });
        fireEvent.input(box, { target: { value: "sk-test-123" } });
        expect(save.disabled).toBe(false);
        fireEvent.click(save);
        await waitFor(() => expect(onSave).toHaveBeenCalledWith("sk-test-123", "Work key"));
        await waitFor(() => expect(box.value).toBe(""));
        expect(document.body.textContent).not.toContain("sk-test-123");
    });

    it("shows the provider's refusal inline and clears the key", async () => {
        panel(OPENAI, { onSave: async () => "OpenAI did not accept this key.", onUseSaved: async () => null });
        fireEvent.click(screen.getByText("Use an API key instead"));
        const box = screen.getByLabelText("OpenAI API key") as HTMLInputElement;
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Work key" } });
        fireEvent.input(box, { target: { value: "sk-bad" } });
        fireEvent.keyDown(box, { key: "Enter" });
        expect(await screen.findByText("OpenAI did not accept this key.")).toBeInTheDocument();
        expect(box.value).toBe("");
    });

    it("asks for a name and saves nothing without one, keeping the key in its box", () => {
        const onSave = vi.fn().mockResolvedValue(null);
        panel(OPENAI, { onSave, onUseSaved: async () => null });
        fireEvent.click(screen.getByText("Use an API key instead"));
        const box = screen.getByLabelText("OpenAI API key") as HTMLInputElement;
        fireEvent.input(box, { target: { value: "sk-test-123" } });
        fireEvent.keyDown(box, { key: "Enter" });
        expect(document.body.textContent).toContain("Give this key a name");
        expect(onSave).not.toHaveBeenCalled();
        expect(box.value).toBe("sk-test-123");
    });

    it("offers the key the Vault already holds first", async () => {
        const onUseSaved = vi.fn().mockResolvedValue(null);
        panel(OPENAI, { onSave: async () => null, onUseSaved, savedKeyName: "work" });
        fireEvent.click(screen.getByText("Use the saved OpenAI key"));
        await waitFor(() => expect(onUseSaved).toHaveBeenCalled());
    });
});

describe("a provider that takes only a key", () => {
    const OPENROUTER: LoginSubject = { label: "OpenRouter", harness: "Pi", apiKeyService: "openrouter", keyOnly: true };

    it("opens the key box at once, says it is a key and not a sign-in, and offers no way back to a browser", () => {
        panel(OPENROUTER, { onSave: async () => null, onUseSaved: async () => null });
        expect(screen.getByText(/Sign in to OpenRouter/)).toBeTruthy();
        expect(screen.getByText(/takes an API key, not a sign-in/)).toBeTruthy();
        expect(screen.getByLabelText(/OpenRouter API key/)).toBeTruthy();
        expect(screen.queryByText("Use an API key instead")).toBeNull();
        expect(screen.queryByText("Back to the browser sign-in")).toBeNull();
        expect(screen.getByText("Cancel login")).toBeTruthy();
        expect(screen.queryByText("Use terminal instead")).toBeNull();
    });
});
