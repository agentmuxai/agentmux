// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The harness's configuration: the products file with its terms gate, the profiles, the hosts. A product cannot be run until
// its terms have been read, and cannot be published unless a person has said so. The terms records hold a status, a date and
// source addresses only; the reading itself is in the spec (section 7).

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

/** The folder the shipped configuration is in. */
export const CONFIG_DIR = join(here, "..", "config");

export const TERMS_STATUSES = ["allowed", "allowed-with-conditions", "restricted", "unread"];
export const INCLUDE_LEVELS = ["measure", "load-and-idle-only", "control", "excluded"];
export const OSES = ["windows", "macos", "linux"];

const RUNNABLE = new Set(["allowed", "allowed-with-conditions"]);
const SHORT = 300;

const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));

/** The problems with a product entry, as strings; empty when it is well formed. */
export function productProblems(p) {
    const at = `product ${p?.id ?? "?"}`;
    const out = [];
    const need = (ok, what) => ok || out.push(`${at}: ${what}`);
    need(typeof p.id === "string" && /^[a-z0-9][a-z0-9-]*$/.test(p.id), "id must be lower-case letters, digits and dashes");
    need(typeof p.adapter === "string" && /^[a-z0-9][a-z0-9-]*$/.test(p.adapter), "adapter must name a file in adapters/");
    need(["desktop", "cli"].includes(p.kind), "kind must be desktop or cli");
    need(typeof p.client === "string" && p.client.length > 0, "client is required");
    need(Array.isArray(p.platforms) && p.platforms.length > 0 && p.platforms.every((o) => OSES.includes(o)), "platforms must list windows, macos or linux");
    need(INCLUDE_LEVELS.includes(p.include), `include must be one of ${INCLUDE_LEVELS.join(", ")}`);
    need(typeof p.pin === "string" && p.pin.length > 0, "pin must be \"latest\" or a version");
    need(typeof p.publish === "boolean", "publish must be true or false");
    const t = p.terms;
    need(t && TERMS_STATUSES.includes(t.status), `terms.status must be one of ${TERMS_STATUSES.join(", ")}`);
    if (t && TERMS_STATUSES.includes(t.status)) {
        need(Array.isArray(t.sources), "terms.sources must be a list of addresses");
        need((t.sources ?? []).every((s) => /^https?:\/\//.test(s)), "terms.sources must be web addresses");
        need(t.status === "unread" ? t.reviewedOn == null : /^\d{4}-\d{2}-\d{2}$/.test(t.reviewedOn ?? ""), t.status === "unread" ? "an unread product has no reviewedOn" : "terms.reviewedOn must be a date");
        need((t.conditions ?? []).every((c) => typeof c === "string" && c.length <= SHORT), `each terms condition is a sentence of at most ${SHORT} characters (the reading and quotations stay in the spec)`);
        need(!(t.conditions ?? []).some((c) => /["“”]/.test(c)), "terms conditions hold no quotation marks: a clause is not quoted in the configuration");
        need(t.status !== "allowed-with-conditions" || (t.conditions ?? []).length > 0, "allowed-with-conditions needs its conditions");
    }
    if (p.publish === true) need(RUNNABLE.has(t?.status), "publish needs terms that allow a run");
    if (p.include === "excluded") need(typeof p.reason === "string" && p.reason.length > 0, "an excluded product needs its reason");
    return out;
}

/** Reads `products.json`, throwing with every problem when it is not well formed or an id repeats. */
export function loadProducts(path = join(CONFIG_DIR, "products.json")) {
    const doc = readJson(path);
    if (!Array.isArray(doc.products)) throw new Error("products file is not valid:\n  products must be an array");
    const problems = doc.products.flatMap(productProblems);
    const ids = doc.products.map((p) => p.id);
    for (const id of new Set(ids.filter((x, i) => ids.indexOf(x) !== i))) problems.push(`product ${id}: appears more than once`);
    if (problems.length) throw new Error(`products file is not valid:\n  ${problems.join("\n  ")}`);
    return doc.products;
}

/** Reads `profiles.json`: `{ name: { first, cold, warm, memoryPasses, growth, growthMinutes, capMinutes } }`. */
export function loadProfiles(path = join(CONFIG_DIR, "profiles.json")) {
    const { profiles } = readJson(path);
    for (const [name, p] of Object.entries(profiles)) {
        for (const k of ["first", "cold", "warm", "memoryPasses", "capMinutes"]) {
            if (!Number.isInteger(p[k]) || p[k] < 0) throw new Error(`profile ${name}: ${k} must be a whole number, 0 or more`);
        }
        if (p.capMinutes < 1) throw new Error(`profile ${name}: capMinutes must be at least 1`);
        if (typeof p.growth !== "boolean") throw new Error(`profile ${name}: growth must be true or false`);
        const minutes = p.growthMinutes;
        if (minutes !== undefined && (!Number.isInteger(minutes) || minutes < 0)) throw new Error(`profile ${name}: growthMinutes must be a whole number, 0 or more`);
        if (p.growth && minutes === undefined) throw new Error(`profile ${name}: growthMinutes is required when growth is true`);
    }
    return profiles;
}

/** Reads a hosts file (a copy of `hosts.example.json`), checking each entry. */
export function loadHosts(path) {
    const { hosts } = readJson(path);
    const seen = new Set();
    for (const h of hosts) {
        if (!/^[a-z0-9][a-z0-9-]*$/.test(h.id ?? "")) throw new Error(`host id ${JSON.stringify(h.id)} must be lower-case letters, digits and dashes`);
        if (seen.has(h.id)) throw new Error(`host ${h.id} appears more than once`);
        seen.add(h.id);
        if (!OSES.includes(h.os)) throw new Error(`host ${h.id}: os must be windows, macos or linux`);
        if (typeof h.custodian !== "string" || !h.custodian) throw new Error(`host ${h.id}: custodian is required (who is told before a run)`);
        if (h.coldCommand !== undefined && !(Array.isArray(h.coldCommand) && h.coldCommand.length > 0 && h.coldCommand.every((a) => typeof a === "string"))) throw new Error(`host ${h.id}: coldCommand is a program and its arguments, as a list of strings`);
    }
    return hosts;
}

/**
 * Why `product` may not be used for `purpose` ("run" or "publish"), or null when it may.
 * A run needs terms that were read and allow it, and a product that is not excluded; a publication also needs the
 * product's own `publish` flag, set by a person.
 */
export function refusal(product, purpose) {
    const status = product.terms.status;
    if (status === "unread") return `${product.id}: its terms have not been read; a person reads them before it is run or published`;
    if (status === "restricted") return `${product.id}: its terms restrict benchmarking; only with the owner's written permission`;
    if (product.include === "excluded") return `${product.id}: excluded (${product.reason})`;
    if (purpose === "publish" && product.publish !== true) return `${product.id}: not cleared for publication (publish is false)`;
    return null;
}

/** `product` itself when it may be used for `purpose`; throws with the reason when it may not. */
export function gate(product, purpose) {
    const why = refusal(product, purpose);
    if (why) throw new Error(why);
    return product;
}

/**
 * The products a run on `os` measures, and those it skips with the reason (not on that platform, a control,
 * excluded, terms). A product that is skipped is never silently missing: the reasons go in the run report.
 */
export function plan(products, os) {
    const run = [];
    const skipped = [];
    for (const p of products) {
        const why = refusal(p, "run") ?? (p.platforms.includes(os) ? null : `${p.id}: not available natively on ${os}`);
        if (why) skipped.push({ id: p.id, reason: why });
        else run.push(p);
    }
    return { run, skipped };
}

/** A short hash of the configuration files' contents, written into every run so a result names the config that made it. */
export function configHash(...paths) {
    const h = createHash("sha256");
    for (const p of paths) h.update(JSON.stringify(readJson(p)));
    return h.digest("hex").slice(0, 16);
}
