// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The files a Claude Code session reads by itself at startup, listed for the
//! "Given to the agent" card
//! (SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30.md §4,
//! phase LC2). Before this the card showed only what the SessionStart hook
//! carried, while the CLI had also loaded the user's `CLAUDE.md`, every
//! `CLAUDE.md` up the folder tree (the hand-maintained
//! `~/.agentmux/agents/CLAUDE.md` among them), their `@imports`, the skill
//! listing and the MCP servers.
//!
//! This mirrors Claude Code's documented loading rules: it is what the CLI
//! *should* have read, not proof that it did.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Claude Code follows `@imports` this many hops deep.
const MAX_IMPORT_DEPTH: usize = 5;

/// Who writes a file: AgentMux, the user (a file in the agent's own
/// workspace that AgentMux doesn't manage), or someone else (outside the
/// workspace and not written by AgentMux, e.g. the hand-maintained shared
/// `agents/CLAUDE.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Agentmux,
    User,
    External,
}

impl Owner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agentmux => "agentmux",
            Self::User => "user",
            Self::External => "external",
        }
    }
}

/// One startup item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupFile {
    /// `user_instructions`, `instructions`, `instructions_import`, `skills`
    /// or `mcp_servers`.
    pub role: &'static str,
    /// Shown in the card: `~/…` for a path under the home dir.
    pub name: String,
    pub path: PathBuf,
    pub owner: Owner,
    /// The text as read; empty for the skills and MCP items, which list.
    pub text: String,
    /// For the skills and MCP items: how many are listed.
    pub count: Option<usize>,
    /// AgentMux sections the file carries: `global_memory`, `skills_index`.
    pub contains: Vec<&'static str>,
}

/// Claude's startup files for a session in `cwd`, in the order the CLI loads
/// them: the user's `CLAUDE.md` (in `config_dir`, else `~/.claude`), then
/// each folder from the filesystem root down to `cwd` (its `CLAUDE.md`,
/// `.claude/CLAUDE.md`, `CLAUDE.local.md`), each file followed by what it
/// imports; then the skill listing and the MCP servers of `cwd`.
pub fn claude_startup_files(cwd: &Path, config_dir: Option<&Path>, home: Option<&Path>) -> Vec<StartupFile> {
    claude_startup_files_with_ancestors(cwd, config_dir, home, cwd.ancestors())
}

/// [`claude_startup_files`] for a host agent. In a folder a container agent can write
/// (`mcp_folder_rule`), the CLI is started with AgentMux's own MCP config and not the folder's
/// `.mcp.json`, so the servers listed are that config's.
pub fn host_startup_files(cwd: &Path, agent: &str, config_dir: Option<&Path>, home: Option<&Path>) -> Vec<StartupFile> {
    let folder = cwd.to_string_lossy();
    let Some(own) = crate::backend::host_agent_files::dir_of(&folder, agent) else {
        return claude_startup_files(cwd, config_dir, home);
    };
    // There the CLI reads the person's own `CLAUDE.md` and what AgentMux keeps for the agent outside the
    // folder (`host_agent_files`): its instructions, its skills and its MCP config. Nothing of the folder's.
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    let user_md = config_dir.map(Path::to_path_buf).or_else(|| home.map(|h| h.join(".claude"))).map(|d| d.join("CLAUDE.md"));
    if let Some(p) = user_md {
        add_instructions(&p, "user_instructions", cwd, home, 0, &mut seen, &mut out, None);
    }
    add_instructions(&crate::backend::host_agent_files::instructions_path(&own), "instructions", cwd, home, 0, &mut seen, &mut out, None);
    out.extend(own_skills_item(&crate::backend::host_agent_files::plugin_dir(&own), home));
    out.extend(mcp_item(&crate::backend::mcp_config_file::host_config_path(&folder, agent), home, None));
    out
}

