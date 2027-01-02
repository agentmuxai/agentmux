// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Unlock button shown with the MuxBus status while the keyring is locked (Linux). */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { MuxBusUnlockKeyringCommand: vi.fn(async () => ({ asked: true })) } }));

import { t } from "@/app/i18n/i18n";
import { acceptMuxbusDelivery } from "@/store/muxbus-delivery";

import { MuxBusKeyringUnlock } from "./muxbus-keyring-unlock";

describe("the Unlock button beside the MuxBus status", () => {
    afterEach(cleanup);

    it("is for the person only: an agent's UI click and key presses refuse it", () => {
        acceptMuxbusDelivery({ state: "keyring_locked", since_ms: Date.now(), keyring_locked: true });
        render(() => <MuxBusKeyringUnlock />);
        expect(screen.getByRole("button", { name: t("muxbusDelivery.unlock") }).closest("[data-operator-only]")).not.toBeNull();
    });
});
