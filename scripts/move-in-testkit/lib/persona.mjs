// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Persona definitions: the persona's voice/background markdown and its decision sheet (fixed choices and
// scripted beats). Variants extend a base persona's policy with overrides (for example `decline-memory`).

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const PERSONA_DIR = path.join(HERE, "..", "personas");

export function variantFile(persona, variant = "default") {
    if (!variant || variant === "default") return path.join(PERSONA_DIR, `${persona}.policy.json`);
    return path.join(PERSONA_DIR, `${persona}.${variant}.policy.json`);
}

function mergePolicy(base, variant) {
    if (!variant) return { ...base };
    const out = { ...base, ...variant };
    out.folders = { ...(base.folders ?? {}), ...(variant.folders ?? {}) };
    out.memory = { ...(base.memory ?? {}), ...(variant.memory ?? {}) };
    out.cardAnswers = { ...(base.cardAnswers ?? {}), ...(variant.cardAnswers ?? {}) };
    out.agentNames = { ...(base.agentNames ?? {}), ...(variant.agentNames ?? {}) };
    out.beats = variant.beats ?? base.beats ?? [];
    out.variant = variant.id ?? null;
    return out;
}

export function loadPersonaPolicy(persona, variant = "default") {
    const baseFile = path.join(PERSONA_DIR, `${persona}.policy.json`);
    if (!fs.existsSync(baseFile)) throw new Error(`no persona policy for ${persona}: ${baseFile}`);
    const base = JSON.parse(fs.readFileSync(baseFile, "utf8"));
    if (!variant || variant === "default") return { ...base, variant: "default" };
    const file = variantFile(persona, variant);
    if (!fs.existsSync(file)) throw new Error(`no persona variant ${variant} for ${persona}: ${file}`);
    const override = JSON.parse(fs.readFileSync(file, "utf8"));
    if (override.extends && override.extends !== persona) {
        throw new Error(`variant ${variant} for ${persona} extends ${override.extends}`);
    }
    return mergePolicy(base, override);
}

export function loadPersonaText(persona) {
    const file = path.join(PERSONA_DIR, `${persona}.md`);
    if (!fs.existsSync(file)) throw new Error(`no persona file for ${persona}: ${file}`);
    return fs.readFileSync(file, "utf8");
}

export function listPersonas() {
    return fs
        .readdirSync(PERSONA_DIR)
        .filter((name) => name.endsWith(".md"))
        .map((name) => name.slice(0, -3));
}
