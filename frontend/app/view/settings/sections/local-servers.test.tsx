// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Agents → Model servers of your own: the person adds a server by name and address; a bad address is said so and not written. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
let settings: Record<string, unknown> = {};
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { SetConfigCommand: (...args: unknown[]) => setConfig(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings }));

import { LocalServers } from "./local-servers";
import { addressProblem, draftProblem, nameProblem, sendsUnencrypted, serversOf } from "./local-servers-model";

const nameBox = () => screen.getByLabelText("Server name") as HTMLInputElement;
const addressBox = () => screen.getByLabelText("Server address") as HTMLInputElement;
const type = (box: HTMLInputElement, text: string) => fireEvent.input(box, { target: { value: text } });

afterEach(() => {
    cleanup();
    setConfig.mockReset();
    settings = {};
});

describe("the model servers of your own, in Settings", () => {
    it("adds a server with the name and address typed, keeping the ones already there", () => {
        settings = { "model:local_servers": [{ name: "first", url: "http://127.0.0.1:1234" }] };
        render(() => <LocalServers />);
        type(nameBox(), "studio");
        type(addressBox(), "http://127.0.0.1:11434");
        fireEvent.click(screen.getByRole("button", { name: "Add" }));
        expect(setConfig).toHaveBeenCalledWith({}, { "model:local_servers": [{ name: "first", url: "http://127.0.0.1:1234" }, { name: "studio", url: "http://127.0.0.1:11434" }] });
        expect(nameBox().value).toBe("");
    });

    it("says why an address is refused and writes nothing for it", () => {
        render(() => <LocalServers />);
        type(nameBox(), "cloud");
        type(addressBox(), "http://8.8.8.8:11434");
        expect(screen.getByRole("alert").textContent).toContain("private network");
        expect((screen.getByRole("button", { name: "Add" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.keyDown(addressBox(), { key: "Enter" });
        expect(setConfig).not.toHaveBeenCalled();
    });

    it("says the whole conversation goes to the address, and that plain http to another computer is not encrypted", () => {
        const lan = ["192", "168", "1", "20"].join(".");
        render(() => <LocalServers />);
        expect(screen.getByText(/Everything an agent on this server says and reads goes to this address/)).toBeTruthy();
        expect(screen.queryByText(/travels unencrypted/)).toBeNull();
        type(nameBox(), "box");
        type(addressBox(), "http://127.0.0.1:11434");
        expect(screen.queryByText(/travels unencrypted/)).toBeNull();
        type(addressBox(), `http://${lan}:11434`);
        expect(screen.getByText(/travels unencrypted/)).toBeTruthy();
        type(addressBox(), `https://${lan}:11434`);
        expect(screen.queryByText(/travels unencrypted/)).toBeNull();
    });

    it("removes a server and keeps the rest", () => {
        settings = { "model:local_servers": [{ name: "first", url: "http://127.0.0.1:1234" }, { name: "second", url: "http://127.0.0.1:11434" }] };
        render(() => <LocalServers />);
        fireEvent.click(screen.getByRole("button", { name: "Remove first" }));
        expect(setConfig).toHaveBeenCalledWith({}, { "model:local_servers": [{ name: "second", url: "http://127.0.0.1:11434" }] });
    });
});

describe("what a new server is checked for", () => {
    it("takes an address on this computer or a private network and names the rest", () => {
        const lan = ["192", "168", "1", "20"].join(".");
        for (const ok of ["http://127.0.0.1:11434", `http://${lan}:11434`, "https://[::1]:8443", "http://gpu-box.local:11434", "http://[fd12::1]:80"]) expect(addressProblem(ok), ok).toBeNull();
        for (const bad of ["http://8.8.8.8", "http://169.254.169.254/latest", "http://[fe80::1]", "ftp://127.0.0.1", "not an address", "http://user@127.0.0.1", "http://127.0.0.1/?k=1"]) expect(addressProblem(bad), bad).not.toBeNull();
    });

    it("refuses a Tailscale address by name, and knows which addresses send unencrypted", () => {
        expect(addressProblem("http://100.101.102.103:11434")).toContain("Tailscale");
        expect(addressProblem("http://100.63.0.1")).toContain("private network");
        expect(sendsUnencrypted("http://localhost:11434")).toBe(false);
        expect(sendsUnencrypted("http://127.0.0.1:1")).toBe(false);
        expect(sendsUnencrypted("http://[::1]:1")).toBe(false);
        expect(sendsUnencrypted("http://gpu-box.local:11434")).toBe(true);
        expect(sendsUnencrypted("https://gpu-box.local:11434")).toBe(false);
        expect(sendsUnencrypted("nonsense")).toBe(false);
    });

    it("takes a name of lower-case words and digits and refuses a taken one", () => {
        const have = [{ name: "studio", url: "http://127.0.0.1:1" }];
        expect(nameProblem("gpu-box-2", have)).toBeNull();
        for (const bad of ["", "Studio", "a--b", "-a", "has space", "x".repeat(33), "studio"]) expect(nameProblem(bad, have), bad).not.toBeNull();
        expect(draftProblem("", "", have)).toBeNull();
        expect(draftProblem("a", "http://127.0.0.1:1", Array.from({ length: 8 }, (_, i) => ({ name: `s${i}`, url: "http://127.0.0.1:1" })))).toContain("Up to 8");
    });

    it("reads a saved value that is not a list as no servers", () => {
        expect(serversOf(undefined)).toEqual([]);
        expect(serversOf("http://127.0.0.1")).toEqual([]);
        expect(serversOf([{ name: "a", url: "http://127.0.0.1:1" }, { name: 3 }, null])).toEqual([{ name: "a", url: "http://127.0.0.1:1" }]);
    });
});
