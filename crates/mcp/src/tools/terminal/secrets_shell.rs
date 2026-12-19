// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which shell a job runs in, for telling an agent how its Vault secrets are
//! read: the shell it ran in, the variable names they went in under, that
//! shell's syntax for reading them, and the placeholder forms in the command
//! that shell does not expand. Split out of `terminal.rs` when it grew past
//! the file-size gate.

use super::super::args::arg_str;
use serde_json::{json, Value};

/// The shell a job runs in, for telling the agent how its secrets are read.
/// A `run` with secrets (and every background `run`) is a pipe job, not the
/// terminal drawer: srv runs it through cmd.exe on Windows and `sh -c`
/// elsewhere locally (`shell_node.rs`), through the distro's `sh -c` in WSL
/// (`remote::wsl::launch`), and through the remote host's login shell over
/// SSH (`remote::ssh::launch_exec`). Which of those ran is decided here, from
/// the connection the agent asked for, the same way srv decides it. One
/// reach limit: srv refuses to deliver Vault values over WSL or SSH
/// (`shell_secrets.rs`), so a run given environment secrets only ever runs
/// locally; the WSL and remote labels serve capture-only runs there, whose
/// answers name the shell without listing variables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum JobShell {
    /// Local on Windows: cmd.exe, which expands `%NAME%` only.
    Cmd,
    /// Local elsewhere or in WSL: `sh -c`, which expands `$NAME` and `${NAME}`.
    Posix,
    /// Over SSH: the remote login shell (bash, zsh, fish, …), not known here.
    Remote,
}

pub(super) fn job_shell(connection: Option<&str>) -> JobShell {
    match connection.filter(|c| *c != "local") {
        None if cfg!(windows) => JobShell::Cmd,
        None => JobShell::Posix,
        Some(c) if c.starts_with("wsl://") => JobShell::Posix,
        Some(_) => JobShell::Remote,
    }
}

/// What to call the job's shell in an answer: the shell itself, and where.
pub(super) fn job_shell_label(connection: Option<&str>) -> &'static str {
    match job_shell(connection) {
        JobShell::Cmd => "cmd.exe",
        JobShell::Posix if connection.is_some_and(|c| c.starts_with("wsl://")) => "sh in the distro",
        JobShell::Posix => "sh",
        JobShell::Remote => "the remote host's login shell",
    }
}

/// The environment variable names `run` gives the command, sorted so an
/// answer reads the same however the agent ordered them: the names the Vault
/// values themselves go in under (`secrets`), and the names holding the path
/// to a file with the value in it (`secret_files`) — the two are told apart,
/// because a file's variable holds its path, not its value.
fn secret_var_names(arguments: &Value) -> (Vec<String>, Vec<String>) {
    let names_of = |key: &str| {
        let mut names: Vec<String> = arguments.get(key).and_then(Value::as_object).into_iter().flat_map(|o| o.keys().cloned()).collect();
        names.sort();
        names.dedup();
        names
    };
    (names_of("secrets"), names_of("secret_files"))
}

/// The forms in `command` that name a given secret but that `shell` does not
/// expand, so the placeholder went in literally (or, in `sh`, expanded the
/// wrong variable): `$NAME`/`$env:NAME` under cmd.exe, `%NAME%`/`$env:NAME`
/// under `sh`. Only the given names are looked for, and only names — never a
/// value — come back. A form a child shell the command itself starts in the
/// same step would expand is not flagged: `pwsh -Command "...$env:NAME..."`
/// under cmd.exe
/// passes the expression through for PowerShell to read from the inherited
/// environment, and `bash -c '...$NAME...'` likewise under a POSIX shell.
/// Under a POSIX outer shell a `$env:NAME` reaches PowerShell intact only
/// inside single quotes or when its dollar sign is escaped with an odd number
/// of backslashes, so only those occurrences are exempt there.
pub(super) fn unexpanded_forms(command: &str, names: &[String], shell: JobShell) -> Vec<String> {
    let (steps, quoted) = scan_quotes(command, shell);
    let mut forms: Vec<String> = Vec::new();
    for name in names {
        let wrong: Vec<String> = match shell {
            JobShell::Cmd => vec![format!("${{{name}}}"), format!("$env:{name}"), format!("${name}")],
            JobShell::Posix | JobShell::Remote => vec![format!("$env:{name}"), format!("%{name}%")],
        };
        forms.extend(wrong.into_iter().filter(|f| {
            let at = occurrences(command, f);
            !at.is_empty() && !at.iter().all(|&pos| child_expands_at(pos, f, shell, &steps, &quoted, command))
        }));
    }
    forms.sort();
    forms.dedup();
    forms
}

