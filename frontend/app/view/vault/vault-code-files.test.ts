// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { isKeyFile, isProtectedBackup } from "./vault-code-files";

describe("which files Add one-time code reads as text", () => {
    it("takes text and JSON files by name or type, and leaves pictures and other files out", () => {
        expect(isKeyFile({ name: "backup.json", type: "" })).toBe(true);
        expect(isKeyFile({ name: "ente.TXT", type: "" })).toBe(true);
        expect(isKeyFile({ name: "export", type: "application/json" })).toBe(true);
        expect(isKeyFile({ name: "links", type: "text/plain" })).toBe(true);
        expect(isKeyFile({ name: "shot.png", type: "image/png" })).toBe(false);
        expect(isKeyFile({ name: "movie.mp4", type: "video/mp4" })).toBe(false);
    });
});

describe("which backups need their password", () => {
    it("an Aegis file with its database as one sealed string does, and one with the entries in the clear does not", () => {
        expect(isProtectedBackup('{"version":1,"header":{"slots":[]},"db":"c2VhbGVk"}')).toBe(true);
        expect(isProtectedBackup('{"version":1,"header":{"slots":null},"db":{"version":2,"entries":[]}}')).toBe(false);
    });

    it("a 2FAS file with no services in the clear does, and one that holds some does not", () => {
        expect(isProtectedBackup('{"services":[],"servicesEncrypted":"a:b:c"}')).toBe(true);
        expect(isProtectedBackup('{"servicesEncrypted":"a:b:c"}')).toBe(true);
        expect(isProtectedBackup('{"services":[{"name":"x","secret":"AAAA"}],"servicesEncrypted":"a:b:c"}')).toBe(false);
        expect(isProtectedBackup('{"services":[{"name":"x"}]}')).toBe(false);
    });

    it("links, keys, a byte order mark and anything that is not a JSON object do not", () => {
        expect(isProtectedBackup("otpauth://totp/A:a?secret=AAAAAAAA")).toBe(false);
        expect(isProtectedBackup("GEZDGNBVGY3TQOJQ")).toBe(false);
        expect(isProtectedBackup(String.fromCharCode(0xfeff) + '{"db":"c2VhbGVk"}')).toBe(true);
        expect(isProtectedBackup("")).toBe(false);
    });
});
