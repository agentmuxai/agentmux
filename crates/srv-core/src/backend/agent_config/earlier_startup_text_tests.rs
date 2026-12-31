// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::replaced_files_dir;
use super::*;

const OURS: &str = STARTUP_INSTRUCTIONS_MANAGED_MARKER;
const CLAUDES: &str = CLAUDE_MD_MANAGED_MARKER;

fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn read(dir: &tempfile::TempDir, name: &str) -> String {
    std::fs::read_to_string(dir.path().join(name)).unwrap_or_default()
}

fn names(left: Vec<(String, io::Error)>) -> Vec<String> {
    left.into_iter().map(|(name, _)| name).collect()
}

/// The new text is the start of the old one, which was edited, and there is no copy to tell the edit by.
#[test]
fn an_old_text_that_begins_with_the_new_one_does_not_pass_for_it() {
    let old = managed_file(OURS, "text one\n\nrule one").replace("rule one", "rule one, and mine");
    let dir = folder(&[("AGENTS.md", &old)]);
    replace_earlier_text(dir.path(), "AGENTS.md", Some("text one")).unwrap();
    assert_eq!(read(&dir, "AGENTS.md"), managed_file(OURS, "text one"));
}

#[test]
fn the_current_text_with_a_persons_line_under_it_is_not_written_again() {
    let now = format!("{}\n\nUse tabs.\n", managed_file(OURS, "text one"));
    let dir = folder(&[("AGENTS.md", &now)]);
    replace_earlier_text(dir.path(), "AGENTS.md", Some("text one")).unwrap();
    assert_eq!(read(&dir, "AGENTS.md"), now);
    assert!(!replaced_files_dir(dir.path()).unwrap().exists(), "nothing was replaced, so nothing is saved");
}

/// Whichever marker comes first, and with the current text above the older one: nothing between them or after the
/// second passes for a person's.
#[test]
fn with_two_markers_only_what_stands_above_the_first_is_a_persons() {
    let current = managed_file(OURS, "text one");
    for old in [format!("{OURS}\n\nrule one\n{CLAUDES}\n\nrule two"), format!("{CLAUDES}\n\nrule one\n{OURS}\n\nrule two"), format!("{current}\n\n{}", managed_file(CLAUDES, "rule one"))] {
        let dir = folder(&[("AGENTS.md", &format!("Use tabs.\n{old}\n"))]);
        replace_earlier_text(dir.path(), "AGENTS.md", Some("text one")).unwrap();
        assert_eq!(read(&dir, "AGENTS.md"), format!("{current}\n\nUse tabs.\n"), "{old}");
        // The same without the person's line above.
        std::fs::write(dir.path().join("AGENTS.md"), &old).unwrap();
        replace_earlier_text(dir.path(), "AGENTS.md", Some("text one")).unwrap();
        assert_eq!(read(&dir, "AGENTS.md"), current, "{old}");
    }
}

/// The person's own file is there now, so the copy of what AgentMux last wrote in its place holds the earlier text.
#[test]
fn a_copy_under_a_current_name_goes_when_it_holds_an_earlier_text() {
    let dir = folder(&[("AGENTS.md", "# Mine\n"), (".claude/.agentmux-written-AGENTS.md", "rule one")]);
    assert!(names(clear_other_earlier_texts(dir.path(), &[("AGENTS.md", "text one")], &[])).is_empty());
    assert!(!dir.path().join(".claude/.agentmux-written-AGENTS.md").exists());
    assert_eq!(read(&dir, "AGENTS.md"), "# Mine\n");
}

/// A custom harness that reads `CLAUDE.md`, where the person's own file imports the composed text.
#[test]
fn the_current_text_that_a_persons_claude_md_imports_stays() {
    let dir = folder(&[("CLAUDE.md", "# Mine\n"), (AGENTMUX_MEMORY_FILENAME, "text one\n")]);
    assert!(names(clear_other_earlier_texts(dir.path(), &[("CLAUDE.md", "text one")], &["CLAUDE.md"])).is_empty());
    assert_eq!(read(&dir, AGENTMUX_MEMORY_FILENAME), "text one\n");
}

/// What can't be read is named, and the others are cleared all the same.
#[test]
fn one_file_that_cannot_be_cleared_stops_no_other() {
    let dir = folder(&[(".claude/.agentmux-written-CLAUDE.md", "rule one"), (".claude/.agentmux-written-QWEN.md", "rule one"), ("GEMINI.md", &format!("{OURS}\n\nrule one"))]);
    std::fs::write(dir.path().join("CLAUDE.md"), [0x23, 0xff, 0xfe]).unwrap();
    std::fs::write(dir.path().join(".claude/.agentmux-written-GEMINI.md"), [0x23, 0xff, 0xfe]).unwrap();
    let left = names(clear_other_earlier_texts(dir.path(), &[("AGENTS.md", "text one")], &["AGENTS.md"]));
    assert_eq!(left, ["CLAUDE.md", ".claude/.agentmux-written-GEMINI.md"]);
    for gone in ["GEMINI.md", ".claude/.agentmux-written-CLAUDE.md", ".claude/.agentmux-written-QWEN.md"] {
        assert!(!dir.path().join(gone).exists(), "{gone}");
    }
}

#[test]
fn a_startup_file_that_cannot_be_read_is_an_error_and_one_that_is_not_there_is_none() {
    let dir = folder(&[]);
    assert!(replace_earlier_text(dir.path(), "AGENTS.md", Some("text one")).is_ok());
    std::fs::write(dir.path().join("AGENTS.md"), [0x23, 0xff, 0xfe]).unwrap();
    assert!(replace_earlier_text(dir.path(), "AGENTS.md", Some("text one")).is_err());
}

/// An agent can put a pipe where a startup file or a kept text goes. A read of it would never end, so all of this runs
/// on a thread of its own.
#[cfg(unix)]
#[test]
fn a_pipe_is_never_waited_on() {
    let dir = folder(&[(".claude/.agentmux-written-CLAUDE.md", "rule one")]);
    let pipes = ["AGENTS.md", "GEMINI.md", ".claude/.agentmux-written-x"];
    for pipe in pipes {
        let path = std::ffi::CString::new(dir.path().join(pipe).to_str().unwrap()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }
    let (tell, told) = std::sync::mpsc::channel();
    let at = dir.path().to_path_buf();
    std::thread::spawn(move || {
        let own = replace_earlier_text(&at, "AGENTS.md", Some("text one")).is_err();
        let written = super::super::write_startup_instructions_respecting_existing(&at, "AGENTS.md", "text one").is_ok();
        let _ = tell.send((own, written, names(clear_other_earlier_texts(&at, &[("AGENTS.md", "text one")], &[]))));
    });
    let (own, written, left) = told.recv_timeout(std::time::Duration::from_secs(20)).expect("it waited on a pipe");
    assert!(own && written, "the agent's own file is left, and named");
    assert_eq!(left, pipes[1..]);
    assert!(!dir.path().join(".claude/.agentmux-written-CLAUDE.md").exists(), "the others are cleared");
}
