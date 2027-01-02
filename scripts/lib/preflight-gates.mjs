// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The gates `scripts/preflight.mjs` runs: the checks CI runs on a PR that need no build and no network, in the order
// CI lists them, each as the command CI runs. `scripts/preflight.test.mjs` reads the `docs` job of
// .github/workflows/ci-pr.yml and fails when a script it runs is in neither GATES nor NOT_RUN, so a gate added to CI
// cannot be forgotten here.
//
// A gate with `job: "frontend"` is one CI's `frontend` job runs from this list (`preflight.mjs --job frontend`), so
// there is one list and nothing to keep in step: add such a check here, not as a step in the workflow. `fix` is what
// puts a failure right; it is printed under the failure.

/** A gate that runs at once, alongside the others. `cmd` is the argv, run from the repository root. */
export const GATES = [
    { id: "doc-status", name: "doc status vocabulary", cmd: ["bash", "scripts/check-doc-status.sh"] },
    { id: "name-resolver-callers", name: "name-resolver callers", cmd: ["bash", "scripts/check-name-resolver-callers.sh"] },
    { id: "spawn-inventory", name: "every start of a program is on the list", cmd: ["node", "scripts/check-spawn-inventory.mjs"] },
    { id: "reachable-sockets", name: "every socket other computers can reach is on the list", cmd: ["node", "scripts/check-reachable-sockets.mjs"] },
    { id: "time-helpers", name: "no hand-rolled epoch time", cmd: ["node", "scripts/check-time-helpers.mjs"] },
    { id: "untyped-rpc-handlers", name: "no untyped RPC handlers", cmd: ["node", "scripts/check-untyped-rpc-handlers.mjs"] },
    { id: "comment-hygiene", name: "new comments: no review history, no long blocks", cmd: ["node", "scripts/check-comment-hygiene.mjs"] },
    { id: "rules", name: "rules pages, code, tests and specs agree", cmd: ["node", "scripts/check-rules.mjs"], fix: "change the rule on its page, in the code and in its test together" },
    { id: "locale-order", name: "locale keys in one order (report only until the re-sort)", cmd: ["node", "scripts/check-locale-order.mjs"] },
    { id: "no-swarm-strings", name: "no visible text says Swarm", cmd: ["node", "scripts/check-no-swarm-strings.mjs"] },
    { id: "instant-path", name: "palette before-paint path has no layout read or host call", cmd: ["node", "scripts/check-instant-path.mjs"] },
    { id: "workdir-writes", name: "workdir writes through workdir_fs", cmd: ["node", "scripts/check-workdir-writes.mjs"] },
    { id: "audio-creators", name: "sounds through the sound service", cmd: ["node", "scripts/check-audio-creators.mjs"] },
    { id: "no-cef-version", name: "no CEF version in the overview", cmd: ["bash", "scripts/check-no-cef-version-in-overview.sh"] },
    { id: "cef-runtime-pins", name: "the pinned CEF runtimes agree", cmd: ["bash", "scripts/cef-build/check-runtime-pins.sh"] },
    { id: "product-text", name: "shipped text names no private setup", cmd: ["node", "scripts/check-product-text.mjs"] },
    { id: "rust-pin", name: "Rust version pinned everywhere", cmd: ["node", "scripts/check-rust-pin.mjs"] },
    { id: "test-support-off", name: "no build enables the test-only feature", cmd: ["node", "scripts/check-test-support-off.mjs"] },
    { id: "utf8", name: "tracked source is valid UTF-8", cmd: ["node", "scripts/check-utf8.mjs"] },
    { id: "docs-lifecycle", name: "docs lifecycle ratchet", cmd: ["node", "scripts/check-docs-lifecycle.mjs"] },
    { id: "docs-index", name: "specs index is current", cmd: ["node", "scripts/gen-docs-index.mjs", "--check"] },
    { id: "spec-citations", name: "spec citations resolve", cmd: ["bash", "scripts/check-spec-citations.sh"] },
    { id: "claude-md-references", name: "no reference to the removed CLAUDE.md", cmd: ["bash", "scripts/check-claude-md-references.sh"] },
    { id: "doc-links", name: "doc links resolve", cmd: ["node", "scripts/check-doc-links.mjs"] },
    { id: "docs-dir-map", name: "docs/ directory map", cmd: ["node", "scripts/check-docs-dir-map.mjs"] },
    { id: "closed-docs-folders", name: "closed docs folders stay empty", cmd: ["node", "scripts/check-closed-docs-folders.mjs"] },
    { id: "new-spec-status", name: "a new spec does not say it is unbuilt", cmd: ["node", "scripts/check-new-spec-status.mjs"] },
    { id: "menu-positioning", name: "menu positioning", cmd: ["bash", "scripts/check-menu-positioning.sh"] },
    { id: "scrollbar-cursor", name: "scrollbar cursor", cmd: ["bash", "scripts/check-scrollbar-cursor.sh"] },
    { id: "no-transition-all", name: "no transition: all", cmd: ["bash", "scripts/check-no-transition-all.sh"] },
    { id: "motion-gates", name: "motion gates", cmd: ["node", "scripts/check-motion-gates.mjs"] },
    { id: "failure-writers", name: "failure writers", cmd: ["node", "scripts/check-failure-writers.mjs"] },
    { id: "transcript-scroll-writers", name: "transcript scroll writers", cmd: ["node", "scripts/check-transcript-scroll-writers.mjs"] },
    { id: "ui-primitives", name: "UI primitives ratchet", cmd: ["node", "scripts/check-ui-primitives.mjs"] },
    { id: "file-sizes", name: "file size ratchet", cmd: ["node", "scripts/check-file-sizes.mjs"] },
    { id: "reactive-coverage", name: "reactive coverage ratchet", cmd: ["node", "scripts/check-reactive-coverage.mjs"] },
    { id: "shared-paths", name: "shared paths are declared", cmd: ["node", "scripts/check-shared-paths.mjs"] },
    { id: "data-dir", name: "data folder names are answered for", cmd: ["node", "scripts/check-data-dir.mjs"] },
    { id: "import-ratchets", name: "import ratchets", cmd: ["node", "scripts/check-import-ratchets.mjs"] },
    { id: "function-sizes", name: "function size ratchet", cmd: ["node", "scripts/check-function-sizes.mjs"] },
    { id: "srv-http-clients", name: "srv HTTP clients", cmd: ["node", "scripts/check-srv-http-clients.mjs"] },
    { id: "quiet-grep-pipes", name: "no pipeline ends in grep -q", cmd: ["node", "scripts/check-quiet-grep-pipes.mjs"] },
    {
        id: "doc-references",
        name: "docs reference check",
        cmd: ["node", "scripts/check-doc-references.mjs", "--baseline", "scripts/doc-references.baseline"],
    },
    { id: "ligature-fonts", name: "ligature font gate", cmd: ["bash", "scripts/check-ligature-fonts.sh"] },
    { id: "bundled-tools", name: "bundled tools gate", cmd: ["bash", "scripts/check-bundled-tools.sh"] },
    { id: "taskfile-target-dir", name: "Taskfile target directory", cmd: ["bash", "scripts/check-taskfile-target-dir.sh"] },
    { id: "taskfile-dev-cargo-env", name: "Taskfile dev cargo environment", cmd: ["bash", "scripts/check-taskfile-dev-cargo-env.sh"] },
    { id: "hash-from-stdin", name: "hash files from stdin", cmd: ["bash", "scripts/check-hash-from-stdin.sh"] },
    { id: "input-handler-layout-reads", name: "input handlers read no layout", cmd: ["bash", "tools/lint/check-input-handler-layout-reads.sh"] },
    { id: "muxbus-credential-store", name: "muxbus credential store", cmd: ["bash", "scripts/check-muxbus-credential-store.sh"] },
    // From here, the `frontend` job's own: what a shard checks before it runs a test.
    {
        // The commands that wait for the window's proof, from srv's own decision of who may call what.
        id: "operator-commands",
        name: "window-only command list is current",
        cmd: ["node", "scripts/gen-operator-commands.mjs", "--check"],
        job: "frontend",
        fix: "node scripts/gen-operator-commands.mjs",
    },
    {
        // The deep-link registry's TypeScript, Rust and docs/deep-links.md.
        id: "deeplinks",
        name: "deep-link tables are current",
        cmd: ["node", "scripts/gen-deeplinks.mjs", "--check"],
        job: "frontend",
        fix: "node scripts/gen-deeplinks.mjs",
    },
    {
        // What the bindings gate (rust job) cannot see: a generated file that is current and still describes a
        // wire format nobody speaks. It reads only the frontend, so it runs for a PR that skips the Rust legs.
        id: "rpc-codegen-hygiene",
        name: "RPC codegen hygiene",
        cmd: ["node", "scripts/check-rpc-codegen-hygiene.mjs"],
        job: "frontend",
        fix: "change what the check names; see the header of scripts/check-rpc-codegen-hygiene.mjs",
    },
    {
        id: "settings-template",
        name: "settings template is current",
        cmd: ["node", "scripts/gen-settings-template.mjs", "--check"],
        job: "frontend",
        fix: "node scripts/gen-settings-template.mjs",
    },
    {
        // The schema and the code that reads settings list the same keys; the baseline of known gaps only shrinks.
        id: "settings-keys",
        name: "settings schema and code agree",
        cmd: ["node", "scripts/check-settings-keys.mjs"],
        job: "frontend",
        fix: "add the key to the schema or to the code that reads it; node scripts/check-settings-keys.mjs --print",
    },
    {
        // knip.json's ignores: @emnapi/* are pinned on purpose (#2448, npm ci on Linux); "react" is a dead
        // `/// <reference types>` in frontend/types/jsx.d.ts; `task` is the go-task binary. A script run by hand, or
        // a macOS or Linux variant the platformResolve plugin picks, is an `entry`; a generated or URL-loaded file
        // is in `ignoreFiles`.
        id: "unused-files",
        name: "npm dependencies match, no unused files",
        cmd: ["node", "scripts/check-unused-files.mjs"],
        job: "frontend",
        fix: "delete the file or dependency, add the missing dependency, or name the file in knip.json",
    },
    {
        // A narrow config on purpose (the general one has many older violations): a raw Tailwind palette colour
        // ignores the app's [data-theme] and breaks on one theme polarity.
        // docs/specs/SPEC_COLOR_THEME_TOKEN_HARDENING_2026_09_21.md
        id: "theme-colors",
        name: "no hardcoded Tailwind palette colours",
        cmd: ["node", "node_modules/eslint/bin/eslint.js", "--config", "eslint.theme-colors.config.js", "frontend/app"],
        job: "frontend",
        fix: "use a theme token in place of the palette colour",
    },
];