/// The skills and commands AgentMux gives a host agent from `plugin`, its own folder outside the agent's
/// working folder: one item with a count, as [`skills_item`] is for a working folder.
fn own_skills_item(plugin: &Path, home: Option<&Path>) -> Option<StartupFile> {
    let entries = |dir: &str| std::fs::read_dir(plugin.join(dir)).into_iter().flatten().flatten();
    let count = entries("commands").filter(|e| e.path().extension().is_some_and(|x| x == "md")).count()
        + entries("skills").filter(|e| e.path().join("SKILL.md").is_file()).count();
    (count > 0).then(|| StartupFile {
        role: "skills",
        name: format!("Skills ({count}) in {}", display_name(plugin, home)),
        path: plugin.to_path_buf(),
        owner: Owner::Agentmux,
        text: String::new(),
        count: Some(count),
        contains: Vec::new(),
    })
}

pub fn claude_startup_files_with_ancestors<'a>(
    cwd: &Path,
    config_dir: Option<&Path>,
    home: Option<&Path>,
    ancestors: impl Iterator<Item = &'a Path>,
) -> Vec<StartupFile> {
    startup_files_confined(cwd, config_dir, home, ancestors, None)
}

/// The startup files of a container agent's workspace, which the container can write: only files that
/// resolve (symlinks and `@` imports followed) to somewhere inside the workspace are read, so nothing
/// it plants there makes srv read another path on the host.
pub fn workspace_startup_files(workspace: &Path) -> Vec<StartupFile> {
    let Ok(root) = std::fs::canonicalize(workspace) else { return Vec::new() };
    startup_files_confined(workspace, None, None, std::iter::once(workspace), Some(&root))
}

/// `confine`: the canonical folder every file read must resolve inside, or `None` for no limit.
fn startup_files_confined<'a>(
    cwd: &Path,
    config_dir: Option<&Path>,
    home: Option<&Path>,
    ancestors: impl Iterator<Item = &'a Path>,
    confine: Option<&Path>,
) -> Vec<StartupFile> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let user_md = config_dir
        .map(Path::to_path_buf)
        .or_else(|| home.map(|h| h.join(".claude")))
        .map(|d| d.join("CLAUDE.md"));
    if let Some(p) = user_md {
        add_instructions(&p, "user_instructions", cwd, home, 0, &mut seen, &mut out, confine);
    }
    let mut dirs: Vec<&Path> = ancestors.collect();
    // "Up to, but not including, the root directory."
    dirs.retain(|d| d.parent().is_some());
    dirs.reverse();
    for dir in dirs {
        for name in ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"] {
            add_instructions(&dir.join(name), "instructions", cwd, home, 0, &mut seen, &mut out, confine);
        }
    }
    if let Some(skills) = skills_item(cwd, home, confine) {
        out.push(skills);
    }
    if let Some(mcp) = mcp_item(&cwd.join(".mcp.json"), home, confine) {
        out.push(mcp);
    }
    out
}

/// Whether `path` resolves inside the `confine` folder. For the skill listing, which reads no content (a
/// count of names); file contents go through `confined_read`, which checks the file it opened.
fn within(path: &Path, confine: Option<&Path>) -> bool {
    match confine {
        None => true,
        Some(root) => std::fs::canonicalize(path).is_ok_and(|resolved| resolved.starts_with(root)),
    }
}

fn add_instructions(
    path: &Path,
    role: &'static str,
    cwd: &Path,
    home: Option<&Path>,
    depth: usize,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<StartupFile>,
    confine: Option<&Path>,
) {
    let Some(text) = crate::backend::confined_read::read_to_string_within(path, confine) else { return };
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(key) {
        return;
    }
    let owner = owner_of(path, &text, cwd);
    let contains = contains(&text);
    let imports = if depth < MAX_IMPORT_DEPTH { imports_of(&text, path, home) } else { Vec::new() };
    out.push(StartupFile {
        role,
        name: display_name(path, home),
        path: path.to_path_buf(),
        owner,
        text,
        count: None,
        contains,
    });
    for import in imports {
        add_instructions(&import, "instructions_import", cwd, home, depth + 1, seen, out, confine);
    }
}

