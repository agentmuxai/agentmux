// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { userCodeOf, withUserCode } from "./device-code";

describe("a device code travels on the sign-in link", () => {
    it("adds the code as user_code, with ? or & as the link needs, and never twice", () => {
        expect(withUserCode("https://github.com/login/device", "ABCD-1234")).toBe("https://github.com/login/device?user_code=ABCD-1234");
        expect(withUserCode("https://x.test/device?a=1", "ABCD-1234")).toBe("https://x.test/device?a=1&user_code=ABCD-1234");
        expect(withUserCode("https://x.test/device?user_code=ABCD-1234", "ABCD-1234")).toBe("https://x.test/device?user_code=ABCD-1234");
        expect(withUserCode("https://x.test/device", undefined)).toBe("https://x.test/device");
    });

    it("reads the code back off a link, and says none for a link without one", () => {
        expect(userCodeOf("https://github.com/login/device?user_code=ABCD-1234")).toBe("ABCD-1234");
        expect(userCodeOf(withUserCode("https://x.test/d", "WXYZ-0987"))).toBe("WXYZ-0987");
        expect(userCodeOf("https://claude.ai/oauth/authorize?z=1")).toBeUndefined();
        // Muse's device link carries the code as `code`; Claude's `code=true` is not a device code.
        expect(userCodeOf("https://auth.meta.com/oauth/device/?code=ABCD1234")).toBe("ABCD1234");
        expect(userCodeOf("https://claude.com/cai/oauth/authorize?code=true&client_id=x")).toBeUndefined();
        expect(userCodeOf("not a url")).toBeUndefined();
        expect(userCodeOf(null)).toBeUndefined();
    });
});
