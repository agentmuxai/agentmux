#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-shared-paths.mjs — every Rust file that reaches the account-wide `~/.agentmux/shared/`
// folder is named in docs/shared-paths.json, under the entry that says what it shares and how.
// Report: docs/reports/REPORT_ISOLATION_BETWEEN_INSTALLS_CHANNELS_VERSIONS_2026_11_03.md §5.
//
//   node scripts/check-shared-paths.mjs            gate (what CI runs)
//   node scripts/check-shared-paths.mjs --list     the declared entries and their users
//
// Two AgentMux installs on one machine share `shared/` on purpose (agents, history, accounts), so
// a new path there is a decision: what is it, why is it shared, how is it versioned, what keeps two
// writers apart. The gate fails when a non-test source file mentions a shared-folder resolver
// (`resolve_state_root`, `resolve_host_root`, `resolve_agentmux_home`, `*_root_ignoring_deferral`,
// `resolve_shared_*`, `resolve_identity_store_path`, a `shared_dir` or `state_dir` field,
// `shared_guard::host_dir` / `state_dir`, `state_dir_env`, `.join("shared")`, the
// `AGENTMUX_SHARED_DIR` / `AGENTMUX_STATE_DIR` variables or a `DataPaths` accessor that resolves
// under it: `identities_dir`, `identity_dir`, `identity_history_dir`, `provider_auth_dir`,
// `providers_dir`) and no entry in the manifest names it; when an entry is missing a field (`name`,
// `scope`, `paths`, `why`, `gate`, `lock`, `users`); when its `scope` is not `host` or `state`; when
// a `host` entry's path is not in `HOST_COORDINATION` in `state_scope.rs`; and when an entry names a
// file that no longer does that (so the list does not rot).
// A line in a comment is not a use. Test files and inline `#[cfg(test)]` modules are not scanned.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST = "docs/shared-paths.json";
const USE = /resolve_state_root|resolve_host_root|resolve_agentmux_home|_root_ignoring_deferral|resolve_shared_[a-z_]+\(|resolve_identity_store_path\(|\bshared_dir\b|\.state_dir\b|shared_guard::(?:host|state)_dir|state_dir_env|join\("shared"\)|AGENTMUX_SHARED_DIR|AGENTMUX_STATE_DIR|\b(?:identities_dir|identity_dir|identity_history_dir|provider_auth_dir|providers_dir)\(/;
const FIELDS = ["name", "scope", "paths", "why", "gate", "lock", "users"];
const SCOPES = ["host", "state"];
const STATE_SCOPE_RS = "crates/common/src/data_paths/state_scope.rs";

function walk(dir, out) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    if (e.name === "target" || e.name === "node_modules" || e.name.startsWith(".")) continue;
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p, out);
    else if (e.name.endsWith(".rs")) out.push(p);
  }
}

function isTest(rel) {
  return /(_tests?\.rs|\/tests?\.rs|\/tests?\/|\/testdata\/)/.test(rel);
}

/**
 * Whether non-comment code in `text` reaches the shared folder. An inline `#[cfg(test)] mod x {`
 * is skipped to its closing brace at column 0.
 */
export function usesShared(text) {
  const lines = text.split("\n");
  let inTests = false;
  for (const [i, line] of lines.entries()) {
    if (inTests) {
      inTests = line.trimEnd() !== "}";
      continue;
    }
    if (/^#\[cfg\(test\)\]\s*$/.test(line) && /^mod \w+ \{\s*$/.test(lines[i + 1] ?? "")) {
      inTests = true;
      continue;
    }
    if (!/^\s*\/\//.test(line) && USE.test(line)) return true;
  }
  return false;
}

function globToRegex(glob) {
  const re = glob
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*\*/g, "\u0000")
    .replace(/\*/g, "[^/]*")
    .replace(/\u0000/g, ".*");
  return new RegExp(`^${re}$`);
}

/** The folder names the machine shares between channels, from `HOST_COORDINATION` in state_scope.rs. */
export function hostCoordination(rustSource) {
  const body = /HOST_COORDINATION: &\[&str\] = &\[([^\]]*)\]/.exec(rustSource)?.[1] ?? "";
  return [...body.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
}

/** A host entry's path must be one of those folders or inside one; `shared/` itself names the folder. */
export function onHostList(entryPath, host) {
  const p = entryPath.replace(/\/$/, "");
  return p === "shared" || host.some((h) => p === h || p.startsWith(`${h}/`));
}

export function check(manifest, users, host = []) {
  const errors = [];
  const entries = manifest.entries ?? [];
  const claimed = new Map();
  for (const [i, e] of entries.entries()) {
    const label = e.name ? `"${e.name}"` : `entry ${i + 1}`;
    for (const f of FIELDS) {
      const v = e[f];
      if (v === undefined || v === null || (typeof v === "string" && !v.trim()) || (Array.isArray(v) && v.length === 0)) {
        errors.push(`${MANIFEST}: ${label} has no ${f}`);
      }
    }
    if (e.scope !== undefined && !SCOPES.includes(e.scope)) {
      errors.push(`${MANIFEST}: ${label} has scope "${e.scope}": it is one of ${SCOPES.join(", ")}`);
    }
    if (e.scope === "host") {
      for (const ep of e.paths ?? []) {
        if (!onHostList(ep, host)) {
          errors.push(`${MANIFEST}: ${label} is host-wide but ${ep} is not on HOST_COORDINATION in ${STATE_SCOPE_RS}: a folder every channel shares holds no user state; add it there only if it holds none`);
        }
      }
    }
    for (const glob of e.users ?? []) {
      const re = globToRegex(glob);
      const hits = users.filter((u) => re.test(u));
      if (hits.length === 0) errors.push(`${MANIFEST}: ${label} names ${glob}, which no longer reaches the shared folder`);
      for (const h of hits) if (!claimed.has(h)) claimed.set(h, e.name);
    }
  }
  for (const u of users) {
    if (!claimed.has(u)) {
      errors.push(`${u} reaches the shared folder and no entry in ${MANIFEST} names it: add it to the entry it belongs to, or add an entry (what it shares, why, its gate, its lock)`);
    }
  }
  return { errors, claimed };
}

function main() {
  const manifest = JSON.parse(fs.readFileSync(path.join(root, MANIFEST), "utf8"));
  const files = [];
  walk(path.join(root, "crates"), files);
  const users = files
    .map((f) => path.relative(root, f).split(path.sep).join("/"))
    .filter((rel) => !isTest(rel))
    .filter((rel) => usesShared(fs.readFileSync(path.join(root, rel), "utf8")))
    .sort();
  if (process.argv.includes("--list")) {
    for (const e of manifest.entries) {
      console.log(`${e.name}  [${e.paths.join(", ")}]\n  why: ${e.why}\n  gate: ${e.gate}\n  lock: ${e.lock}\n  users: ${e.users.join(", ")}\n`);
    }
    return;
  }
  const host = hostCoordination(fs.readFileSync(path.join(root, STATE_SCOPE_RS), "utf8"));
  const { errors } = check(manifest, users, host);
  if (errors.length) {
    console.error(errors.map((e) => `check-shared-paths: ${e}`).join("\n"));
    process.exit(1);
  }
  console.log(`check-shared-paths: ok. ${users.length} files reach the shared folder, all declared in ${manifest.entries.length} entries.`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
