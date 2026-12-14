// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Container agents must never launch with `--input-format stream-json`.
 *
 * This is the fix for the reason container ("sandbox") agents had never once
 * started: they inherited the PERSISTENT controller's args while running the
 * SUBPROCESS controller's per-turn `docker exec`, whose stdin is raw text. The
 * CLI met the startup markdown as its first line and died in under a second
 * with `JSON Parse error: Unrecognized token '#'`.
 */

import { describe, expect, it } from "vitest";
import {
    launchController,
    isPersistentLaunch,
    parseProviderFlags,
    selectLaunchArgs,
    withProviderFlags,
    withoutOverriddenFlags,
    type LaunchArgsProvider,
} from "./launch-args";

/** Claude's real shape, copied from providers/catalog.ts. */
const claude: LaunchArgsProvider = {
    controllerType: "persistent",
    launchArgs: ["--output-format", "stream-json", "--verbose", "--include-partial-messages"],
    persistentLaunchArgs: [
        "--input-format", "stream-json",
        "--output-format", "stream-json",
        "--verbose", "--include-partial-messages",
        "--permission-prompt-tool", "stdio",
        "--permission-mode", "default",
    ],
};

/** A provider that is subprocess-shaped to begin with. */
const codex: LaunchArgsProvider = {
    controllerType: "subprocess",
    launchArgs: ["--json"],
};

describe("isPersistentLaunch", () => {
    it("is true for a persistent provider on a host agent — unchanged behaviour", () => {
        expect(isPersistentLaunch(claude, "host")).toBe(true);
        expect(isPersistentLaunch(claude, undefined)).toBe(true);
    });

    /** The fix. A container agent is subprocess-shaped whatever the provider says. */
    it("is FALSE for a container agent, even on a persistent provider", () => {
        expect(isPersistentLaunch(claude, "container")).toBe(false);
    });

    it("stays false for a non-persistent provider regardless of mode", () => {
        expect(isPersistentLaunch(codex, "host")).toBe(false);
        expect(isPersistentLaunch(codex, "container")).toBe(false);
    });
});

describe("selectLaunchArgs", () => {
    /** The single assertion this whole fix exists for. */
    it("never gives a container agent --input-format", () => {
        const args = selectLaunchArgs(claude, "container");
        expect(args).not.toContain("--input-format");
    });

    it("gives a container agent the plain launchArgs", () => {
        expect(selectLaunchArgs(claude, "container")).toEqual(claude.launchArgs);
    });

    /** …while a host agent still gets them — the persistent controller owns a
     *  long-lived stdin and genuinely does write JSON envelopes over it. */
    it("still gives a host agent --input-format", () => {
        const args = selectLaunchArgs(claude, "host");
        expect(args).toContain("--input-format");
        expect(args).toEqual(claude.persistentLaunchArgs);
    });

    /** --output-format is required in BOTH cases: it's how the pane parses the
     *  agent's output at all. Only the input side differs. */
    it("keeps --output-format stream-json for container and host alike", () => {
        expect(selectLaunchArgs(claude, "container")).toContain("--output-format");
        expect(selectLaunchArgs(claude, "host")).toContain("--output-format");
    });

    it("falls back to launchArgs when the provider declares no persistent variant", () => {
        expect(selectLaunchArgs(codex, "host")).toEqual(["--json"]);
    });

    /** Returns a copy — callers push provider_flags onto the result, and
     *  mutating the catalog would corrupt every later launch in the session. */
    it("returns a fresh array, never the provider's own", () => {
        const args = selectLaunchArgs(claude, "host");
        expect(args).not.toBe(claude.persistentLaunchArgs);
        args.push("--mutated");
        expect(claude.persistentLaunchArgs).not.toContain("--mutated");
    });
});

/**
 * The per-turn `cmd:args` rebuild derives its base from the provider CATALOG,
 * so anything the launch path appended afterwards is dropped unless something
 * puts it back. Two things get appended, and they are NOT the same kind of
 * thing (#2872):
 *
 *   provider_flags   durable  — how this agent always runs → reapply every turn
 *   --fork-session   one-shot — fork the session being resumed AT LAUNCH
 *
 * Reapplying `--fork-session` would pair it with the `--resume <sid>` srv adds
 * on every later turn, forking again each time instead of once. So the fix is
 * deliberately asymmetric, and that asymmetry is the part worth pinning.
 */