/**
 * Gates that wait for the host's build slot and run one at a time, under a single ticket. `paths` says which changed
 * files make a gate worth its minutes: a gate runs when one of them starts with an entry, or with `--all`.
 */
export const HEAVY_GATES = [
    {
        id: "tsc",
        name: "tsc --noEmit",
        // What `npx tsc` runs in CI, by its file: Windows cannot start npx without a shell. `typescript` is the API package, with no `tsc`.
        cmd: ["node", "node_modules/@typescript/native/bin/tsc", "--noEmit", "-p", "tsconfig.citypecheck.json"],
        paths: ["frontend/", "test/", "tsconfig", "package.json", "package-lock.json"],
    },
    {
        id: "rpc-stubs",
        name: "RPC stubs are current",
        cmd: ["node", "scripts/gen-rpc-stubs.mjs", "--check"],
        job: "frontend",
        fix: "node scripts/gen-rpc-stubs.mjs",
        paths: ["frontend/", "crates/", "scripts/gen-rpc-stubs.mjs"],
    },
    {
        id: "mux-events",
        name: "mux events are current",
        cmd: ["node", "scripts/gen-mux-events.mjs", "--check"],
        job: "frontend",
        fix: "node scripts/gen-mux-events.mjs",
        paths: ["frontend/", "crates/", "scripts/gen-mux-events.mjs"],
    },
];

