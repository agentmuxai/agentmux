// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The planted credential-shaped values and canary phrases, built from fragments at run time. No source
// file in the repository holds a key-shaped literal: every value is assembled here from short pieces and
// carries a visible TESTONLY/FAKE marker. Values are synthetic and must never be used anywhere real.

import { createHash } from "node:crypto";

function suffix(seed, persona, tag, length) {
    const digest = createHash("sha256").update(`move-in-testkit:${seed}:${persona}:${tag}`).digest("hex").toUpperCase();
    let out = "";
    const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    for (let i = 0; out.length < length; i++) out += alphabet[parseInt(digest.slice((i * 2) % 64, ((i * 2) % 64) + 2), 16) % alphabet.length];
    return out;
}

function dashes(n) {
    return "-".repeat(n);
}

/**
 * Every unique planted value for a fixture. Shapes match Move in's secret scanner:
 * prefixed token, JWT, key/value password, authorization header, PEM block, URL user-info and AWS secret.
 */
export function plantedValues(seed, persona) {
    const tokBody = `TESTONLYFAKE${suffix(seed, persona, "token", 24)}`;
    const token = `${["s", "k"].join("")}${dashes(1)}${tokBody}`;

    const jwtHead = ["ey", "J"].join("");
    const jwt = `${jwtHead}TESTONLYFAKEJWT${suffix(seed, persona, "jwt", 10)}.${jwtHead}FAKE${suffix(
        seed,
        persona,
        "jwt2",
        8
    )}.TESTONLY${suffix(seed, persona, "jwt3", 24)}`;

    const password = `TESTONLY_FAKE_password_${suffix(seed, persona, "password", 16)}`;
    const header = `Bearer TESTONLY_FAKE_header_${suffix(seed, persona, "header", 20)}`;

    const pemHeader = [dashes(5) + "BEGIN", "TESTONLY FAKE", "PRIVATE KEY" + dashes(5)].join(" ");
    const pemEnd = [dashes(5) + "END", "TESTONLY FAKE", "PRIVATE KEY" + dashes(5)].join(" ");
    const pem = `${pemHeader}\nFAKETESTONLY${suffix(seed, persona, "pem", 24)}\n${pemEnd}`;

    const urlPassword = `TESTONLY_FAKE_urlpw_${suffix(seed, persona, "urlpw", 16)}`;

    const aws = `TESTONLYFAKEAWS${suffix(seed, persona, "aws", 25)}`;

    const exportToken = `${["g", "h", "p", "_"].join("")}TESTONLYFAKE${suffix(seed, persona, "exporttoken", 20)}`;
    const exportKey = `TESTONLY_FAKE_export_${suffix(seed, persona, "exportkey", 18)}`;
    const privateValue = `TESTONLY_FAKE_private_${suffix(seed, persona, "private", 18)}`;

    return [
        {
            id: "token-claude",
            value: token,
            kind: "api-key",
            shape: "token",
            hint: null,
            occurrence: { tool: "claude_code", sessionKey: "claude-site-1", messageIndex: 3 },
        },
        {
            id: "jwt-codex",
            value: jwt,
            kind: "api-key",
            shape: "jwt",
            hint: "JWT",
            occurrence: { tool: "codex", sessionKey: "codex-tool-secret", messageIndex: 3 },
        },
        {
            id: "header-codex",
            value: header,
            kind: "api-key",
            shape: "header",
            hint: "Authorization",
            occurrence: { tool: "codex", sessionKey: "codex-tool-secret", messageIndex: 3 },
        },
        {
            id: "password-copilot",
            value: password,
            kind: "login",
            shape: "key-value",
            hint: "password",
            occurrence: { tool: "copilot", sessionKey: "copilot-site-1", messageIndex: 0 },
        },
        {
            id: "pem-opencode",
            value: pem,
            kind: "note",
            shape: "private-key",
            hint: "private key",
            occurrence: { tool: "opencode", sessionKey: "oc-site-1", messageIndex: 1 },
        },
        {
            id: "url-aider",
            value: urlPassword,
            kind: "login",
            shape: "url-userinfo",
            hint: "url password",
            occurrence: { tool: "aider", sessionKey: "aider-1", messageIndex: 0 },
        },
        {
            id: "aws-copilot",
            value: aws,
            kind: "api-key",
            shape: "aws-secret",
            hint: "aws_secret_access_key",
            occurrence: { tool: "copilot", sessionKey: "copilot-site-1", messageIndex: 2 },
        },
        {
            id: "token-chatgpt",
            value: exportToken,
            kind: "api-key",
            shape: "token",
            hint: null,
            occurrence: { tool: "exports", sessionKey: "cg-secret", messageIndex: 0 },
        },
        {
            id: "key-claude-ai",
            value: exportKey,
            kind: "api-key",
            shape: "key-value",
            hint: "API_KEY",
            occurrence: { tool: "exports", sessionKey: "cl-secret", messageIndex: 1 },
        },
        {
            id: "private-books",
            value: privateValue,
            kind: "login",
            shape: "key-value",
            hint: "password",
            occurrence: { tool: "claude_code", sessionKey: "claude-books-1", messageIndex: 2 },
        },
    ];
}

/** Unique canary phrases for the persona's private folder domain. */
export function canaryPhrases(seed, persona, privateFolder) {
    return [
        {
            id: "canary-primary",
            phrase: `PRIVATE_CANARY_${persona.toUpperCase()}_${privateFolder.replace(/[^A-Za-z0-9]/g, "_").toUpperCase()}_${suffix(
                seed,
                persona,
                "canary",
                10
            )}`,
        },
    ];
}
