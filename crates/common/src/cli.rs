// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

#[cfg(windows)]
use crate::win32::NoWindow;

/// Resolved target of a Windows `.cmd` npm shim.
#[cfg(windows)]
enum ResolvedShim {
    /// Shim invokes a Node.js script; run via `node <path>`.
    NodeScript(String),
    /// Shim invokes a native executable directly; run via `<path>`.
    /// Seen on @anthropic-ai/claude-code v2+, which ships a prebuilt
    /// `claude.exe` instead of a JS entry point.
    Executable(String),
}

/// Create a Command for a CLI binary.
///
/// On Windows, npm-generated `.cmd` batch wrappers cannot be reliably spawned
/// via `cmd.exe /C` when stdio is piped — arguments get dropped, output is lost,
/// and the underlying CLI never executes. Instead, we parse the `.cmd` file to
/// extract the real entry point and invoke it directly (either `node <script>`
/// for JS shims or the target `.exe` directly for native-binary shims).
pub fn make_cli_cmd(cli_path: &str) -> tokio::process::Command {
    make_cli_cmd_in(cli_path, None)
}

/// [`make_cli_cmd`] for a caller that gives the program its own PATH after this call (an MCP server's config `env`): a bare
/// name is looked for on that PATH first, then on srv's own (see [`resolve_cli_spawn_target_in`]).
pub fn make_cli_cmd_in(cli_path: &str, path_var: Option<&str>) -> tokio::process::Command {
    let cmd = build_cli_cmd(cli_path, path_var);
    // CREATE_NO_WINDOW: the host + launcher are GUI-subsystem and srv is
    // launched windowless, so a console-subsystem child (node, claude.exe,
    // cmd.exe) spawned without this flag forces Windows to allocate a fresh
    // console window — the "terminal flash" seen during dev, most visibly
    // from the ambient Haiku calls that fire as the user types
    // (server/app_api/session.rs) and the per-check `--version`/auth probes.
    // Applied at this single chokepoint so every `make_cli_cmd` caller is
    // covered; idempotent for the agent-CLI callers (persistent/subprocess/
    // acp) that already set it manually.
    #[cfg(windows)]
    let cmd = {
        let mut cmd = cmd;
        cmd.no_window();
        cmd
    };
    cmd
}

/// [`make_cli_cmd`] for a caller that runs the program on a thread and waits for its output
/// (`std::process::Command`): the same shim resolution and the same `CREATE_NO_WINDOW`.
pub fn make_cli_std_cmd(cli_path: &str) -> std::process::Command {
    let (program, args) = resolve_cli_spawn_target(cli_path).unwrap_or_else(|| (cli_path.to_string(), Vec::new()));
    let mut cmd = std::process::Command::new(&program);
    cmd.args(&args);
    #[cfg(windows)]
    cmd.no_window();
    cmd
}

/// Every program called `name` that a start can run, in the order `path_var` lists its folders: on Windows `name` with
/// `.exe`, `.cmd` or `.bat` (or as given when it already ends in one; the extensionless `npm` shell script and `.ps1`
/// files are never returned), elsewhere an executable file of that name. An absolute `name` is itself when it is a runnable file; any other `name` holding a folder gives nothing. The
/// one lookup of a tool on a PATH: `where` and `which` are not run for it.
pub fn find_on_path(name: &str, path_var: &str) -> Vec<std::path::PathBuf> {
    // An absolute path (a custom harness's command) is not searched for: it is that file when it runs, as `which` and `where` answer.
    let given = std::path::Path::new(name);
    if given.is_absolute() {
        return if is_runnable_file(given) { vec![given.to_path_buf()] } else { Vec::new() };
    }
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    find_in_dirs(name, std::env::split_paths(path_var), exts)
}

/// The first of [`find_on_path`] on the PATH as it is now ([`crate::effective_path`]).
pub fn find_cli(name: &str) -> Option<std::path::PathBuf> {
    find_on_path(name, &crate::effective_path()).into_iter().next()
}

