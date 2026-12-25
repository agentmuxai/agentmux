// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { isValidQuietHours } from "./notifications-quiet-hours";

describe("quiet hours text validation", () => {
    it.each(["22:00-08:00", " 12:00 - 13:30 ", "9:05-10:00", "22:00-8:00"])("accepts srv's HH:MM-HH:MM form: %j", (text) => {
        expect(isValidQuietHours(text)).toBe(true);
    });

    it.each([
        "10pm-7am",
        "22-8",
        "nonsense",
        "25:00-08:00",
        "22:60-08:00",
        "22:00-08:00-09:00",
        "09:00-09:00",
    ])("rejects a value srv would ignore or treat as off: %j", (text) => {
        expect(isValidQuietHours(text)).toBe(false);
    });
});
