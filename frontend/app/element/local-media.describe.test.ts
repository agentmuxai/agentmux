// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { describeMediaError } from "./local-media";

const media = (code: number, message = "") => ({ error: { code, message } }) as unknown as HTMLMediaElement;

describe("describeMediaError", () => {
    it("names a missing codec for an unsupported source", () => {
        expect(describeMediaError(media(4, "MEDIA_ELEMENT_ERROR: Format error"))).toContain("missing/disabled codec");
    });

    it("says the page's policy refused the address, not a codec, when Chromium rejects the URL", () => {
        const text = describeMediaError(media(4, "MEDIA_ELEMENT_ERROR: Media load rejected by URL safety check"));
        expect(text).toContain("security policy");
        expect(text).toContain("not a codec problem");
        expect(text).not.toContain("missing/disabled codec");
        expect(text).toContain("Media load rejected by URL safety check");
    });

    it("keeps the code name for the other errors and has a line for no error at all", () => {
        expect(describeMediaError(media(3))).toBe("MEDIA_ERR_DECODE");
        expect(describeMediaError(media(2, "x"))).toBe("MEDIA_ERR_NETWORK: x");
        expect(describeMediaError(undefined)).toBe("unknown error");
    });
});
