// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const sent = vi.hoisted(() => vi.fn((_client: unknown, _data: { id: string; answer: string }) => Promise.resolve()));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SigninOfferAnswerCommand: sent } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/agent-names", () => ({ agentDisplayName: (a: string) => a, followAgentNames: () => {} }));

import { BrowserSigninOffer, SETTLE_MS } from "./browser-signin-offer";

const strip = (id: string) => ({ "browser:signin_offer": { id, origin: "https://shop.example", user: "al***", update: true, saved: false, unconfirmed: true } });

let host: HTMLDivElement;
let dispose: () => void;
const [meta, setMeta] = createSignal<Record<string, unknown>>({});
const [covered, setCovered] = createSignal(false);
const press = () => host.querySelector<HTMLButtonElement>("button")!.click();
const answered = () => sent.mock.calls.map(([, data]) => data.id);

beforeEach(() => {
    vi.useFakeTimers();
    sent.mockClear();
    setCovered(false);
    setMeta(strip("first"));
    host = document.body.appendChild(document.createElement("div"));
    dispose = render(() => <BrowserSigninOffer blockId="b" meta={meta} covered={covered} />, host);
});

afterEach(() => {
    dispose();
    host.remove();
    vi.useRealTimers();
});

it("takes no click in the first moment after a question comes up, and then does", () => {
    press();
    vi.advanceTimersByTime(SETTLE_MS - 1);
    press();
    expect(answered()).toEqual([]);
    vi.advanceTimersByTime(1);
    press();
    expect(answered()).toEqual(["first"]);
});

it("starts that moment again for the next question, and when a banner over it goes", () => {
    vi.advanceTimersByTime(SETTLE_MS);
    press();
    setMeta(strip("second"));
    press();
    expect(answered()).toEqual(["first"]);
    vi.advanceTimersByTime(SETTLE_MS);
    setCovered(true);
    setCovered(false);
    press();
    expect(answered()).toEqual(["first"]);
    vi.advanceTimersByTime(SETTLE_MS);
    press();
    expect(answered()).toEqual(["first", "second"]);
});

it("shows why an answer failed under its own question only", async () => {
    sent.mockRejectedValueOnce(new Error("the Vault is locked"));
    vi.advanceTimersByTime(SETTLE_MS);
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(host.querySelector("[role=alert]")?.textContent).toContain("the Vault is locked");
    setMeta(strip("second"));
    expect(host.querySelector("[role=alert]")).toBeNull();
});

it("takes a click while the pane's title keeps changing", () => {
    for (let at = 0; at < SETTLE_MS; at += SETTLE_MS / 2) {
        setMeta({ ...strip("first"), title: `${at}` });
        vi.advanceTimersByTime(SETTLE_MS / 2);
    }
    setMeta({ ...strip("first"), title: "again" });
    press();
    expect(answered()).toEqual(["first"]);
});

it("keeps saying why an answer failed while the pane's title changes", async () => {
    sent.mockRejectedValueOnce(new Error("the Vault is locked"));
    vi.advanceTimersByTime(SETTLE_MS);
    press();
    await vi.advanceTimersByTimeAsync(0);
    setMeta({ ...strip("first"), title: "another" });
    expect(host.querySelector("[role=alert]")?.textContent).toContain("the Vault is locked");
});
