// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { check, hostCoordination, onHostList, usesShared } from "./check-shared-paths.mjs";

const entry = (over = {}) => ({
  name: "shared stores",
  scope: "state",
  paths: ["store.db"],
  why: "follows the person",
  gate: "user_version",
  lock: "SQLite WAL",
  users: ["crates/srv/src/registry/paths.rs"],
  ...over,
});

describe("check-shared-paths", () => {
  it("passes when every user is named by an entry", () => {
    const { errors } = check({ entries: [entry()] }, ["crates/srv/src/registry/paths.rs"]);
    expect(errors).toEqual([]);
  });

  it("fails for a file that reaches the shared folder and no entry names", () => {
    const { errors } = check({ entries: [entry()] }, ["crates/srv/src/registry/paths.rs", "crates/srv/src/backend/new_feature.rs"]);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain("new_feature.rs");
  });

  it("fails for an entry that names a file that no longer reaches the shared folder", () => {
    const { errors } = check({ entries: [entry({ users: ["crates/srv/src/gone.rs"] })] }, []);
    expect(errors.join("\n")).toContain("gone.rs");
  });

  it("fails for an entry with no gate, lock or why", () => {
    for (const field of ["gate", "lock", "why"]) {
      const { errors } = check({ entries: [entry({ [field]: "  " })] }, ["crates/srv/src/registry/paths.rs"]);
      expect(errors.join("\n")).toContain(`has no ${field}`);
    }
  });

  it("matches a glob for a whole folder of users", () => {
    const e = entry({ users: ["crates/srv/src/migrations/*.rs"] });
    const { errors } = check({ entries: [e] }, ["crates/srv/src/migrations/runner.rs", "crates/srv/src/migrations/m0011_x.rs"]);
    expect(errors).toEqual([]);
  });
});


describe("usesShared", () => {
  const testMod = ["#[cfg(test)]", "mod tests {", "    let d = p.shared_dir;", "}", ""].join("\n");

  it("counts the AGENTMUX_SHARED_DIR variable as reaching the shared folder", () => {
    expect(usesShared('let d = std::env::var_os("AGENTMUX_SHARED_DIR");\n')).toBe(true);
  });

  it("counts a DataPaths accessor that resolves under the shared folder", () => {
    expect(usesShared("let d = paths.provider_auth_dir(name);\n")).toBe(true);
    expect(usesShared("let d = paths.identities_dir();\n")).toBe(true);
  });

  it("ignores a comment and an inline test module", () => {
    expect(usesShared("// p.shared_dir\n" + testMod)).toBe(false);
  });

  it("still sees code that follows an inline test module", () => {
    expect(usesShared(testMod + "fn f(p: &P) { p.shared_dir.join(x); }\n")).toBe(true);
  });

  it("reads the machine-wide folders from the Rust list", () => {
    const rust = 'pub const HOST_COORDINATION: &[&str] = &[\n    "instances",\n    "agents/reactive",\n];';
    expect(hostCoordination(rust)).toEqual(["instances", "agents/reactive"]);
  });

  it("accepts a host entry whose paths are on the list or inside it, and `shared/` itself", () => {
    const host = ["locks", "agents/reactive"];
    expect(onHostList("locks/", host)).toBe(true);
    expect(onHostList("agents/reactive/", host)).toBe(true);
    expect(onHostList("locks/build/x", host)).toBe(true);
    expect(onHostList("shared/", host)).toBe(true);
  });

  it("refuses a host entry for a folder of user state", () => {
    const e = entry({ scope: "host", paths: ["identities/"] });
    const { errors } = check({ entries: [e] }, ["crates/srv/src/registry/paths.rs"], ["locks"]);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain("identities/");
    expect(errors[0]).toContain("HOST_COORDINATION");
  });

  it("does not hold a state entry to the machine-wide list", () => {
    const { errors } = check({ entries: [entry({ paths: ["identities/"] })] }, ["crates/srv/src/registry/paths.rs"], ["locks"]);
    expect(errors).toEqual([]);
  });

  it("fails for an entry with no scope or an unknown one", () => {
    const none = check({ entries: [entry({ scope: undefined })] }, ["crates/srv/src/registry/paths.rs"]);
    expect(none.errors.some((e) => e.includes("no scope"))).toBe(true);
    const odd = check({ entries: [entry({ scope: "everywhere" })] }, ["crates/srv/src/registry/paths.rs"]);
    expect(odd.errors.some((e) => e.includes("everywhere"))).toBe(true);
  });
});
