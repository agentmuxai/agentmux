// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::agent_config::{
    write_claude_md_respecting_ownership, write_startup_instructions_respecting_existing,
    AGENTMUX_MEMORY_FILENAME,
};

fn exclude_of(repo: &Path) -> String {
    fs::read_to_string(repo.join(".git").join("info").join("exclude")).unwrap_or_default()
}

/// The entries of an exclude list, but for the copies kept in `.claude/` (they have their own test).
fn lines(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.starts_with('#') && !l.contains("/.claude/.agentmux-")).collect()
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".git").join("info")).unwrap();
    dir
}

#[test]
fn a_startup_file_in_a_repository_is_kept_out_of_its_commits_once() {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nnotes").unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/CLAUDE.md"]);
    // Every launch writes it again, and the list does not grow.
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nnotes, again").unwrap();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nnotes, a third time").unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/CLAUDE.md"]);
    assert!(dir.path().join("CLAUDE.md").is_file());
}

#[test]
fn a_folder_that_becomes_a_repository_later_is_covered_by_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nfirst launch, no repository")
        .unwrap();
    assert!(
        !dir.path().join(".git").exists(),
        "a folder that is no repository gets no .git"
    );
    fs::create_dir_all(dir.path().join(".git").join("info")).unwrap();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nsecond launch").unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/CLAUDE.md"]);
}

#[test]
fn a_folder_inside_a_repository_is_excluded_by_its_path_from_the_root() {
    let dir = repo();
    let sub = dir.path().join("apps").join("one");
    fs::create_dir_all(&sub).unwrap();
    write_claude_md_respecting_ownership(&sub, "# Memory").unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/apps/one/CLAUDE.md"]);
}

#[test]
fn a_claude_md_that_is_the_persons_own_is_not_excluded_but_the_side_file_is() {
    let dir = repo();
    fs::write(dir.path().join("CLAUDE.md"), "# My project\nrules\n").unwrap();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\ncomposed").unwrap();
    assert_eq!(
        lines(&exclude_of(dir.path())),
        ["/.claude/AGENTMUX_MEMORY.md"]
    );
    assert_eq!(AGENTMUX_MEMORY_FILENAME, ".claude/AGENTMUX_MEMORY.md");
    assert!(
        fs::read_to_string(dir.path().join("CLAUDE.md"))
            .unwrap()
            .starts_with("# My project"),
        "the person's file is theirs"
    );
}

#[test]
fn another_harnesss_startup_file_is_kept_out_too() {
    let dir = repo();
    write_startup_instructions_respecting_existing(dir.path(), "AGENTS.md", "composed").unwrap();
    // A file the person wrote is left alone, and is not excluded.
    fs::write(dir.path().join("GEMINI.md"), "mine").unwrap();
    write_startup_instructions_respecting_existing(dir.path(), "GEMINI.md", "composed").unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/AGENTS.md"]);
}

#[test]
fn a_nested_startup_file_is_excluded_by_its_whole_path() {
    let dir = repo();
    fs::create_dir_all(dir.path().join(".pi")).unwrap();
    write_startup_instructions_respecting_existing(dir.path(), ".pi/APPEND_SYSTEM.md", "composed")
        .unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/.pi/APPEND_SYSTEM.md"]);
}

#[test]
fn the_persons_own_exclude_lines_are_kept_and_the_entry_starts_a_new_line() {
    let dir = repo();
    fs::write(dir.path().join(".git/info/exclude"), "target/\n*.log").unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(
        lines(&exclude_of(dir.path())),
        ["target/", "*.log", "/CLAUDE.md"]
    );
}

#[test]
fn an_entry_the_person_already_made_is_not_repeated() {
    let dir = repo();
    fs::write(dir.path().join(".git/info/exclude"), "/CLAUDE.md\n").unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(exclude_of(dir.path()), "/CLAUDE.md\n");
}

#[test]
fn a_repository_without_an_info_folder_gets_one() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".git")).unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(lines(&exclude_of(dir.path())), ["/CLAUDE.md"]);
}

