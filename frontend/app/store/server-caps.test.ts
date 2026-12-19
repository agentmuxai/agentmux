// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { accountSignInOffered, serverCap, serverCapIs, serverCapOn, serverKind } from "./server-caps";
import { noteSrvConnectionOpened, noteSrvInfoMessage, onSrvInfo, UI_VERSION } from "./srv-info";

describe("server capabilities", () => {
    it("knows what srv reported and asks by capability id", () => {
        onSrvInfo({
            version: UI_VERSION,
            serverKind: "web",
            caps: { "account.sign_in": "given-by-host", "relay.connect": "no", "update.self_apply": "no", vault: "yes" },
        });
        expect(serverKind()).toBe("web");
        expect(serverCap("account.sign_in")).toBe("given-by-host");
        expect(serverCapIs("account.sign_in", "given-by-host")).toBe(true);
        expect(serverCapIs("account.sign_in", "offered")).toBe(false);
        expect(serverCapOn("vault")).toBe(true);
        expect(serverCapOn("relay.connect")).toBe(false);
        expect(accountSignInOffered()).toBe(false);
    });

    it("knows nothing from a srv that predates the table, and stays quiet instead of guessing", () => {
        onSrvInfo({ version: UI_VERSION });
        expect(serverKind()).toBeNull();
        expect(serverCap("account.sign_in")).toBeUndefined();
        expect(serverCapOn("vault")).toBe(false);
        expect(serverCapIs("account.sign_in", "offered")).toBe(false);
        expect(accountSignInOffered()).toBe(true);
    });

    it("takes a kind it knows and no other", () => {
        onSrvInfo({ version: UI_VERSION, serverKind: "cloud" });
        expect(serverKind()).toBeNull();
        onSrvInfo({ version: UI_VERSION, serverKind: "headless", caps: { "lan.discovery": "asked-at-setup" } });
        expect(serverKind()).toBe("headless");
    });

    it("knows nothing of a new connection until its own srvinfo arrives, and then what that srv says", () => {
        onSrvInfo({ version: UI_VERSION, serverKind: "desktop", caps: { "relay.connect": "yes" } });
        expect(serverCapOn("relay.connect")).toBe(true);
        // A reconnect that may reach a different srv: the last answer is still held, but is not this connection's.
        noteSrvConnectionOpened();
        expect(serverCapOn("relay.connect")).toBe(false);
        expect(serverCap("relay.connect")).toBeUndefined();
        expect(serverKind()).toBeNull();
        onSrvInfo({ version: UI_VERSION, serverKind: "web", caps: { "relay.connect": "no" } });
        expect(serverKind()).toBe("web");
        expect(serverCapOn("relay.connect")).toBe(false);
        expect(serverCap("relay.connect")).toBe("no");
    });

    it("drops what an earlier srv said when a connection reaches one that sends no srvinfo", () => {
        onSrvInfo({ version: UI_VERSION, serverKind: "desktop", caps: { vault: "yes" } });
        expect(serverCapOn("vault")).toBe(true);
        // A reply with no srvinfo before it: the srv is from before `srvinfo` (srv-info.ts noteSrvInfoMessage).
        noteSrvInfoMessage({ resid: "r1", command: "rpcresponse" });
        expect(serverCap("vault")).toBeUndefined();
        expect(serverKind()).toBeNull();
    });
});
