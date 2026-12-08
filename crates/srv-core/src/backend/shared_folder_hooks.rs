// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The git hooks directory of a host agent in a folder a container agent can write.
//!
//! In such a folder the hooks git runs (`.git/hooks`, or the `core.hooksPath` the folder's own configuration names)
//! are not the person's: a container agent can write them, and a `git commit` by the host agent would run them. The
//! agent's git is therefore given a `core.hooksPath` ([`git_program_settings`](super::git_program_settings)) that
//! names a directory AgentMux owns, with one hook in it: `pre-push`. That hook scans what the push would publish
//! (the publish guard's own scan, when `gh-agent` has written one) and refuses a push that adds a file the
//! committed `.gitattributes` marks `filter=lfs` as anything but a valid Git LFS pointer, since `git-lfs` is not run in
//! such a folder (the `.gitattributes` in its tree are not read). The repository's own hooks are not run, and no other hook is there.
//!
//! The directory also holds `_diff`, the program `diff.external` names: git calls it for each changed file, and it
//! draws the patch with git's own `diff --no-index`, so a `git diff` still shows its patch and no diff program the
//! folder names runs. (An empty `diff.external` is no help: git tries to run a program named "" and `git diff` dies.)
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

/// Refuses a push that adds, at a path the committed `.gitattributes` marks `filter=lfs`, a file that is not a valid
/// LFS pointer, in an ordinary commit or in what a merge's resolution introduces (a combined diff). Reads the
/// attributes of the pushed commit itself (`GIT_ATTR_SOURCE`); looks at the last 200 new commits of each pushed branch.
const LFS_CHECK: &str = r#"
# A file marked filter=lfs must be a Git LFS pointer: git-lfs does not run in this folder.
lfs_pointer_ok() {
  [ "$(git cat-file -s "$1" 2>/dev/null || echo 99999)" -le 1024 ] || return 1
  git cat-file blob "$1" 2>/dev/null | awk '
    NR == 1 { if ($0 != "version https://git-lfs.github.com/spec/v1") bad = 1 }
    $1 == "oid" { if (NF == 2 && $2 ~ /^sha256:[0-9a-f]+$/ && length($2) == 71) o++; else bad = 1 }
    $1 == "size" { if (NF == 2 && $2 ~ /^[0-9]+$/) s++; else bad = 1 }
    $1 !~ /^[a-z0-9.-]+$/ || NF < 2 { bad = 1 }
    END { exit !(!bad && o == 1 && s == 1) }'
}
lfs_in_commit() {
  commit=$1
  git -c core.quotePath=false diff-tree -c -r --no-renames --root --no-commit-id "$commit" 2>/dev/null |
  while IFS="$(printf '\t')" read -r meta path; do
    [ -n "$path" ] || continue
    set -- $meta
    eval "blob=\${$(($# - 1))}"
    case "$blob" in *[!0]*) ;; *) continue ;; esac
    [ "$(git cat-file -t "$blob" 2>/dev/null)" = blob ] || continue
    mark=$(printf '%s\n' "$path" | GIT_ATTR_SOURCE="$commit" git check-attr --stdin filter 2>/dev/null)
    case "$mark" in *": filter: lfs") ;; *) continue ;; esac
    if ! lfs_pointer_ok "$blob"; then
      echo "publish guard: $path is marked filter=lfs but is not a valid Git LFS pointer, and git-lfs does not run in this shared folder; push refused" >&2
      exit 1
    fi
  done
}
feed | while read -r lref lsha rref rsha; do
  [ -n "$lsha" ] || continue
  case "$lsha" in *[!0]*) ;; *) continue ;; esac
  # An old remote sha this clone does not have (the branch moved) gives no range: look at what no remote has.
  range="$lsha --not --remotes"
  case "$rsha" in ''|*[!0]*) if git cat-file -e "$rsha^{commit}" 2>/dev/null; then range="$rsha..$lsha"; fi ;; esac
  for c in $(git rev-list -n 200 $range 2>/dev/null); do
    lfs_in_commit "$c" || exit 1
  done
done || exit 1
exit 0
"#;

/// The program `diff.external` names, called as `_diff path old-file old-hex old-mode new-file new-hex new-mode`: the
/// patch of the two files drawn by git itself (`--no-ext-diff`, `--no-textconv`), under the file's own name.
const DIFF_PROGRAM: &str = r#"#!/bin/sh
# AgentMux shared-folder diff: git's own patch of the two files, so no diff program of the folder runs.
echo "diff --git a/$1 b/$1"
case "$4:$7" in
  .:*) echo "new file mode $7" ;;
  *:.) echo "deleted file mode $4" ;;
  *) if [ "$4" != "$7" ]; then echo "old mode $4"; echo "new mode $7"; fi ;;
esac
git diff --no-index --no-ext-diff --no-textconv --no-color -- "$2" "$5" | P="$1" awk '
!s && /^--- / { s = 1; if ($0 ~ /^--- "?a\//) print "--- a/" ENVIRON["P"]; else print; next }
s == 1 && /^\+\+\+ / { s = 2; if ($0 ~ /^\+\+\+ "?b\//) print "+++ b/" ENVIRON["P"]; else print; next }
s || /^Binary files/ { print }'
exit 0
"#;

/// The value of `diff.external` for the hooks directory `hooks` (as git there names it): the directory's `_diff`, run by
/// `sh` with the path quoted, since git runs the value through a shell when it has a quote in it. With no real
/// directory (`/dev/null`) it is the same command in a line (git's own `--no-index` patch, under the temporary files'
/// names), which needs no file there.
pub fn diff_command(hooks: &str) -> String {
    if hooks == "/dev/null" {
        return r#"sh -c 'git diff --no-index --no-ext-diff --no-textconv --no-color -- "$2" "$5"; exit 0' _"#.to_string();
    }
    let path = format!("{}/_diff", hooks.replace('\\', "/").trim_end_matches('/'));
    format!("sh '{}'", path.replace('\'', "'\\''"))
}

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

/// The directory for git run on this machine (`wsl` false) or in a distro, under `home`, holding the one hook and `_diff`. Written
/// again when it differs; a directory that cannot be written is still named, and holds no hook, so none runs.
pub fn dir_in(home: &Path, guard: Option<&Path>, wsl: bool) -> PathBuf {
    let dir = home.join("git-shared-hooks").join(if wsl { "wsl" } else { "host" });
    let guard_text = guard.and_then(|dir| std::fs::read_to_string(dir.join("pre-push")).ok());
    let script = pre_push_script(guard_text.as_deref(), wsl);
    for (name, text) in [("pre-push", script.as_str()), ("_diff", DIFF_PROGRAM)] {
        if let Err(err) = write_script(&dir, name, text) {
            tracing::warn!(dir = %dir.display(), name, %err, "shared-folder hooks: a file was not written; a hook that is missing does not run");
        }
    }
    dir
}

fn write_script(dir: &Path, name: &str, script: &str) -> std::io::Result<()> {
    let hook = dir.join(name);
    if std::fs::read_to_string(&hook).is_ok_and(|have| have == script) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".{name}.new"));
    std::fs::write(&temp, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&temp, &hook)
}
