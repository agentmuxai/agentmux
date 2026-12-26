// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The AgentMux Cloud gateway row: the choice, the address of your own, and the line that says what is in use. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const refresh = vi.fn(async () => {});
const [gateway, setGateway] = createSignal<unknown>(undefined);
vi.mock("@/app/view/accounts/AgentMuxConnectPanel", () => ({
    useMuxBusStatus: () => ({ refresh, status: () => ({ gateway: gateway() }) }),
}));

const written: Array<[string, unknown]> = [];
vi.mock("../settings-controls", () => ({
    set: (key: string, value: unknown) => written.push([key, value]),
}));

const [saved, setSaved] = createSignal<Record<string, unknown>>({});
vi.mock("@/app/store/global", () => ({ settingsAtom: () => saved() }));

import { choiceOf, CloudGateway } from "./cloud-gateway";

describe("CloudGateway", () => {
    beforeEach(() => {
        written.length = 0;
        refresh.mockClear();
        setGateway({ label: "production", base: "https://muxbus.agentmux.ai", source: "default", pendingRestart: false });
        setSaved({});
    });
    afterEach(() => cleanup());

    it("reads a saved setting as the choice it is", () => {
        expect(["", "production", "Staging", "https://gateway.example.org"].map(choiceOf)).toEqual(["production", "production", "own", "own"]);
    });

    it("offers production and your own, and nothing else", () => {
        render(() => <CloudGateway />);
        expect(screen.getAllByRole("radio").map((r) => r.textContent)).toEqual(["Production", "Your own"]);
    });

    it("shows a stored staging as your own with its address, and writes nothing", () => {
        setSaved({ "cloud:gateway": "staging" });
        render(() => <CloudGateway />);
        expect(screen.getByRole("radio", { name: "Your own" }).getAttribute("aria-checked")).toBe("true");
        expect((screen.getByLabelText("Gateway address") as HTMLInputElement).value).toBe("https://muxbus.staging.agentmux.ai");
        expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.keyDown(screen.getByLabelText("Gateway address"), { key: "Enter" });
        expect(written).toEqual([]);
    });

    it("selects the staging gateway again from its address typed under your own", () => {
        render(() => <CloudGateway />);
        fireEvent.click(screen.getByRole("radio", { name: "Your own" }));
        fireEvent.input(screen.getByLabelText("Gateway address"), { target: { value: "https://muxbus.staging.agentmux.ai" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        expect(written).toEqual([["cloud:gateway", "https://muxbus.staging.agentmux.ai"]]);
    });

    it("shows what is in use and where it came from", () => {
        render(() => <CloudGateway />);
        expect(screen.getByRole("status").textContent).toBe("In use: production (the default).");
        expect(refresh).toHaveBeenCalled();
    });

    it("saves production at once, as no setting at all", () => {
        setSaved({ "cloud:gateway": "staging" });
        render(() => <CloudGateway />);
        fireEvent.click(screen.getByRole("radio", { name: "Production" }));
        expect(written).toEqual([["cloud:gateway", null]]);
    });

    it("saves an address of your own only when it can be a gateway, and says what is wrong when it cannot", () => {
        render(() => <CloudGateway />);
        fireEvent.click(screen.getByRole("radio", { name: "Your own" }));
        expect(written).toEqual([]);
        const input = screen.getByLabelText("Gateway address") as HTMLInputElement;
        const save = screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;
        expect(save.disabled).toBe(true);
        fireEvent.input(input, { target: { value: "http://gateway.example.org" } });
        expect(save.disabled).toBe(true);
        expect(screen.getByRole("alert").textContent).toContain("https");
        fireEvent.input(input, { target: { value: "https://gateway.example.org" } });
        expect(save.disabled).toBe(false);
        fireEvent.click(save);
        expect(written).toEqual([["cloud:gateway", "https://gateway.example.org"]]);
    });

    it("follows the setting when it changes from elsewhere", () => {
        render(() => <CloudGateway />);
        expect((screen.getByRole("radio", { name: "Production" }) as HTMLInputElement).getAttribute("aria-checked")).toBe("true");
        setSaved({ "cloud:gateway": "https://gateway.example.org" });
        expect(screen.getByRole("radio", { name: "Your own" }).getAttribute("aria-checked")).toBe("true");
        expect((screen.getByLabelText("Gateway address") as HTMLInputElement).value).toBe("https://gateway.example.org");
        setSaved({ "cloud:gateway": "staging" });
        expect((screen.getByLabelText("Gateway address") as HTMLInputElement).value).toBe("https://muxbus.staging.agentmux.ai");
        setSaved({});
        expect(screen.getByRole("radio", { name: "Production" }).getAttribute("aria-checked")).toBe("true");
    });

    it("keeps the choice and the address being typed when another setting is saved", () => {
        render(() => <CloudGateway />);
        fireEvent.click(screen.getByRole("radio", { name: "Your own" }));
        fireEvent.input(screen.getByLabelText("Gateway address"), { target: { value: "https://gate" } });
        setSaved({ "term:fontsize": 14 });
        expect(screen.getByRole("radio", { name: "Your own" }).getAttribute("aria-checked")).toBe("true");
        expect((screen.getByLabelText("Gateway address") as HTMLInputElement).value).toBe("https://gate");
    });

    it("keeps an unsaved address when the gateway itself changes elsewhere, and follows again once saved", () => {
        setSaved({ "cloud:gateway": "https://one.example.org" });
        render(() => <CloudGateway />);
        const input = () => screen.getByLabelText("Gateway address") as HTMLInputElement;
        fireEvent.input(input(), { target: { value: "https://two.example.org " } });
        setSaved({ "cloud:gateway": "staging" });
        expect(input().value).toBe("https://two.example.org ");
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        setSaved({ "cloud:gateway": "https://two.example.org" });
        setSaved({ "cloud:gateway": "staging" });
        expect(input().value).toBe("https://muxbus.staging.agentmux.ai");
    });

    it("follows the first change away from a saved address nobody touched", () => {
        setSaved({ "cloud:gateway": "https://one.example.org" });
        render(() => <CloudGateway />);
        setSaved({ "cloud:gateway": "staging" });
        expect((screen.getByLabelText("Gateway address") as HTMLInputElement).value).toBe("https://muxbus.staging.agentmux.ai");
    });

    it("says when the setting names another gateway than the one in use", () => {
        setSaved({ "cloud:gateway": "staging" });
        setGateway({ label: "production", base: "https://muxbus.agentmux.ai", source: "default", pendingRestart: true });
        render(() => <CloudGateway />);
        expect(screen.getByRole("status").textContent).toContain("applies when AgentMux starts again");
    });
});