#[test]
fn a_linked_worktree_writes_to_the_main_repositorys_exclude() {
    let main = repo();
    let work = main.path().join("wt");
    let git_dir = main.path().join(".git").join("worktrees").join("wt");
    fs::create_dir_all(&git_dir).unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::write(git_dir.join("commondir"), "../..\n").unwrap();
    fs::write(git_dir.join("gitdir"), format!("{}\n", work.join(".git").display())).unwrap();
    fs::write(
        work.join(".git"),
        format!("gitdir: {}\n", git_dir.display()),
    )
    .unwrap();
    keep_out_of_git(&work, &["CLAUDE.md"]);
    assert_eq!(
        lines(&exclude_of(main.path())),
        ["/CLAUDE.md"],
        "the worktree shares the main repository's exclude"
    );
}

#[test]
fn a_submodule_style_git_file_with_a_relative_path_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir
        .path()
        .join("super")
        .join(".git")
        .join("modules")
        .join("sub");
    fs::create_dir_all(&real).unwrap();
    let work = dir.path().join("super").join("sub");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
    keep_out_of_git(&work, &["CLAUDE.md"]);
    assert_eq!(
        lines(&fs::read_to_string(real.join("info").join("exclude")).unwrap()),
        ["/CLAUDE.md"]
    );
}

#[test]
fn a_folder_that_is_no_repository_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("a").join("b");
    fs::create_dir_all(&sub).unwrap();
    keep_out_of_git(&sub, &["CLAUDE.md"]);
    assert!(!dir.path().join(".git").exists() && !sub.join(".git").exists());
}

#[test]
fn a_broken_git_file_does_not_stop_anything() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".git"), "not a pointer\n").unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md"]);
    write_claude_md_respecting_ownership(dir.path(), "# Memory").unwrap();
    assert!(
        dir.path().join("CLAUDE.md").is_file(),
        "the launch still writes its file"
    );
}

