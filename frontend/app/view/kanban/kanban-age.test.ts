// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The words on a Kanban card's age tooltip: the age in one unit, singular or plural, and when it moved. */

import { describe, expect, it } from "vitest";
import { ageInWords, cardAgeTip, movedAtText } from "./kanban-age";

const S = 1000;
const M = 60 * S;
const H = 60 * M;
const D = 24 * H;

describe("ageInWords", () => {
    it("uses the unit the short label uses, and the singular for one", () => {
        expect(ageInWords(S)).toBe("1 second");
        expect(ageInWords(59 * S)).toBe("59 seconds");
        expect(ageInWords(M)).toBe("1 minute");
        expect(ageInWords(59 * M)).toBe("59 minutes");
        expect(ageInWords(H)).toBe("1 hour");
        expect(ageInWords(47 * H)).toBe("47 hours");
        expect(ageInWords(48 * H)).toBe("2 days");
        expect(ageInWords(13 * D)).toBe("13 days");
        expect(ageInWords(14 * D)).toBe("2 weeks");
        expect(ageInWords(51 * D)).toBe("7 weeks");
    });
});

describe("cardAgeTip", () => {
    const now = new Date(2026, 11, 12, 6, 0).getTime();

    it("says how long ago and when, without the year in this year", () => {
        const at = new Date(2026, 11, 4, 15, 12).getTime();
        const tip = cardAgeTip(at, now);
        expect(tip).toMatch(/^Last moved 7 days ago, /);
        expect(tip).toContain("Dec");
        expect(tip).not.toContain("2026");
    });

    it("names the year when the move was in another one", () => {
        expect(movedAtText(new Date(2025, 11, 30, 9, 5).getTime(), now)).toContain("2025");
    });

    it("never reads a negative age", () => {
        expect(cardAgeTip(now + 5 * M, now)).toMatch(/^Last moved 0 seconds ago, /);
    });
});
