// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import type { MuxBusGatewayStatus } from "@/types/rpc/MuxBusGatewayStatus";
import { gatewayLine, gatewayNotice, gatewaySettingValue, gatewayTextProblem } from "./muxbus-gateway";

const status = (over: Partial<MuxBusGatewayStatus>): MuxBusGatewayStatus => ({
    label: "production",
    base: "https://muxbus.agentmux.ai",
    source: "default",
    pendingRestart: false,
    ...over,
});

describe("the gateway the status bar and Settings name", () => {
    it("says nothing for production with nothing pending, and always names another gateway", () => {
        expect(gatewayNotice(undefined)).toBeNull();
        expect(gatewayNotice(status({}))).toBeNull();
        const staging = gatewayNotice(status({ label: "staging", base: "https://muxbus.staging.agentmux.ai", source: "setting" }));
        expect(staging?.label).toBe("Cloud: staging");
        expect(staging?.tip).toContain("https://muxbus.staging.agentmux.ai");
        expect(staging?.warn).toBe(false);
        const own = gatewayNotice(status({ label: "gateway.example.org", base: "https://gateway.example.org", source: "setting" }));
        expect(own?.label).toBe("Cloud: gateway.example.org");
    });

    it("says where the gateway came from, and that the environment variable wins over Settings", () => {
        const env = gatewayNotice(status({ label: "127.0.0.1:3100", base: "http://127.0.0.1:3100", source: "environment variable" }));
        expect(env?.tip).toContain("environment variable");
        expect(env?.tip).toContain("wins over Settings");
    });

    it("says a channel is signed out when its cloud state belongs to another gateway, with the reason it was given", () => {
        const said = gatewayNotice(status({ label: "staging", source: "setting" }), { reason: "belongs to production" });
        expect(said?.warn).toBe(true);
        expect(said?.tip).toBe("belongs to production");
        expect(gatewayNotice(status({}), { reason: "belongs to staging" })?.warn).toBe(true);
        expect(gatewayNotice(undefined, { reason: "x" })).toBeNull();
    });

    it("warns when the setting names another gateway than the one in use, and when it is refused", () => {
        const pendingOnProduction = gatewayNotice(status({ pendingRestart: true }));
        expect(pendingOnProduction).toMatchObject({ label: "Cloud gateway changes on restart", warn: true });
        const pendingOnStaging = gatewayNotice(status({ label: "staging", pendingRestart: true, source: "setting" }));
        expect(pendingOnStaging?.tip).toContain("applies when AgentMux starts again");
        const refused = gatewayNotice(status({ refused: "a gateway of your own must be an https address" }));
        expect(refused).toMatchObject({ label: "Cloud gateway setting refused", warn: true });
        expect(refused?.tip).toContain("https address");
    });

    it("writes the setting's line: what is in use, where it came from, what waits", () => {
        expect(gatewayLine(undefined)).toBe("Loading…");
        expect(gatewayLine(status({}))).toBe("In use: production (the default).");
        expect(gatewayLine(status({ label: "staging", source: "setting", pendingRestart: true }))).toContain("applies when AgentMux starts again");
        expect(gatewayLine(status({ refused: "no" }))).toContain("The setting is not used: no.");
    });

    it("keeps production as the absent setting and checks what is typed before it is saved", () => {
        for (const text of ["", "  ", "production", "Production"]) expect(gatewaySettingValue(text)).toBeNull();
        expect(gatewaySettingValue(" staging ")).toBe("staging");
        expect(gatewaySettingValue("https://gateway.example.org")).toBe("https://gateway.example.org");
        for (const ok of ["", "production", "staging", "https://gateway.example.org", "https://gateway.example.org/"]) expect(gatewayTextProblem(ok)).toBeNull();
        for (const bad of ["gateway.example.org", "http://gateway.example.org", "https://gateway.example.org:8443", "https://u:p@gateway.example.org", "https://gateway.example.org/path", "https://gateway.example.org/?a=1", "https://203.0.113.5", "https://[::1]"]) {
            expect(gatewayTextProblem(bad), bad).not.toBeNull();
        }
    });
});