#[test]
fn characters_git_reads_as_a_pattern_are_escaped() {
    let under = Path::new("my[app]/v*1");
    assert_eq!(
        pattern_for(under, "CLAUDE.md"),
        "/my\\[app]/v\\*1/CLAUDE.md"
    );
    assert_eq!(pattern_for(Path::new(""), "a b "), "/a b\\ ");
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_a_link_into_a_repository_is_searched_from_where_it_leads() {
    let dir = repo();
    let real = dir.path().join("sub");
    fs::create_dir_all(&real).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let link = outside.path().join("agent");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    keep_out_of_git(&link, &["CLAUDE.md"]);
    assert_eq!(lines(&exclude_of(dir.path())), ["/sub/CLAUDE.md"]);
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn what_a_person_adds_to_the_claude_md_agentmux_made_stays_and_git_shows_it() {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nfirst rules").unwrap();
    let made = read(dir.path(), "CLAUDE.md");
    fs::write(dir.path().join("CLAUDE.md"), format!("{made}\nUse tabs.\n")).unwrap();

    write_claude_md_respecting_ownership(dir.path(), "# Memory\nsecond rules").unwrap();
    let theirs = read(dir.path(), "CLAUDE.md");
    assert!(theirs.starts_with("Use tabs."), "{theirs}");
    assert!(!theirs.contains("first rules"), "{theirs}");
    assert!(theirs.contains(&format!("@{AGENTMUX_MEMORY_FILENAME}")), "{theirs}");
    assert_eq!(read(dir.path(), AGENTMUX_MEMORY_FILENAME), "# Memory\nsecond rules");
    assert_eq!(lines(&exclude_of(dir.path())), ["/.claude/AGENTMUX_MEMORY.md"]);
    // Theirs from now on: nothing more is written into it.
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nthird rules").unwrap();
    assert_eq!(read(dir.path(), "CLAUDE.md"), theirs);
}

/// The saved copies of `name` as a person had edited it.
fn saved(dir: &Path, name: &str) -> Vec<String> {
    let prefix = format!("{name}-");
    fs::read_dir(crate::backend::agent_config::replaced_files_dir(dir).unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect()
}

/// A `CLAUDE.md` AgentMux made, edited by `edit`, then written again with new text.
fn edited_then_rewritten(edit: impl Fn(&str) -> String) -> (tempfile::TempDir, String) {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nalpha\nbeta").unwrap();
    let edited = edit(&read(dir.path(), "CLAUDE.md"));
    fs::write(dir.path().join("CLAUDE.md"), &edited).unwrap();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\ngamma").unwrap();
    (dir, edited)
}

#[test]
fn a_line_added_in_the_middle_is_all_that_stays_in_their_file() {
    let (dir, edited) = edited_then_rewritten(|made| made.replace("alpha\n", "alpha\nUse tabs.\n"));
    let theirs = read(dir.path(), "CLAUDE.md");
    assert!(theirs.starts_with("Use tabs."), "{theirs}");
    assert!(!theirs.contains("alpha") && !theirs.contains("beta"), "{theirs}");
    assert_eq!(read(dir.path(), AGENTMUX_MEMORY_FILENAME), "# Memory\ngamma");
    assert_eq!(saved(dir.path(), "CLAUDE.md"), [edited]);
}

#[test]
fn a_line_of_ours_that_was_changed_stays_without_the_rest_of_ours() {
    let (dir, edited) = edited_then_rewritten(|made| made.replace("beta", "beta, but only on Fridays"));
    let theirs = read(dir.path(), "CLAUDE.md");
    assert!(theirs.starts_with("beta, but only on Fridays"), "{theirs}");
    assert!(!theirs.contains("alpha") && !theirs.contains("# Memory"), "{theirs}");
    assert_eq!(saved(dir.path(), "CLAUDE.md"), [edited]);
}

#[test]
fn a_line_of_ours_that_was_removed_leaves_nothing_of_theirs_to_keep() {
    let (dir, edited) = edited_then_rewritten(|made| made.replace("alpha\n", ""));
    let now = read(dir.path(), "CLAUDE.md");
    assert!(now.ends_with("# Memory\ngamma"), "{now}");
    assert_eq!(saved(dir.path(), "CLAUDE.md"), [edited]);
}

#[test]
fn without_the_copy_of_what_was_written_the_whole_edited_file_is_theirs() {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nfirst rules").unwrap();
    fs::remove_file(dir.path().join(".claude/.agentmux-written-CLAUDE.md")).unwrap();
    let made = read(dir.path(), "CLAUDE.md");
    fs::write(dir.path().join("CLAUDE.md"), made.replace("first rules", "my rules")).unwrap();

    write_claude_md_respecting_ownership(dir.path(), "# Memory\nsecond rules").unwrap();
    let theirs = read(dir.path(), "CLAUDE.md");
    assert!(theirs.starts_with("# Memory\nmy rules"), "{theirs}");
}

#[cfg(unix)]
#[test]
fn a_copy_that_is_a_link_is_not_read() {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nfirst rules").unwrap();
    let copy = dir.path().join(".claude/.agentmux-written-CLAUDE.md");
    let elsewhere = dir.path().join("elsewhere");
    fs::rename(&copy, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &copy).unwrap();
    let made = read(dir.path(), "CLAUDE.md");
    fs::write(dir.path().join("CLAUDE.md"), made.replace("first rules", "my rules")).unwrap();

    write_claude_md_respecting_ownership(dir.path(), "# Memory\nsecond rules").unwrap();
    let theirs = read(dir.path(), "CLAUDE.md");
    assert!(theirs.starts_with("# Memory\nmy rules"), "{theirs}");
}

#[test]
fn the_copy_is_kept_out_of_git_and_the_saved_file_out_of_the_folder() {
    let (dir, edited) = edited_then_rewritten(|made| made.replace("alpha\n", ""));
    let exclude = exclude_of(dir.path());
    assert!(exclude.contains("/.claude/.agentmux-written-CLAUDE.md"), "{exclude}");
    let mut here = fs::read_dir(dir.path().join(".claude")).unwrap().flatten();
    assert!(!here.any(|e| fs::read_to_string(e.path()).is_ok_and(|text| text == edited)));
}

#[test]
fn an_editors_line_endings_are_no_edit() {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nfirst rules\n").unwrap();
    let made = read(dir.path(), "CLAUDE.md");
    fs::write(dir.path().join("CLAUDE.md"), format!("{}\r\n\r\n", made.replace('\n', "\r\n"))).unwrap();

    write_claude_md_respecting_ownership(dir.path(), "# Memory\nsecond rules\n").unwrap();
    assert!(read(dir.path(), "CLAUDE.md").contains("second rules"));
}

#[test]
fn a_claude_md_whose_marker_the_person_removed_is_shown_to_git() {
    let dir = repo();
    write_claude_md_respecting_ownership(dir.path(), "# Memory\nrules").unwrap();
    fs::write(dir.path().join("CLAUDE.md"), "# Mine now\n").unwrap();

    write_claude_md_respecting_ownership(dir.path(), "# Memory\nrules").unwrap();
    assert_eq!(lines(&exclude_of(dir.path())), ["/.claude/AGENTMUX_MEMORY.md"]);
}

#[test]
fn another_harnesss_file_gets_the_new_text_with_the_persons_lines_under_it() {
    let dir = repo();
    write_startup_instructions_respecting_existing(dir.path(), "AGENTS.md", "first rules").unwrap();
    let made = read(dir.path(), "AGENTS.md");
    fs::write(dir.path().join("AGENTS.md"), format!("{made}\nUse tabs.\n")).unwrap();

    for body in ["second rules", "third rules"] {
        write_startup_instructions_respecting_existing(dir.path(), "AGENTS.md", body).unwrap();
        let now = read(dir.path(), "AGENTS.md");
        assert!(now.ends_with(&format!("{body}\n\nUse tabs.\n")), "{now}");
        assert!(!now.contains("first rules"), "{now}");
    }
    assert_eq!(lines(&exclude_of(dir.path())), ["/AGENTS.md"]);
}

#[test]
fn another_harnesss_file_edited_with_no_copy_to_compare_is_left_and_shown_to_git() {
    let dir = repo();
    write_startup_instructions_respecting_existing(dir.path(), "AGENTS.md", "first rules").unwrap();
    fs::remove_file(dir.path().join(".claude/.agentmux-written-AGENTS.md")).unwrap();
    let edited = read(dir.path(), "AGENTS.md").replace("first rules", "my rules");
    fs::write(dir.path().join("AGENTS.md"), &edited).unwrap();

    write_startup_instructions_respecting_existing(dir.path(), "AGENTS.md", "second rules").unwrap();
    assert_eq!(read(dir.path(), "AGENTS.md"), edited);
    assert!(lines(&exclude_of(dir.path())).is_empty());
}

/// A folder whose `.git` file names `git_dir`.
fn pointing_at(git_dir: &Path) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".git"), format!("gitdir: {}\n", git_dir.display())).unwrap();
    dir
}