/**
 * Scripts the `docs` job of ci-pr.yml runs that preflight does not, with the reason: the self-tests of build,
 * packaging and CI scripts, which only matter to a PR that edits the script they test.
 */
export const NOT_RUN = Object.fromEntries(
    [
        "scripts/cef-verify.test.sh",
        "scripts/cef-build/verify-glibc-floor.test.sh",
        "scripts/cef-build/verify-runtime-archive.test.sh",
        "scripts/vite-port.test.sh",
        "scripts/dev-vite.test.sh",
        "scripts/linux-package-deps.test.sh",
        "scripts/install-linux-desktop.test.sh",
        "scripts/prune-dev-builds.test.sh",
        "scripts/ensure-ninja.test.sh",
        "scripts/cef-build/verify-cef-runtime-windows.test.sh",
        "scripts/verify-cef-framework-darwin.test.sh",
        "scripts/verify-srv-identity-darwin.test.sh",
        "scripts/verify-app-identity-darwin.test.sh",
        "scripts/macos-signing-scripts.test.sh",
        "scripts/macos-min-system.test.sh",
        "scripts/agentmux-install-update.test.sh",
        "scripts/check-hash-from-stdin.test.sh",
        "scripts/check-anonymous-pull.test.sh",
        "scripts/ci-apt.test.sh",
        "scripts/ci-install-go-task.test.sh",
        "scripts/build-slot/build-slot.test.sh",
        "scripts/ci-nextest-run.test.sh",
        "scripts/check-taskfile-target-dir.test.sh",
        "scripts/check-taskfile-dev-cargo-env.test.sh",
        "scripts/resolve-cef-runtime.test.sh",
        "scripts/resolve-cef-runtime-darwin.test.sh",
        "scripts/cef-build/prepare-cef-sdk.test.sh",
    ].map((script) => [script, "self-test of a build, packaging or CI script; it only matters to a PR that edits that script, and CI runs it"]),
);

/** The Rust crates CI compiles with `cargo check --tests` on every host (the CEF-free ones). */
export const RUST_PACKAGES = [
    "agentmux-common",
    "agentmux-srv-core",
    "agentmux-srv",
    "agentmux-launcher",
    "agentmux-lan-firewall",
    "agentmux-keysvc",
    "agentmux-bashwrap",
    "agentmux-mcp",
    "agentmux-remote",
    "agentmux-procstats",
    // Test-only (the tmux harness); cargo checks it with the rest so a break in its Unix code shows
    // on a PR, not in the nightly. The tmux support spec (#49260) §12.1.
    "agentmux-tmux-testkit",
];
