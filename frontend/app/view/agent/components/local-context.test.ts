// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { LocalModel } from "@/types/rpc/LocalModel";
import { formatExactNumber } from "@/util/format-count";
import { contextMeterNote, contextShortfallText, isOllamaLoopback, servedContextTokens } from "./local-context";

const ollama = (contextTokens?: number): LocalModel => ({
    source: "ollama",
    id: "llama3.2:1b",
    baseUrl: "http://127.0.0.1:11434",
    ...(contextTokens == null ? {} : { contextTokens }),
});

describe("isOllamaLoopback", () => {
    it("is the loopback Ollama port, including a path", () => {
        expect(isOllamaLoopback("http://127.0.0.1:11434")).toBe(true);
        expect(isOllamaLoopback("  http://127.0.0.1:11434/v1  ")).toBe(true);
        expect(isOllamaLoopback("http://localhost:11434/")).toBe(true);
        expect(isOllamaLoopback("http://[::1]:11434")).toBe(true);
    });

    it("is not another host, scheme or port", () => {
        for (const url of ["", "not a url", "https://127.0.0.1:11434", "http://127.0.0.1", "http://127.0.0.1:11435", "http://example.com:11434"]) {
            expect(isOllamaLoopback(url)).toBe(false);
        }
    });
});

describe("servedContextTokens", () => {
    const base = "http://127.0.0.1:11434";

    it("is the context Ollama reported for that model", () => {
        expect(servedContextTokens([ollama(4096)], base, "llama3.2:1b")).toBe(4096);
    });

    it("is null when the model, the server or the report is not the one on this computer", () => {
        expect(servedContextTokens([ollama(4096)], base, "claude-opus-4-5")).toBeNull();
        expect(servedContextTokens([ollama(4096)], "http://127.0.0.1:1234", "llama3.2:1b")).toBeNull();
        expect(servedContextTokens([ollama()], base, "llama3.2:1b")).toBeNull();
        expect(servedContextTokens([{ source: "lmstudio", id: "llama3.2:1b", baseUrl: "http://127.0.0.1:1234", contextTokens: 4096 }], base, "llama3.2:1b")).toBeNull();
        expect(servedContextTokens([ollama(4096.5)], base, "llama3.2:1b")).toBeNull();
        expect(servedContextTokens([ollama(0)], base, "llama3.2:1b")).toBeNull();
        expect(servedContextTokens([ollama(100_000_001)], base, "llama3.2:1b")).toBeNull();
        expect(servedContextTokens([ollama(4096)], base, "")).toBeNull();
    });
});

describe("contextShortfallText", () => {
    it("names the served context and the startup instructions when they do not fit", () => {
        const text = contextShortfallText(4096, 40_000);
        expect(text).toBe(
            `This model's context is ${formatExactNumber(4096)} tokens. The startup instructions need about ${formatExactNumber(40_000)}.`,
        );
    });

    it("says nothing when they fit, or when either number is missing", () => {
        expect(contextShortfallText(131_072, 40_000)).toBeNull();
        expect(contextShortfallText(4096, 4096)).toBeNull();
        expect(contextShortfallText(null, 40_000)).toBeNull();
        expect(contextShortfallText(4096, null)).toBeNull();
        expect(contextShortfallText(4096, Number.NaN)).toBeNull();
    });
});

describe("contextMeterNote", () => {
    it("says the window is the one Ollama reported", () => {
        expect(contextMeterNote(4096)).toBe(`Window reported by Ollama for this model (${formatExactNumber(4096)} tokens).`);
    });
});
