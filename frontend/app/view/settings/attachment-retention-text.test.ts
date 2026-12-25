// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the settings file says about how long attachments are kept: only a file never sent is removed by age. */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

describe("the text of attachments:retentiondays", () => {
    const schema = JSON.parse(readFileSync(resolve(__dirname, "../../../../schema/settings.json"), "utf8"));
    const text: string = schema.$defs.SettingsType.properties["attachments:retentiondays"].description;

    it("does not promise that a file goes so many days after its last use", () => {
        expect(text).not.toMatch(/after last use/);
        expect(text).toContain("A file that was sent is not removed by age");
    });
});