#[test]
fn a_git_file_naming_a_folder_outside_the_repository_is_not_followed() {
    let elsewhere = tempfile::tempdir().unwrap();
    let bare = elsewhere.path().join("bare");
    fs::create_dir_all(&bare).unwrap();
    let work = pointing_at(&bare);
    keep_out_of_git(work.path(), &["CLAUDE.md"]);
    // Nor when that folder names a further one.
    fs::write(bare.join("commondir"), "..\n").unwrap();
    keep_out_of_git(work.path(), &["CLAUDE.md"]);
    assert!(!bare.join("info").exists() && !elsewhere.path().join("info").exists());
}

#[test]
fn a_linked_worktree_is_followed_only_when_its_repository_points_back_to_it() {
    let base = tempfile::tempdir().unwrap();
    let (repo, wt) = crate::backend::claude_layout::tests::repo_with_worktree(base.path());
    keep_out_of_git(&wt, &["CLAUDE.md"]);
    assert!(exclude_of(&repo).lines().any(|l| l == "/CLAUDE.md"), "{}", exclude_of(&repo));
    // Another folder naming the same worktree folder is not that worktree.
    let other = pointing_at(&repo.join(".git").join("worktrees").join("wt"));
    keep_out_of_git(other.path(), &["GEMINI.md"]);
    assert!(!exclude_of(&repo).contains("GEMINI.md"), "{}", exclude_of(&repo));
}

#[test]
fn a_git_file_in_a_container_agents_folder_is_not_followed() {
    let base = tempfile::tempdir().unwrap();
    let (repo, wt) = crate::backend::claude_layout::tests::repo_with_worktree(base.path());
    crate::backend::fs_ops::container_folders::add_for_test(&wt, "agentmux-exclude-test", "/workspace");
    keep_out_of_git(&wt, &["CLAUDE.md"]);
    assert!(!exclude_of(&repo).contains("CLAUDE.md"), "{}", exclude_of(&repo));
}