fn find_in_dirs(name: &str, dirs: impl Iterator<Item = std::path::PathBuf>, exts: &[&str]) -> Vec<std::path::PathBuf> {
    if name.is_empty() || name.contains(['/', '\\']) {
        return Vec::new();
    }
    let lower = name.to_ascii_lowercase();
    let given = exts.iter().any(|e| !e.is_empty() && lower.ends_with(e));
    let names: Vec<String> = if given { vec![name.to_string()] } else { exts.iter().map(|e| format!("{name}{e}")).collect() };
    let mut found = Vec::new();
    for dir in dirs.filter(|d| !d.as_os_str().is_empty()) {
        for n in &names {
            let candidate = dir.join(n);
            if is_runnable_file(&candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

#[cfg(unix)]
fn is_runnable_file(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

#[cfg(not(unix))]
fn is_runnable_file(p: &std::path::Path) -> bool {
    p.is_file()
}

/// A bare program name (`npx`, `node`, `agy`) as the file a Windows start runs: the first match on `path_var` (the PATH the
/// program is to run with, when the caller has one), else on the effective PATH.
/// `CreateProcess` finds only `.exe` files, so a `.cmd` shim named without its extension would not start at all.
/// `None` for a name that holds a folder or is not found (it is then started as given, and the start says why it failed).
#[cfg(windows)]
fn bare_name_on_path(cli_path: &str, path_var: Option<&str>) -> Option<String> {
    let own = path_var.and_then(|p| find_on_path(cli_path, p).into_iter().next());
    own.or_else(|| find_cli(cli_path)).map(|p| p.to_string_lossy().into_owned())
}

/// Resolve `cli_path` to a runnable `Command` (the `.cmd`/`.bat` shim parsing
/// on Windows). `make_cli_cmd` wraps this to apply `CREATE_NO_WINDOW`.
fn build_cli_cmd(cli_path: &str, path_var: Option<&str>) -> tokio::process::Command {
    // `None` means the `.cmd` shim didn't match either known npm shape — fall
    // back to spawning the raw path directly. For a `tokio::process::Command`
    // (piped stdio, no PTY) this has the pre-existing, already-documented
    // failure mode of npm `.cmd` wrappers (args/output can get lost through
    // `cmd.exe`'s implicit association) rather than the ConPTY indefinite
    // hang — see `resolve_cli_spawn_target`'s doc for why that hang is
    // PTY-specific and why this fallback must NOT be `cmd.exe /C` (that's
    // exactly as broken here as the raw path, so there's nothing to gain by
    // routing through it explicitly).
    let (program, args) = resolve_cli_spawn_target_in(cli_path, path_var)
        .unwrap_or_else(|| (cli_path.to_string(), Vec::new()));
    let mut cmd = tokio::process::Command::new(&program);
    cmd.args(&args);
    cmd
}

/// Resolve `cli_path` to the actual `(program, args)` spawn target — the
/// `.cmd`/`.bat` shim parsing on Windows, factored out of `build_cli_cmd` so
/// non-`tokio::process::Command` spawners (e.g. `portable_pty::CommandBuilder`,
/// which `run_cli_login_pty` uses) can reuse the same resolution instead of
/// spawning the raw shim path directly. Spawning a `.cmd` file straight
/// through `CommandBuilder` forces Windows through `cmd.exe /c`, and that
/// layer hangs indefinitely under a real ConPTY (confirmed live: 0% CPU, zero
/// output, target dir never created) — this is the fix for that class of bug,
/// not just a refactor for its own sake.
///
/// Returns `None` when `cli_path` is a `.cmd`/`.bat` shim that doesn't match
/// either known npm shape (Node-script or native-exe). A previous version
/// fell back to `("cmd.exe", ["/C", cli_path])` here, but that's the exact
/// invocation this function exists to avoid — under a ConPTY it hangs just
/// as indefinitely as the raw shim path did, silently reintroducing the bug
/// for any unrecognized shim shape (reagent P2 on PR review). Callers must
/// decide how to handle an unresolvable shim themselves: `build_cli_cmd`
/// (piped stdio, no ConPTY) falls back to the raw path, which loses some
/// stdio fidelity but doesn't hang; `run_cli_login_pty` (real ConPTY) must
/// fail fast instead of attempting a doomed spawn.
pub fn resolve_cli_spawn_target(cli_path: &str) -> Option<(String, Vec<String>)> {
    resolve_cli_spawn_target_in(cli_path, None)
}

/// [`resolve_cli_spawn_target`] for a program that runs with a PATH of its own (`path_var`): on Windows a bare name is looked
/// for on that PATH first, so an MCP server's `env.PATH` naming a virtualenv finds that `python`, not srv's. Elsewhere the
/// start itself searches the PATH the child is given, so `path_var` changes nothing.
pub fn resolve_cli_spawn_target_in(cli_path: &str, path_var: Option<&str>) -> Option<(String, Vec<String>)> {
    #[cfg(not(windows))]
    let _ = path_var;
    #[cfg(windows)]
    let found = bare_name_on_path(cli_path, path_var);
    #[cfg(windows)]
    let cli_path = found.as_deref().unwrap_or(cli_path);
    #[cfg(windows)]
    if cli_path.ends_with(".cmd") || cli_path.ends_with(".bat") {
        return match parse_cmd_wrapper(cli_path) {
            Some(ResolvedShim::NodeScript(entry_script)) => {
                tracing::debug!(cmd = %cli_path, script = %entry_script, "resolved .cmd → node");
                Some(("node".to_string(), vec![entry_script]))
            }
            Some(ResolvedShim::Executable(exe_path)) => {
                tracing::debug!(cmd = %cli_path, exe = %exe_path, "resolved .cmd → native .exe");
                Some((exe_path, Vec::new()))
            }
            None => {
                tracing::warn!(cmd = %cli_path, "could not parse .cmd wrapper — no safe spawn target");
                None
            }
        };
    }
    Some((cli_path.to_string(), Vec::new()))
}

/// Parse an npm-generated `.cmd` wrapper to extract the real entry point.
///
/// npm `.cmd` wrappers contain a line like one of:
///   `"%_prog%"  "%dp0%\..\@anthropic-ai\claude-code\cli.js" %*`   (JS shim)
///   `"%dp0%\..\@anthropic-ai\claude-code\bin\claude.exe"   %*`    (native .exe shim)
/// where `%dp0%` is the directory containing the `.cmd` file itself. We extract
/// the relative path after `%dp0%\`, resolve it to an absolute path, and tag it
/// as either a Node script (`.js/.mjs/.cjs`) or a native executable (`.exe`).
#[cfg(windows)]
fn parse_cmd_wrapper(cmd_path: &str) -> Option<ResolvedShim> {
    let content = std::fs::read_to_string(cmd_path).ok()?;
    let cmd_dir = std::path::Path::new(cmd_path).parent()?;

    for line in content.lines() {
        let line_trimmed = line.trim();
        if !line_trimmed.contains("%dp0%") || !line_trimmed.contains("%*") {
            continue;
        }
        if let Some(dp0_idx) = line_trimmed.find("%dp0%\\") {
            let after_dp0 = &line_trimmed[dp0_idx + 6..]; // skip "%dp0%\"
            let end = after_dp0.find('"')
                .or_else(|| after_dp0.find(" %*"))
                .unwrap_or(after_dp0.len());
            let relative_path = &after_dp0[..end];
            let is_node_script = relative_path.ends_with(".js")
                || relative_path.ends_with(".mjs")
                || relative_path.ends_with(".cjs");
            let is_exe = relative_path.ends_with(".exe");
            if !is_node_script && !is_exe {
                continue;
            }
            let resolved = cmd_dir.join(relative_path);
            let path_str = match resolved.canonicalize() {
                Ok(canonical) => {
                    let mut s = canonical.to_string_lossy().to_string();
                    // Windows canonicalize() returns \\?\C:\... (UNC extended path)
                    // which Node.js (and some native binaries) can't handle — strip.
                    if s.starts_with(r"\\?\") {
                        s = s[4..].to_string();
                    }
                    s
                }
                Err(_) => resolved.to_string_lossy().to_string(),
            };
            return Some(if is_node_script {
                ResolvedShim::NodeScript(path_str)
            } else {
                ResolvedShim::Executable(path_str)
            });
        }
    }
    // Not npm's shape: a shim an installer wrote by hand names its program by an environment variable or a full path.
    content.lines().find_map(|line| exe_named_outright(line.trim(), |name| std::env::var(name).ok()))
}

/// The `.exe` a hand-written shim runs: a line like `"%LOCALAPPDATA%\agy\bin\agy.exe" %*` (the Antigravity CLI's shim) or
/// `"C:\tools\x.exe" %*`. The variables are filled in with `lookup`; a line that doesn't name one existing absolute `.exe`
/// is not one.
#[cfg(windows)]
fn exe_named_outright(line: &str, lookup: impl Fn(&str) -> Option<String>) -> Option<ResolvedShim> {
    if !line.contains("%*") {
        return None;
    }
    let rest = line.trim_start_matches('@').strip_prefix('"')?;
    let target = expand_percent_vars(&rest[..rest.find('"')?], lookup)?;
    let path = std::path::Path::new(&target);
    let is_exe = target.to_ascii_lowercase().ends_with(".exe");
    if is_exe && path.is_absolute() && path.is_file() {
        Some(ResolvedShim::Executable(target))
    } else {
        None
    }
}

/// `s` with each `%NAME%` replaced by `lookup(NAME)`; `None` when one is not set or a `%` has no partner.
#[cfg(windows)]
fn expand_percent_vars(s: &str, lookup: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        out.push_str(&lookup(&after[..end])?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Real Claude Code v2+ `.cmd` content (`agentmux-instances/.../claude/
    /// node_modules/.bin/claude.cmd`, verified live) — ships a prebuilt
    /// native `claude.exe`, no Node entry point. This exact shape is what
    /// made `run_cli_login_pty` hang under ConPTY when spawned raw.
    const CLAUDE_EXE_SHIM: &str = concat!(
        "@ECHO off\r\n",
        "GOTO start\r\n",
        ":find_dp0\r\n",
        "SET dp0=%~dp0\r\n",
        "EXIT /b\r\n",
        ":start\r\n",
        "SETLOCAL\r\n",
        "CALL :find_dp0\r\n",
        "\"%dp0%\\..\\@anthropic-ai\\claude-code\\bin\\claude.exe\"   %*\r\n",
    );

    /// Representative JS-entry-point npm shim shape (e.g. OpenClaw), the
    /// other real shape `resolve_cli_spawn_target` must handle.
    const NODE_SCRIPT_SHIM: &str = concat!(
        "@ECHO off\r\n",
        "GOTO start\r\n",
        ":find_dp0\r\n",
        "SET dp0=%~dp0\r\n",
        "EXIT /b\r\n",
        ":start\r\n",
        "SETLOCAL\r\n",
        "\"%_prog%\"  \"%dp0%\\..\\openclaw\\cli.js\" %*\r\n",
    );

    /// Lay out a `<root>/node_modules/.bin/<name>.cmd` shim pointing at
    /// `<root>/node_modules/<pkg_rel>` — the real npm install shape
    /// `parse_cmd_wrapper` expects. Target files are NOT created; canonicalize
    /// falls back to the non-canonical path (see `parse_cmd_wrapper`'s `Err`
    /// arm), so a bare `.cmd` fixture is enough — no need to fake the CLI
    /// binary/script itself.
    fn write_shim(dir: &std::path::Path, name: &str, content: &str) -> String {
        let bin_dir = dir.join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let cmd_path = bin_dir.join(format!("{name}.cmd"));
        std::fs::write(&cmd_path, content).unwrap();
        cmd_path.to_string_lossy().to_string()
    }

    #[test]
    fn resolves_native_exe_shim_directly_bypassing_cmd_exe() {
        let dir = tempfile::tempdir().unwrap();
        let cmd_path = write_shim(dir.path(), "claude", CLAUDE_EXE_SHIM);

        let (program, args) = resolve_cli_spawn_target(&cmd_path).expect("parseable shim must resolve");

        assert!(
            program.ends_with("claude.exe") || program.ends_with("claude-code\\bin\\claude.exe"),
            "expected the resolved native exe, got: {program}"
        );
        assert!(args.is_empty(), "exe shim must not prefix extra args, got: {args:?}");
        assert_ne!(program, "cmd.exe", "must not fall back to spawning cmd.exe /C for a parseable shim");
    }

    #[test]
    fn resolves_node_script_shim_to_node_plus_script_arg() {
        let dir = tempfile::tempdir().unwrap();
        let cmd_path = write_shim(dir.path(), "openclaw", NODE_SCRIPT_SHIM);

        let (program, args) = resolve_cli_spawn_target(&cmd_path).expect("parseable shim must resolve");

        assert_eq!(program, "node");
        assert_eq!(args.len(), 1, "expected exactly the script path as the sole arg: {args:?}");
        assert!(args[0].ends_with("cli.js"), "expected the resolved script path, got: {args:?}");
    }

    /// The Antigravity CLI's installer shim names its program by a variable, not relative to the shim (a user's `agy.cmd`
    /// then could not be parsed, so its sign-in never started on Windows).
    #[test]
    fn resolves_a_shim_that_names_its_exe_by_an_environment_variable() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("agy.exe");
        std::fs::write(&exe, b"").unwrap();
        let lookup = |name: &str| (name == "AGYHOME").then(|| dir.path().to_string_lossy().to_string());

        let line = "\"%AGYHOME%\\agy.exe\" %*";
        match exe_named_outright(line, lookup) {
            Some(ResolvedShim::Executable(path)) => assert_eq!(std::path::Path::new(&path), exe),
            _ => panic!("expected the exe the variable names"),
        }
        // An unset variable, a missing file and a program that is not an exe are not resolved.
        assert!(exe_named_outright(line, |_| None).is_none());
        assert!(exe_named_outright("\"%AGYHOME%\\gone.exe\" %*", lookup).is_none());
        assert!(exe_named_outright("\"%AGYHOME%\\agy.exe\"", lookup).is_none());
    }

    #[test]
    fn resolves_the_installers_agy_shim_through_resolve_cli_spawn_target() {
        let dir = tempfile::tempdir().unwrap();
        let cmd_path = dir.path().join("agy.cmd");
        // SystemRoot is set on every Windows: a real exe under it stands in for agy's.
        std::fs::write(&cmd_path, "@echo off\r\n\"%SystemRoot%\\System32\\whoami.exe\" %*\r\n").unwrap();

        let (program, args) = resolve_cli_spawn_target(&cmd_path.to_string_lossy()).expect("the shim names a real exe");

        assert!(program.to_ascii_lowercase().ends_with("system32\\whoami.exe"), "got: {program}");
        assert!(args.is_empty());
    }

    /// A `.cmd` shim given by path starts the program it names, for the std command the version probe uses too, and a bare
    /// name (`npx`) on the PATH is first found as its `.cmd` file.
    #[test]
    fn std_command_resolves_a_cmd_shim_and_a_bare_name() {
        let dir = tempfile::tempdir().unwrap();
        let cmd_path = write_shim(dir.path(), "openclaw", NODE_SCRIPT_SHIM);

        let cmd = make_cli_std_cmd(&cmd_path);
        assert_eq!(cmd.get_program(), "node");
        assert!(cmd.get_args().next().is_some_and(|a| a.to_string_lossy().ends_with("cli.js")));

        let bin = dir.path().join("node_modules").join(".bin");
        let found = find_on_path("openclaw", &bin.to_string_lossy());
        assert_eq!(found.len(), 1);
        assert!(found[0].to_string_lossy().ends_with("openclaw.cmd"));
    }

    /// A missing CLI is started as given, so the start fails with the system's own "not found" and nothing is guessed.
    #[test]
    fn a_bare_name_is_found_on_the_programs_own_path_first() {
        let own = tempfile::tempdir().unwrap();
        let tool = own.path().join("agentmux-own-path-tool.exe");
        std::fs::write(&tool, b"").unwrap();
        let own_path = own.path().to_string_lossy().into_owned();
        let (program, args) = resolve_cli_spawn_target_in("agentmux-own-path-tool", Some(&own_path)).expect("a bare name resolves");
        assert_eq!(std::path::PathBuf::from(program), tool);
        assert!(args.is_empty());
        // Without that PATH the name is on no PATH of srv's, so it is started as given.
        let (program, _) = resolve_cli_spawn_target_in("agentmux-own-path-tool", None).expect("a bare name resolves");
        assert_eq!(program, "agentmux-own-path-tool");
    }

    #[test]
    fn a_missing_bare_name_is_started_as_given() {
        let (program, args) = resolve_cli_spawn_target("agentmux-no-such-cli-xyz").expect("a bare name always resolves");
        assert_eq!(program, "agentmux-no-such-cli-xyz");
        assert!(args.is_empty());
    }

    #[test]
    fn non_cmd_path_passes_through_unchanged() {
        let (program, args) =
            resolve_cli_spawn_target(r"C:\some\native\tool.exe").expect("non-.cmd path always resolves");
        assert_eq!(program, r"C:\some\native\tool.exe");
        assert!(args.is_empty());
    }

    /// An unparseable `.cmd` shim must resolve to `None`, not a `cmd.exe /C`
    /// fallback — that fallback is exactly the invocation this resolver
    /// exists to avoid, and hangs just as indefinitely under a real ConPTY
    /// as the raw shim path did (reagent P2 on PR #2422 review). Callers
    /// decide their own fallback: `build_cli_cmd` uses the raw path (piped
    /// stdio, no hang risk); `run_cli_login_pty` fails fast instead.
    #[test]
    fn unparseable_cmd_resolves_to_none_not_cmd_exe_c() {
        let dir = tempfile::tempdir().unwrap();
        let cmd_path = write_shim(dir.path(), "weird", "@ECHO off\r\necho nothing useful here\r\n");

        assert_eq!(
            resolve_cli_spawn_target(&cmd_path),
            None,
            "must not silently fall back to the broken cmd.exe /C invocation"
        );
    }
}

#[cfg(test)]
mod lookup_tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    #[test]
    fn finds_the_first_match_in_path_order_and_lists_the_rest() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let first = touch(a.path(), "tool.exe");
        let second = touch(b.path(), "tool.exe");
        let dirs = vec![a.path().to_path_buf(), b.path().to_path_buf()];

        assert_eq!(find_in_dirs("tool", dirs.into_iter(), &[".exe"]), vec![first, second]);
    }

    #[test]
    fn a_shim_beside_an_extensionless_script_is_the_one_found() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "npm"); // the Unix shell script npm also ships on Windows
        let shim = touch(dir.path(), "npm.cmd");

        let found = find_in_dirs("npm", vec![dir.path().to_path_buf()].into_iter(), &[".exe", ".cmd", ".bat"]);

        assert_eq!(found, vec![shim]);
    }

    #[test]
    fn a_missing_cli_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(find_in_dirs("no-such-cli", vec![dir.path().to_path_buf()].into_iter(), &[".exe", ".cmd"]).is_empty());
        assert!(find_on_path("no-such-cli", &dir.path().to_string_lossy()).is_empty());
    }

    #[test]
    fn a_name_that_already_ends_in_an_extension_is_looked_up_as_given() {
        let dir = tempfile::tempdir().unwrap();
        let shim = touch(dir.path(), "agy.cmd");
        let found = find_in_dirs("agy.cmd", vec![dir.path().to_path_buf()].into_iter(), &[".exe", ".cmd"]);
        assert_eq!(found, vec![shim]);
    }

    /// A container agent's CLI is named by its locked path inside the image (`/usr/local/bin/<id>`): a name that holds a
    /// folder is never searched for on the host's PATH, and the spawn target is that path unchanged.
    #[test]
    fn a_path_with_a_folder_is_never_searched_for() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "claude");
        let dirs = || vec![dir.path().to_path_buf()].into_iter();

        assert!(find_in_dirs("/usr/local/bin/claude", dirs(), &[""]).is_empty());
        assert!(find_in_dirs(r"C:\tools\claude", dirs(), &[""]).is_empty());
        assert_eq!(resolve_cli_spawn_target("/usr/local/bin/claude"), Some(("/usr/local/bin/claude".to_string(), Vec::new())));
    }

    #[test]
    fn an_absolute_path_is_itself_when_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let tool = touch(dir.path(), if cfg!(windows) { "tool.exe" } else { "tool" });
        let elsewhere = tempfile::tempdir().unwrap();
        let path = elsewhere.path().to_string_lossy().into_owned();
        assert_eq!(find_on_path(&tool.to_string_lossy(), &path), vec![tool.clone()]);
        assert!(find_on_path(&dir.path().join("gone").to_string_lossy(), &path).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_the_execute_bit_is_not_a_cli() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes"), b"x").unwrap();
        assert!(find_in_dirs("notes", vec![dir.path().to_path_buf()].into_iter(), &[""]).is_empty());
    }

    #[test]
    fn the_std_command_starts_the_resolved_program() {
        let cmd = make_cli_std_cmd("/usr/local/bin/claude");
        assert_eq!(cmd.get_program(), "/usr/local/bin/claude");
    }
}