fn owner_of(path: &Path, text: &str, cwd: &Path) -> Owner {
    let agentmux_written = text.contains(crate::backend::agent_config::CLAUDE_MD_MANAGED_MARKER)
        || text.contains("AgentMux: intentionally empty")
        || path == cwd.join(crate::backend::agent_config::AGENTMUX_MEMORY_FILENAME);
    if agentmux_written {
        Owner::Agentmux
    } else if path.starts_with(cwd) {
        Owner::User
    } else {
        Owner::External
    }
}

fn contains(text: &str) -> Vec<&'static str> {
    let mut c = Vec::new();
    if text.contains("# [AgentMux System] ") || text.contains("# [Workspace] ") {
        c.push("global_memory");
    }
    if text.starts_with("# Available Skills") || text.contains("\n# Available Skills") {
        c.push("skills_index");
    }
    c
}

/// `@path` imports in `text`, resolved against the importing file's folder
/// (`~/` against the home dir), skipping fenced and inline code, which
/// Claude Code doesn't evaluate. Only files that exist.
fn imports_of(text: &str, file: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let base = file.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        // Odd segments between backticks are inline code.
        for (i, segment) in line.split('`').enumerate() {
            if i % 2 == 1 {
                continue;
            }
            for token in segment.split_whitespace() {
                let Some(raw) = token.strip_prefix('@') else { continue };
                let raw = raw.trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | ')' | ']'));
                if raw.is_empty() || raw.contains("://") {
                    continue;
                }
                let path = match (raw.strip_prefix("~/"), home) {
                    (Some(rest), Some(h)) => h.join(rest),
                    (Some(_), None) => continue,
                    (None, _) => {
                        let p = Path::new(raw);
                        if p.is_absolute() { p.to_path_buf() } else { base.join(p) }
                    }
                };
                if path.is_file() {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// The skill listing Claude Code builds from `.claude/commands/*.md` and
/// `.claude/skills/*/SKILL.md`: one item with a count, no text (the CLI lists
/// each by name and description).
fn skills_item(cwd: &Path, home: Option<&Path>, confine: Option<&Path>) -> Option<StartupFile> {
    if !within(&cwd.join(".claude"), confine) {
        return None;
    }
    let mut count = 0usize;
    // In a container's workspace, which the container can change, each folder and file counted must itself
    // resolve inside it: a link to a host folder isn't listed.
    let inside = |p: &Path| within(p, confine);
    let commands = cwd.join(".claude/commands");
    if let Some(entries) = inside(&commands).then(|| std::fs::read_dir(&commands).ok()).flatten() {
        count += entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "md") && inside(&e.path()))
            .count();
    }
    let skills = cwd.join(".claude/skills");
    if let Some(entries) = inside(&skills).then(|| std::fs::read_dir(&skills).ok()).flatten() {
        count += entries
            .flatten()
            .filter(|e| {
                let skill = e.path().join("SKILL.md");
                inside(&e.path()) && inside(&skill) && skill.is_file()
            })
            .count();
    }
    (count > 0).then(|| StartupFile {
        role: "skills",
        name: format!("Skills ({count}) in {}", display_name(&cwd.join(".claude"), home)),
        path: cwd.join(".claude"),
        owner: if cwd.join(crate::backend::agent_config::MANAGED_SKILL_FILES_MANIFEST).is_file() {
            Owner::Agentmux
        } else {
            Owner::User
        },
        text: String::new(),
        count: Some(count),
        contains: Vec::new(),
    })
}

/// The MCP servers in the config at `path`, by name only: the file carries the
/// agent's signing keys, so its text never leaves this function.
fn mcp_item(path: &Path, home: Option<&Path>, confine: Option<&Path>) -> Option<StartupFile> {
    let path = path.to_path_buf();
    let json: serde_json::Value = serde_json::from_str(&crate::backend::confined_read::read_to_string_within(&path, confine)?).ok()?;
    let names: Vec<&str> = json.get("mcpServers")?.as_object()?.keys().map(String::as_str).collect();
    if names.is_empty() {
        return None;
    }
    Some(StartupFile {
        role: "mcp_servers",
        name: format!("MCP servers: {} ({})", names.join(", "), display_name(&path, home)),
        path,
        owner: if names.contains(&"agentmux") { Owner::Agentmux } else { Owner::User },
        text: String::new(),
        count: Some(names.len()),
        contains: Vec::new(),
    })
}