#[test]
fn a_repository_folder_that_names_another_keeps_its_own_exclude() {
    let dir = repo();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".git/commondir"), format!("{}\n", elsewhere.path().display())).unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(lines(&exclude_of(dir.path())), ["/CLAUDE.md"]);
    assert!(!elsewhere.path().join("info").exists());
}

#[cfg(unix)]
#[test]
fn an_info_folder_that_is_a_link_is_not_written_through() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), dir.path().join(".git/info")).unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md"]);
    assert!(!elsewhere.path().join("exclude").exists());
    // Nor is a list behind the link taken from.
    let list = format!("{COMMENT}\n/CLAUDE.md\n");
    fs::write(elsewhere.path().join("exclude"), &list).unwrap();
    show_to_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(fs::read_to_string(elsewhere.path().join("exclude")).unwrap(), list);
}

#[test]
fn a_line_the_person_wrote_is_not_taken_off_the_list() {
    let dir = repo();
    let exclude = dir.path().join(".git/info/exclude");
    fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    fs::write(&exclude, "/CLAUDE.md\n").unwrap();
    keep_out_of_git(dir.path(), &["CLAUDE.md", "AGENTS.md"]);
    let list = format!("/CLAUDE.md\n{COMMENT}\n/AGENTS.md\n");
    assert_eq!(exclude_of(dir.path()), list);
    show_to_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(exclude_of(dir.path()), list);
}

#[test]
fn a_linked_worktrees_line_is_taken_off_the_repositorys_list_again() {
    let base = tempfile::tempdir().unwrap();
    let (repo, wt) = crate::backend::claude_layout::tests::repo_with_worktree(base.path());
    keep_out_of_git(&wt, &["CLAUDE.md", "AGENTS.md"]);
    show_to_git(&wt, &["CLAUDE.md"]);
    assert_eq!(lines(&exclude_of(&repo)), ["/AGENTS.md"]);
}

/// A full disk (here: a limit on how large this program may make a file) while AgentMux takes its own line out of a repository's
/// list. The list is the person's, so it stays as it was.
#[cfg(target_os = "linux")]
#[test]
fn a_rewrite_that_runs_out_of_room_leaves_the_persons_list_whole() {
    if crate::test_support::ran_in_own_process() {
        return;
    }
    let dir = repo();
    let exclude = dir.path().join(".git").join("info").join("exclude");
    let own: String = (0..400).map(|n| format!("/private/notes-{n:03}.md\n")).collect();
    fs::write(&exclude, format!("{COMMENT}\n/CLAUDE.md\n{own}")).unwrap();

    crate::test_support::no_file_larger_than(2048);
    show_to_git(dir.path(), &["CLAUDE.md"]);

    let after = fs::read_to_string(&exclude).unwrap();
    let kept = own.lines().filter(|l| after.lines().any(|a| a == *l)).count();
    assert_eq!(kept, 400, "the person's own patterns still in .git/info/exclude");
}

/// A repository shared by a group keeps its list's permissions, and a list that is a link stays one, with nothing written through it.
#[cfg(unix)]
#[test]
fn a_rewrite_keeps_the_lists_permissions_and_a_link() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo();
    let info = dir.path().join(".git").join("info");
    let exclude = info.join("exclude");
    let text = format!("{COMMENT}\n/CLAUDE.md\n/private\n");
    fs::write(&exclude, &text).unwrap();
    fs::set_permissions(&exclude, fs::Permissions::from_mode(0o664)).unwrap();
    show_to_git(dir.path(), &["CLAUDE.md"]);
    assert_eq!(lines(&exclude_of(dir.path())), ["/private"]);
    assert_eq!(fs::metadata(&exclude).unwrap().permissions().mode() & 0o777, 0o664);
    assert_eq!(fs::read_dir(&info).unwrap().count(), 1, "no temporary file is left");

    let elsewhere = dir.path().join("my-exclude");
    fs::write(&elsewhere, &text).unwrap();
    fs::remove_file(&exclude).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &exclude).unwrap();
    show_to_git(dir.path(), &["CLAUDE.md"]);
    assert!(fs::symlink_metadata(&exclude).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), text);
}
