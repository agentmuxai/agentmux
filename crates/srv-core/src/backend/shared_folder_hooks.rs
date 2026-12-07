// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The git hooks directory of a host agent in a folder a container agent can write.
//!
//! In such a folder the hooks git runs (`.git/hooks`, or the `core.hooksPath` the folder's own configuration names)
//! are not the person's: a container agent can write them, and a `git commit` by the host agent would run them. The
//! agent's git is therefore given a `core.hooksPath` ([`git_program_settings`](super::git_program_settings)) that
//! names a directory AgentMux owns, with one hook in it: `pre-push`. That hook scans what the push would publish
//! (the publish guard's own scan, when `gh-agent` has written one) and refuses a push that adds a file the
//! committed `.gitattributes` marks `filter=lfs` as anything but a Git LFS pointer, since `git-lfs` is not run in
//! such a folder (its attributes are not read). The repository's own hooks are not run, and no other hook is there.
//!
//! The directory is written at spawn, from the publish guard's hook when there is one with its call to the
//! repository's own hook taken out. A WSL shell is given a copy that finds the guard's programs through `wslpath`.

use std::path::{Path, PathBuf};

/// The line `gh-agent` writes into the pre-push hook that runs the repository's own hook of that name.
const DELEGATE: &str = "_delegate";
/// The line of the guard's hook that calls `gh-agent` on a `PATH` of its own.
const PATH_CALL: &str = "  feed | gh-agent pre-push \"$1\" \"$2\" || exit $?";
/// The marker the directory's hook carries.
const MARKER: &str = "# AgentMux shared-folder pre-push";

/// What the hook starts with when there is no publish guard: the pushed refs, read once.
const NO_GUARD: &str = "#!/bin/sh
input=$(cat)
feed() { if [ -n \"$input\" ]; then printf '%s\\n' \"$input\"; fi; }
";

/// Refuses a push that adds, at a path the committed `.gitattributes` marks `filter=lfs`, a file that is not an LFS
/// pointer. Reads the attributes of the pushed commit itself (`GIT_ATTR_SOURCE`); looks at the last 200 new commits of
/// each pushed branch.
const LFS_CHECK: &str = r#"
# A file marked filter=lfs must be a Git LFS pointer: git-lfs does not run in this folder.
lfs_marker='version https://git-lfs.github.com/spec/v1'
lfs_in_commit() {
  git -c core.quotePath=false diff-tree -r --no-renames --diff-filter=AM --root --no-commit-id "$1" 2>/dev/null |
  while read -r _ _ _ blob _ path; do
    [ -n "$path" ] || continue
    mark=$(printf '%s\n' "$path" | GIT_ATTR_SOURCE="$1" git check-attr --stdin filter 2>/dev/null)
    case "$mark" in *": filter: lfs") ;; *) continue ;; esac
    head=$(git cat-file blob "$blob" 2>/dev/null | head -c "${#lfs_marker}")
    if [ "$head" != "$lfs_marker" ]; then
      echo "publish guard: $path is marked filter=lfs but is not a Git LFS pointer, and git-lfs does not run in this shared folder; push refused" >&2
      exit 1
    fi
  done
}
feed | while read -r lref lsha rref rsha; do
  [ -n "$lsha" ] || continue
  case "$lsha" in *[!0]*) ;; *) continue ;; esac
  case "$rsha" in ''|*[!0]*) range="$rsha..$lsha" ;; *) range="$lsha --not --remotes" ;; esac
  for c in $(git rev-list -n 200 $range 2>/dev/null); do
    lfs_in_commit "$c" || exit 1
  done
done || exit 1
exit 0
"#;

/// The hook for a directory: `guard` is the publish guard's own `pre-push` text (none when `gh-agent` has not written
/// one), `wsl` that it runs in a WSL distro.
pub fn pre_push_script(guard: Option<&str>, wsl: bool) -> String {
    let mut out = String::new();
    match guard {
        Some(text) => {
            for line in text.lines().filter(|l| !l.contains(DELEGATE)) {
                out.push_str(&if wsl { wsl_line(line) } else { line.to_string() });
                out.push('\n');
            }
        }
        None => out.push_str(NO_GUARD),
    }
    out.push_str(MARKER);
    out.push_str(": the publish guard's scan and the Git LFS check; the repository's own hooks are not run\n");
    out.push_str(LFS_CHECK);
    out
}

/// `line` of the guard's hook as a distro runs it: the Windows programs it names are found with `wslpath`, and a
/// distro with no `gh-agent` of its own says so and goes ahead.
fn wsl_line(line: &str) -> String {
    for name in ["node", "cli"] {
        if let Some(path) = line.strip_prefix(&format!("{name}='")).and_then(|rest| rest.strip_suffix('\'')) {
            return format!("{name}=$(wslpath -u '{path}' 2>/dev/null)");
        }
    }
    if line == PATH_CALL {
        return "  if command -v gh-agent >/dev/null 2>&1; then feed | gh-agent pre-push \"$1\" \"$2\" || exit $?; else echo \"publish guard: gh-agent is not in this distro; this push was not scanned\" >&2; fi".to_string();
    }
    line.to_string()
}

/// The directory for git run on this machine (`wsl` false) or in a distro, under `home`, holding the one hook. Written
/// again when it differs; a directory that cannot be written is still named, and holds no hook, so none runs.
pub fn dir_in(home: &Path, guard: Option<&Path>, wsl: bool) -> PathBuf {
    let dir = home.join("git-shared-hooks").join(if wsl { "wsl" } else { "host" });
    let guard_text = guard.and_then(|dir| std::fs::read_to_string(dir.join("pre-push")).ok());
    let script = pre_push_script(guard_text.as_deref(), wsl);
    if let Err(err) = write_hook(&dir, &script) {
        tracing::warn!(dir = %dir.display(), %err, "shared-folder hooks: the pre-push hook was not written; no hook runs there");
    }
    dir
}

fn write_hook(dir: &Path, script: &str) -> std::io::Result<()> {
    let hook = dir.join("pre-push");
    if std::fs::read_to_string(&hook).is_ok_and(|have| have == script) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(".pre-push.new");
    std::fs::write(&temp, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&temp, &hook)
}

#[cfg(test)]
#[path = "shared_folder_hooks_tests.rs"]
mod tests;