describe("provider_flags are durable; --fork-session is not", () => {
    it("splits provider_flags on whitespace, the way the launch path always has", () => {
        expect(parseProviderFlags("--foo --bar=1")).toEqual(["--foo", "--bar=1"]);
        expect(parseProviderFlags("  --a   --b  ")).toEqual(["--a", "--b"]);
    });

    /** A pane launched before the meta key existed, or an agent with none. */
    it("treats absent or non-string provider_flags as no flags", () => {
        expect(parseProviderFlags(undefined)).toEqual([]);
        expect(parseProviderFlags("")).toEqual([]);
        expect(parseProviderFlags(null)).toEqual([]);
        expect(parseProviderFlags(42)).toEqual([]);
    });

    /** The bug: the user's flags must survive a rebuild. */
    it("reapplies provider_flags onto a rebuilt argv", () => {
        const rebuilt = ["-p", "--model", "opus"];
        expect(withProviderFlags(rebuilt, "--my-flag 7")).toEqual([
            "-p", "--model", "opus", "--my-flag", "7",
        ]);
    });

    it("returns the argv untouched when there are no flags to reapply", () => {
        const rebuilt = ["-p", "--model", "opus"];
        expect(withProviderFlags(rebuilt, "")).toEqual(rebuilt);
        expect(withProviderFlags(rebuilt, undefined)).toEqual(rebuilt);
    });

    /** The asymmetry. `--fork-session` must NOT come back: this helper only
     *  ever knows about provider_flags, so a future caller can't accidentally
     *  route a one-shot launch intent through it. */
    it("never reintroduces --fork-session", () => {
        const rebuilt = ["-p", "--model", "opus"];
        expect(withProviderFlags(rebuilt, "--my-flag")).not.toContain("--fork-session");
        // Even if it were somehow stored there, it is the caller's job not to —
        // this documents that the helper is not a general "restore everything".
        expect(parseProviderFlags("--fork-session")).toEqual(["--fork-session"]);
    });

    /** Appends, never rewrites — the catalog base can't already carry these. */
    it("does not mutate the argv it is given", () => {
        const rebuilt = ["-p"];
        const out = withProviderFlags(rebuilt, "--x");
        expect(rebuilt).toEqual(["-p"]);
        expect(out).not.toBe(rebuilt);
    });
});

describe("withoutOverriddenFlags", () => {
    it("takes out the flags a menu pick replaces, in every spelling, and keeps the rest", () => {
        const flags = "--add-dir /tmp --model opus --effort low -m haiku --model=sonnet --verbose";
        expect(withoutOverriddenFlags(flags, { model: true })).toBe("--add-dir /tmp --effort low --verbose");
        expect(withoutOverriddenFlags(flags, { effort: true })).toBe("--add-dir /tmp --model opus -m haiku --model=sonnet --verbose");
        expect(withoutOverriddenFlags(flags, { model: true, effort: true })).toBe("--add-dir /tmp --verbose");
    });

    it("takes out the permission flags only when the permission mode is picked", () => {
        const flags = "--permission-mode plan --dangerously-skip-permissions --yolo --model opus";
        expect(withoutOverriddenFlags(flags, { permissionMode: true })).toBe("--model opus");
        expect(withoutOverriddenFlags(flags, {})).toBe(flags);
    });

    it("leaves unrelated flags that merely look similar", () => {
        expect(withoutOverriddenFlags("--model-dir /x --effort-log y", { model: true, effort: true })).toBe(
            "--model-dir /x --effort-log y",
        );
    });

    it("is a no-op for nothing, or for non-string meta", () => {
        expect(withoutOverriddenFlags("", { model: true })).toBe("");
        expect(withoutOverriddenFlags(undefined, { model: true })).toBe("");
        expect(withoutOverriddenFlags(null, { model: true })).toBe("");
    });
});


// SPEC_ACP_CLIENT_CONFORMANCE_2026_10_07.md: ACP harnesses need srv's
// AcpController, but a container agent always keeps the per-turn path into
// its container. The persistent and ACP controllers spawn on the host, so
// either would escape the sandbox.
describe("launchController", () => {
    const acp = { controllerType: "acp", launchArgs: [] } as any;
    const persistent = { controllerType: "persistent", launchArgs: [], persistentLaunchArgs: ["--x"] } as any;
    const subprocess = { controllerType: "subprocess", launchArgs: [] } as any;

    it("starts an ACP harness on the ACP controller", () => {
        expect(launchController(acp, "host")).toBe("acp");
        expect(launchController(acp, undefined)).toBe("acp");
    });

    it("starts Muse Code on the MSP controller", () => {
        expect(launchController({ controllerType: "msp", launchArgs: [] } as any, "host")).toBe("msp");
    });

    it("keeps every container agent on the subprocess path", () => {
        for (const p of [acp, persistent, subprocess]) {
            expect(launchController(p, "container")).toBe("subprocess");
        }
    });

    it("starts an ACP harness that srv runs in the container on the ACP controller", () => {
        expect(launchController({ ...acp, id: "hermes" }, "container")).toBe("acp");
        expect(launchController({ ...acp, id: "opencode" }, "container")).toBe("acp");
        expect(launchController({ ...acp, id: "pi" }, "container")).toBe("acp");
        expect(launchController({ ...acp, id: "grok" }, "container")).toBe("acp");
        expect(launchController({ ...acp, id: "dsh" }, "container")).toBe("acp");
        // An ACP harness with no container route, and one the catalog does not know, stay on the subprocess path.
        expect(launchController({ ...acp, id: "gemini" }, "container")).toBe("subprocess");
        expect(launchController({ ...acp, id: "nobody" }, "container")).toBe("subprocess");
        // Only an ACP provider: a persistent one with the same id is not.
        expect(launchController({ ...persistent, id: "hermes" }, "container")).toBe("subprocess");
    });

    it("otherwise follows the provider", () => {
        expect(launchController(persistent, "host")).toBe("persistent");
        expect(launchController(subprocess, "host")).toBe("subprocess");
    });

    it("runs a terminal-tier harness on the cmd controller on the host", () => {
        const terminal = { controllerType: "terminal", launchArgs: [] } as any;
        for (const mode of ["host", undefined]) expect(launchController(terminal, mode)).toBe("cmd");
        // A container is checked first, as srv does; the launch refuses the pair.
        expect(launchController(terminal, "container")).toBe("subprocess");
    });
});
