// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { describe, expect, it } from "vitest";
import { PROVIDERS } from "../providers";
import { fitChipLabel, unknownAccount } from "./account-unknown";

describe("the unknown-address chip", () => {
    it("names every harness, and never leaves one without a label", () => {
        expect(unknownAccount("muse").label).toBe("Muse account (email unknown)");
        expect(unknownAccount("agy").label).toBe("Antigravity account (email unknown)");
        expect(unknownAccount("grok").why).toContain("Grok has not told AgentMux which address");
        expect(unknownAccount(undefined).label).toBe("Account (email unknown)");
        for (const id of Object.keys(PROVIDERS)) expect(unknownAccount(id).label).not.toContain(`${id} account`);
    });

    it("keeps the whole label when it fits, else gives way to a short statement, then to the name, before cutting", () => {
        const long = unknownAccount("muse")!.label;
        expect(fitChipLabel(long, 40, "muse")).toBe(long);
        expect(fitChipLabel(long, 15, "muse")).toBe("Muse (no email)");
        // The short statement does not fit: the name alone, whole, not half a sentence.
        expect(fitChipLabel(long, 12, "muse")).toBe("Muse");
        expect(fitChipLabel(long, 4, "muse")).toBe("Muse");
        // Not even the name fits: it is cut, as any label is.
        expect(fitChipLabel(long, 3, "muse")).toBe("Mu…");
    });

    it("gives Copilot its name, not 'Copilot (no em…', in the 102px chip", () => {
        const long = unknownAccount("copilot")!.label;
        expect(fitChipLabel(long, 18, "copilot")).toBe("Copilot (no email)");
        expect(fitChipLabel(long, 17, "copilot")).toBe("Copilot");
        expect(fitChipLabel(long, 14, "copilot")).toBe("Copilot");
    });

    it("takes the short statement from the strings, not from the code", () => {
        expect(t("composerStrip.accountUnknownShort", { provider: "Grok" })).toBe("Grok (no email)");
    });

    it("cuts an address in the middle as before", () => {
        expect(fitChipLabel("taylor.m@mail.dev", 15, "muse")).toBe("taylo…@mail.dev");
        expect(fitChipLabel("taylor.m@mail.dev", 15, "claude")).toBe("taylo…@mail.dev");
    });
});