/// The byte positions at which `command` holds `form` as a whole reference.
/// The bare forms (`$NAME`, `$env:NAME`) need a boundary after the name —
/// the next character must not continue an identifier — or `$API_KEY_2`
/// would pass for the secret `API_KEY`. The bracketed forms (`${NAME}`,
/// `%NAME%`) are delimited by their closing character. A `$` form whose
/// dollar is the second half of a `$$` pair is no placeholder either: pairs
/// are consumed left to right, so in `$$$NAME` the third dollar starts a
/// reference while the second ends a pair, and an escaped dollar (`\$`)
/// pairs with nothing. Only the second-of-a-pair case is skipped; what
/// follows it is literal text for this scan.
fn occurrences(command: &str, form: &str) -> Vec<usize> {
    let bare = form.starts_with('$') && !form.starts_with("${");
    command
        .match_indices(form)
        .filter(|(at, _)| {
            let left_ok = !(form.starts_with('$') && *at > 0 && second_of_pair(command.as_bytes(), *at));
            let right_ok = !bare || command[at + form.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            left_ok && right_ok
        })
        .map(|(at, _)| at)
        .collect()
}

/// Whether the `$` at `at` is consumed as the second half of a `$$` pair:
/// counting back over the unescaped `$` run before it, an odd run leaves it
/// paired with the dollar right before it. An escaped dollar (an odd number
/// of backslashes before it) pairs with nothing and ends the run.
fn second_of_pair(bytes: &[u8], at: usize) -> bool {
    let mut run = 0;
    let mut j = at;
    while j > 0 && bytes[j - 1] == b'$' {
        let escaped = bytes[..j - 1].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1;
        if escaped {
            break;
        }
        run += 1;
        j -= 1;
    }
    run % 2 == 1
}

/// One quote-aware pass over `command`, yielding the two things the warning
/// scan needs: the steps of the command, and the byte ranges inside single
/// quotes.
///
/// Steps split on `;`, `&&`, `||`, `|`, a bracket or a newline — but only
/// outside quotes: a separator inside a child shell's own quoted script
/// (`bash -c "cd app && deploy ..."`) belongs to that script, not to the
/// outer command line, so it does not end the step that started the child.
/// Each step carries the child shell it itself starts, if any (see
/// [`command_position_shell`]); a step's shell exempts only the placeholders
/// in that step, because the other steps run under the outer shell and never
/// receive them.
///
/// Single-quoted ranges are the text a POSIX outer shell passes to a child
/// shell untouched, because nothing expands inside `'...'`. An apostrophe
/// inside double quotes is literal text there, not a quote open, and a
/// backslash escapes the next byte outside single quotes, so neither starts
/// or ends a span — and neither lets a quoted separator split a step.
///
/// The quoting rules are the outer shell's: under cmd.exe an apostrophe is
/// ordinary text (it neither opens a span nor swallows the `&&` after it),
/// a backslash escapes nothing, and only double quotes group. A quote left
/// unbalanced makes the rest of the line its quoted text — one step, one
/// span to the end — which is how the shell itself would read the line.
fn scan_quotes(command: &str, shell: JobShell) -> (Vec<(std::ops::Range<usize>, Option<String>)>, Vec<(usize, usize)>) {
    #[derive(PartialEq)]
    enum Quote {
        Bare,
        Single,
        Double,
    }
    let mut steps = Vec::new();
    let mut spans = Vec::new();
    let mut state = Quote::Bare;
    let mut open: Option<usize> = None;
    let mut lo = 0;
    let mut chars = command.char_indices();
    while let Some((at, c)) = chars.next() {
        match state {
            Quote::Bare => match c {
                '\\' if shell != JobShell::Cmd => {
                    chars.next();
                }
                '\'' if shell != JobShell::Cmd => {
                    state = Quote::Single;
                    open = Some(at + 1);
                }
                '"' => state = Quote::Double,
                ';' | '&' | '|' | '(' | ')' | '\n' => {
                    steps.push((lo..at, command_position_shell(&command[lo..at])));
                    lo = at + c.len_utf8();
                }
                _ => {}
            },
            Quote::Single => {
                if c == '\'' {
                    state = Quote::Bare;
                    spans.push((open.take().unwrap_or(at), at));
                }
            }
            Quote::Double => match c {
                '\\' if shell != JobShell::Cmd => {
                    chars.next();
                }
                '"' => state = Quote::Bare,
                _ => {}
            },
        }
    }
    if let Some(start) = open {
        spans.push((start, command.len()));
    }
    steps.push((lo..command.len(), command_position_shell(&command[lo..])));
    (steps, spans)
}

/// The known shell program a step starts, when its first word is one.
fn command_position_shell(step: &str) -> Option<String> {
    let word = step.split_whitespace().next()?;
    let word = word.trim_matches(|c| c == '"' || c == '\'');
    let base = word.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let base = base.strip_suffix(".exe").unwrap_or(&base);
    ["pwsh", "powershell", "bash", "sh", "zsh", "cmd"].contains(&base).then(|| base.to_string())
}

/// Whether the child shell `child` that one step starts expands the
/// placeholder form `form` (a `$NAME`, `${NAME}`, `$env:NAME` or `%NAME%`
/// built by [`unexpanded_forms`]): PowerShell reads `$env:NAME`, a POSIX
/// shell `$NAME`/`${NAME}`, and cmd.exe `%NAME%`.
fn child_expands(form: &str, child: Option<&str>) -> bool {
    match (form.starts_with("$env:"), form.starts_with('%')) {
        (true, _) => matches!(child, Some("pwsh" | "powershell")),
        (_, true) => child == Some("cmd"),
        _ => matches!(child, Some("bash" | "sh" | "zsh")),
    }
}

/// Whether the dollar sign at `at` is escaped for a POSIX outer shell by an
/// odd number of immediately preceding backslashes.
fn posix_escaped_dollar(command: &str, at: usize) -> bool {
    let mut backslashes = 0;
    let mut pos = at;
    while pos > 0 && command.as_bytes()[pos - 1] == b'\\' {
        backslashes += 1;
        pos -= 1;
    }
    backslashes % 2 == 1
}

/// Whether the occurrence of `form` at byte `at` reaches the child shell of
/// its own step still intact for it to expand. A `$env:NAME` under a POSIX outer
/// shell reaches PowerShell intact inside single quotes or when its dollar
/// sign is escaped with an odd number of backslashes. Otherwise the outer
/// shell expands `$env` first (to empty, typically) and PowerShell sees
/// `:NAME`. Under cmd.exe nothing expands `$...`, so the outer shell's quoting
/// does not matter there.
fn child_expands_at(
    at: usize,
    form: &str,
    shell: JobShell,
    steps: &[(std::ops::Range<usize>, Option<String>)],
    quoted: &[(usize, usize)],
    command: &str,
) -> bool {
    let child = steps.iter().find(|(range, _)| range.contains(&at)).and_then(|(_, child)| child.as_deref());
    child_expands(form, child)
        && !(form.starts_with("$env:")
            && shell != JobShell::Cmd
            && !quoted.iter().any(|&(lo, hi)| lo <= at && at < hi)
            && !posix_escaped_dollar(command, at))
}

/// What a `run` with secrets says about its shell: which shell ran the
/// command, the variable names the secrets went in under, that shell's syntax
/// for reading them, and a warning for any placeholder in the command that
/// shell does not expand. Names only, never a value.
pub(super) fn secrets_note(arguments: &Value, command: &str) -> String {
    let connection = arg_str(arguments, "connection");
    let shell = job_shell(connection);
    let label = job_shell_label(connection);
    let (values, files) = secret_var_names(arguments);
    let mut note = format!("Ran in {label}.");
    if !values.is_empty() {
        let read_as = match shell {
            JobShell::Cmd => format!("cmd.exe reads them as %NAME% (e.g. %{0}%)", values[0]),
            JobShell::Posix => format!("sh reads them as $NAME (e.g. ${0})", values[0]),
            JobShell::Remote => format!("a POSIX login shell (bash, zsh) reads them as $NAME (e.g. ${0})", values[0]),
        };
        note.push_str(&format!(" The secrets are environment variables ({}) in its environment: {read_as}.", values.join(", ")));
    }
    if !files.is_empty() {
        note.push_str(&format!(" secret_files put the path to the file holding each value in environment variable(s) ({}).", files.join(", ")));
    }
    let mut names = values;
    names.extend(files);
    let forms = unexpanded_forms(command, &names, shell);
    if !forms.is_empty() {
        let warning = match shell {
            JobShell::Cmd => "cmd.exe does not expand that form, so it went in literally; use %NAME%".to_string(),
            JobShell::Posix => "sh does not expand that form, so the secret did not reach the command that way; use $NAME".to_string(),
            JobShell::Remote => "a POSIX login shell does not expand that form, so the secret may not have reached the command that way; use $NAME".to_string(),
        };
        note.push_str(&format!(" Warning: {} in the command names a secret in a form {warning}.", forms.join(", ")));
    }
    note
}

/// Adds the shell a secrets run ran in to its answer: a `shell` field naming
/// it, and [`secrets_note`] appended to the answer's note.
pub(super) fn say_which_shell(out: &mut Value, arguments: &Value, command: &str) {
    out["shell"] = json!(job_shell_label(arg_str(arguments, "connection")));
    let note = secrets_note(arguments, command);
    match out.get_mut("note") {
        Some(Value::String(existing)) => *existing = format!("{existing} {note}"),
        _ => out["note"] = json!(note),
    }
}