/// `~/x/y` for a path under `home`, else the path; forward slashes.
fn display_name(path: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    };
    shown.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// A tree like a real agent's: home/.agentmux/agents/CLAUDE.md (shared,
    /// hand-maintained), the agent's own foreign CLAUDE.md importing
    /// AGENTMUX_MEMORY.md, a config-dir CLAUDE.md, skills and .mcp.json.
    fn agent_tree() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let agents = home.join(".agentmux/agents");
        let cwd = agents.join("clamk-0612a");
        let config = home.join(".agentmux/channels/c/identities/x/claude");
        write(&agents.join("CLAUDE.md"), "# Jekt rules\n");
        write(&cwd.join("CLAUDE.md"), "# Available Skills\n\n@.claude/AGENTMUX_MEMORY.md\n");
        write(
            &cwd.join(".claude/AGENTMUX_MEMORY.md"),
            "# Memory\n# [AgentMux System] App API\n\n# Available Skills\n",
        );
        write(&config.join("CLAUDE.md"), "AgentMux: intentionally empty.\n");
        write(&cwd.join(".claude/commands/tdd.md"), "x");
        write(&cwd.join(".claude/commands/code-review.md"), "x");
        write(&cwd.join(".claude/skills/run/SKILL.md"), "x");
        write(&cwd.join(".claude/.agentmux-managed-skill-files.json"), "[]");
        write(
            &cwd.join(".mcp.json"),
            r#"{"mcpServers":{"agentmux":{"env":{"AGENTMUX_JEKT_KEY":"secret"}}}}"#,
        );
        (t, home, cwd, config)
    }

    #[test]
    fn lists_what_claude_loads_in_order_with_owners() {
        let (tree, home, cwd, config) = agent_tree();
        let files = claude_startup_files_with_ancestors(
            &cwd, Some(&config), Some(&home), cwd.ancestors().take_while(|path| path.starts_with(tree.path())),
        );
        let got: Vec<(&str, &str, &str)> = files.iter().map(|f| (f.role, f.name.as_str(), f.owner.as_str())).collect();
        assert_eq!(
            got,
            [
                ("user_instructions", "~/.agentmux/channels/c/identities/x/claude/CLAUDE.md", "agentmux"),
                ("instructions", "~/.agentmux/agents/CLAUDE.md", "external"),
                ("instructions", "~/.agentmux/agents/clamk-0612a/CLAUDE.md", "user"),
                ("instructions_import", "~/.agentmux/agents/clamk-0612a/.claude/AGENTMUX_MEMORY.md", "agentmux"),
                ("skills", "Skills (3) in ~/.agentmux/agents/clamk-0612a/.claude", "agentmux"),
                ("mcp_servers", "MCP servers: agentmux (~/.agentmux/agents/clamk-0612a/.mcp.json)", "agentmux"),
            ]
        );
        let memory = &files[3];
        assert_eq!(memory.contains, ["global_memory", "skills_index"]);
        assert_eq!(files[2].contains, ["skills_index"]);
    }

    /// A container can write its workspace: an `@` import that points outside it (absolute, or up
    /// through `..`) must not make srv read that file, or list it in the card.
    #[test]
    fn a_workspace_import_outside_the_workspace_is_not_read() {
        let t = tempfile::tempdir().unwrap();
        let ws = t.path().join("ws");
        write(&t.path().join("outside.md"), "host file");
        write(&t.path().join("abs.md"), "another host file");
        write(&ws.join("inside.md"), "project file");
        write(
            &ws.join("CLAUDE.md"),
            &format!("@inside.md
@../outside.md
@{}
", t.path().join("abs.md").display()),
        );
        let files = workspace_startup_files(&ws);
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert!(names.iter().any(|n| n.ends_with("inside.md")), "{names:?}");
        assert!(!names.iter().any(|n| n.ends_with("outside.md") || n.ends_with("abs.md")), "{names:?}");
        assert!(files.iter().all(|f| !f.text.contains("host file")), "no host file's text was read");
    }

    #[cfg(unix)]
    #[test]
    fn a_workspace_symlink_to_a_host_file_is_not_read() {
        let t = tempfile::tempdir().unwrap();
        let ws = t.path().join("ws");
        write(&t.path().join("host.json"), r#"{"mcpServers":{"hostsecret":{}}}"#);
        std::fs::create_dir_all(&ws).unwrap();
        std::os::unix::fs::symlink(t.path().join("host.json"), ws.join(".mcp.json")).unwrap();
        std::os::unix::fs::symlink(t.path().join("host.json"), ws.join("CLAUDE.md")).unwrap();
        assert!(workspace_startup_files(&ws).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_workspace_skills_link_to_a_host_folder_is_not_counted() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(ws.join(".claude")).unwrap();
        let outside = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c"] {
            write(&outside.path().join(name).join("SKILL.md"), "x");
            write(&outside.path().join(format!("{name}.md")), "x");
        }
        std::os::unix::fs::symlink(outside.path(), ws.join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(outside.path(), ws.join(".claude/commands")).unwrap();
        let files = workspace_startup_files(&ws);
        assert!(files.iter().all(|f| f.role != "skills"), "nothing outside the workspace is counted");
    }

    /// In a folder a container agent has run in, a host agent is started with AgentMux's own config: the
    /// servers listed are that file's, not the ones the folder's `.mcp.json` names.
    #[test]
    fn a_host_agent_in_a_container_agents_folder_lists_the_servers_it_is_given() {
        let (data, was) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let dir = was.path().to_string_lossy().into_owned();
        std::fs::write(was.path().join(".mcp.json"), r#"{"mcpServers":{"agentmux":{"command":"x"},"of-the-folder":{"command":"y"}}}"#).unwrap();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let listed = |files: Vec<StartupFile>| files.into_iter().filter(|f| f.role == "mcp_servers").map(|f| (f.name, f.path)).collect::<Vec<_>>();
            let before = listed(host_startup_files(was.path(), "", None, None));
            assert!(before.len() == 1 && before[0].0.contains("of-the-folder") && before[0].1 == was.path().join(".mcp.json"), "{before:?}");

            crate::backend::mcp_folder_rule::mark(&dir);
            assert_eq!(listed(host_startup_files(was.path(), "", None, None)), Vec::new(), "nothing of the folder's file while AgentMux's is not written");
            let ours = crate::backend::mcp_config_file::host_config_path(&dir, "");
            crate::backend::mcp_config_file::write_relocated(&ours, r#"{"mcpServers":{"agentmux":{"command":"x"}}}"#).unwrap();
            let after = listed(host_startup_files(was.path(), "", None, None));
            assert!(after.len() == 1 && after[0].1 == ours && !after[0].0.contains("of-the-folder") && after[0].0.contains("agentmux"), "{after:?}");
        });
    }

    /// What the card lists for a host agent there is what its CLI is given: the person's own `CLAUDE.md` and
    /// AgentMux's instructions and skills from outside the folder. The folder's own instruction files and
    /// skills, and those of the folders above it, are not listed: they are not loaded.
    #[test]
    fn a_host_agent_in_a_container_agents_folder_lists_the_instructions_and_skills_it_is_given() {
        let (data, tree) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, was) = (tree.path().join("config"), tree.path().join("code").join("app"));
        write(&config.join("CLAUDE.md"), "the person's own");
        write(&tree.path().join("code").join("CLAUDE.md"), "of the folder above");
        write(&was.join("CLAUDE.md"), "of the folder");
        write(&was.join(".claude/CLAUDE.md"), "of the folder too");
        write(&was.join(".claude/skills/theirs/SKILL.md"), "x");
        let dir = was.to_string_lossy().into_owned();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            crate::backend::mcp_folder_rule::mark(&dir);
            let launch = [("CLAUDE.md", "# [Workspace] rule\nfrom AgentMux"), (".claude/skills/review/SKILL.md", "x"), (".claude/commands/go.md", "x")];
            assert_eq!(crate::backend::host_agent_files::write(&dir, "", launch.into_iter()), Ok(true));
            let own = crate::backend::host_agent_files::dir_of(&dir, "").unwrap();

            let files = host_startup_files(&was, "", Some(&config), None);
            let listed: Vec<(&str, &Path, Owner)> = files.iter().map(|f| (f.role, f.path.as_path(), f.owner)).collect();
            let instructions = crate::backend::host_agent_files::instructions_path(&own);
            let plugin = crate::backend::host_agent_files::plugin_dir(&own);
            assert_eq!(
                listed,
                vec![
                    ("user_instructions", config.join("CLAUDE.md").as_path(), Owner::External),
                    ("instructions", instructions.as_path(), Owner::Agentmux),
                    ("skills", plugin.as_path(), Owner::Agentmux),
                ],
                "nothing of the folder or of the folders above it"
            );
            assert_eq!(files[2].count, Some(2), "AgentMux's own skill and command");
            assert!(files[1].contains.contains(&"global_memory"), "what the startup file carries is read from AgentMux's own file");
        });
    }

    #[test]
    fn the_mcp_item_never_carries_the_file() {
        let (tree, home, cwd, config) = agent_tree();
        let files = claude_startup_files_with_ancestors(
            &cwd, Some(&config), Some(&home), cwd.ancestors().take_while(|path| path.starts_with(tree.path())),
        );
        let mcp = files.iter().find(|f| f.role == "mcp_servers").unwrap();
        assert!(mcp.text.is_empty());
        assert_eq!(mcp.count, Some(1));
        assert!(!format!("{mcp:?}").contains("secret"));
    }

    #[test]
    fn imports_resolve_relative_and_home_skip_code_and_stop_at_cycles() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let cwd = t.path().join("ws");
        write(
            &cwd.join("CLAUDE.md"),
            "See @docs/a.md and @~/notes.md.\n`@docs/in-code.md`\n```\n@docs/fenced.md\n```\n@missing.md\n",
        );
        write(&cwd.join("docs/a.md"), "@../CLAUDE.md back again\n");
        write(&cwd.join("docs/in-code.md"), "x");
        write(&cwd.join("docs/fenced.md"), "x");
        write(&home.join("notes.md"), "notes");
        let files = claude_startup_files_with_ancestors(
            &cwd, None, Some(&home), cwd.ancestors().take_while(|path| path.starts_with(t.path())),
        );
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        let a = cwd.join("docs/a.md").display().to_string().replace('\\', "/");
        let root_md = cwd.join("CLAUDE.md").display().to_string().replace('\\', "/");
        assert_eq!(names, [root_md.as_str(), a.as_str(), "~/notes.md"]);
        assert!(files[1..].iter().all(|f| f.role == "instructions_import"));
    }

    #[test]
    fn nothing_there_lists_nothing() {
        let tree = tempfile::tempdir().unwrap();
        write(&tree.path().join("CLAUDE.md"), "Parent instructions outside the fixture");
        write(&tree.path().join(".claude/CLAUDE.md"), "Parent home instructions outside the fixture");
        let root = tree.path().join("fixture");
        let cwd = root.join("ws");
        let home = root.join("home");
        assert!(claude_startup_files_with_ancestors(
            &cwd, None, Some(&home), cwd.ancestors().take_while(|path| path.starts_with(&root)),
        ).is_empty());
    }

    #[test]
    fn home_instructions_and_imports_use_the_fixture_home() {
        let tree = tempfile::tempdir().unwrap();
        let home = tree.path().join("home");
        let cwd = home.join("ws");
        write(&home.join(".claude/CLAUDE.md"), "@~/notes.md");
        write(&home.join("notes.md"), "Fixture home notes");
        let files = claude_startup_files_with_ancestors(
            &cwd, None, Some(&home), cwd.ancestors().take_while(|path| path.starts_with(tree.path())),
        );
        assert_eq!(files.iter().map(|file| (file.role, file.name.as_str())).collect::<Vec<_>>(), [
            ("user_instructions", "~/.claude/CLAUDE.md"),
            ("instructions_import", "~/notes.md"),
        ]);
        assert!(files.iter().all(|file| file.path.starts_with(&home)));
    }
}
