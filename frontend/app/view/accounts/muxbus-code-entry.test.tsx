// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { t } from "@/app/i18n/i18n";
import type { MuxBusController } from "./AgentMuxConnectPanel";
import { MuxBusCodeEntry } from "./muxbus-code-entry";

afterEach(cleanup);

describe("the sign-in code field", () => {
    it("does not bring a code back with the next sign-in", () => {
        const [wanted, setWanted] = createSignal(true);
        const muxbus = { codeWanted: wanted, canUseCodeInstead: () => false, submitCode: vi.fn() };
        render(() => <MuxBusCodeEntry muxbus={muxbus as unknown as MuxBusController} />);
        const field = () => screen.getByRole<HTMLInputElement>("textbox", { name: t("signin.code.label") });
        fireEvent.input(field(), { target: { value: "an-old-code" } });
        setWanted(false);
        setWanted(true);
        expect(field().value).toBe("");
    });
});
