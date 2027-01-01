// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::obj::MetaMapType;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::Skill;
use serde_json::json;

fn store() -> Store {
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn skill(id: &str, name: &str) -> Skill {
    Skill {
        id: id.to_string(),
        name: name.to_string(),
        trigger: String::new(),
        skill_type: "agent-skill".to_string(),
        description: format!("when to use {name}"),
        content: format!("steps of {name}"),
        is_global: true,
        created_at: 1,
        updated_at: 1,
    }
}

fn meta_for(uid: &str, dir: &std::path::Path) -> MetaMapType {
    let mut meta = MetaMapType::new();
    meta.insert("agentId".to_string(), json!(uid));
    meta.insert("cmd:cwd".to_string(), json!(dir.to_str().unwrap()));
    meta
}

fn agent(s: &Store, uid: &str, agent_type: &str) {
    let mut def = test_agent_def(uid, uid, "claude", agent_type, 1, "");
    def.slug = uid.to_string();
    s.agent_def_insert(&mut def).unwrap();
}

fn skill_md(dir: &std::path::Path, slug: &str) -> std::path::PathBuf {
    dir.join(".claude").join("skills").join(slug).join("SKILL.md")
}

#[test]
fn a_resume_writes_the_skills_bound_since_the_first_launch() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "tidy-disk")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s), 1);
    let text = std::fs::read_to_string(skill_md(dir.path(), "tidy-disk")).unwrap();
    assert!(text.contains("steps of tidy-disk"), "{text}");
    // Nothing but skill files: the startup file and .mcp.json are not rewritten on a resume.
    assert!(!dir.path().join("CLAUDE.md").exists());
    assert!(!dir.path().join(".mcp.json").exists());
    // A second start with nothing changed writes nothing.
    assert_eq!(refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s), 0);
}

#[test]
fn a_skill_that_reaches_every_agent_arrives_without_a_bind() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "for-everyone")).unwrap();
    s.skill_set_reach("s1", true, true, 1).unwrap();
    let dir = tempfile::tempdir().unwrap();

    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    assert!(skill_md(dir.path(), "for-everyone").exists());
}

#[test]
fn an_unbound_skill_is_removed_and_the_agents_own_files_stay() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "going-away")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mine = dir.path().join(".claude").join("skills").join("mine").join("SKILL.md");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, "written by the user").unwrap();

    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    assert!(skill_md(dir.path(), "going-away").exists());
    s.skill_unbind("a1", "s1").unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);

    assert!(!skill_md(dir.path(), "going-away").exists());
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "written by the user");
}

/// The project has a skill of its own under the name of one that is bound: importing it into AgentMux does that.
#[test]
fn a_skill_of_the_projects_own_is_neither_overwritten_nor_deleted() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "deploy")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let theirs = skill_md(dir.path(), "deploy");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, "---\nname: deploy\nallowed-tools: Bash\n---\nthe person's steps").unwrap();
    let before = std::fs::read_to_string(&theirs).unwrap();

    for _ in 0..2 {
        assert_eq!(refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s), 0);
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), before, "a start leaves it as it is");
    }
    s.skill_unbind("a1", "s1").unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), before, "and so does the unbind");
}

#[test]
fn nothing_is_added_to_a_skill_folder_of_the_projects() {
    let dir = tempfile::tempdir().unwrap();
    let theirs = skill_md(dir.path(), "deploy");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, "the person's").unwrap();
    let files = [(".claude/skills/deploy/SKILL.md", "ours"), (".claude/skills/deploy/extra.md", "x"), (".claude/skills/deploy-2/SKILL.md", "y"), ("CLAUDE.md", "z")];
    let set = SkillFiles::prepare(dir.path(), files.into_iter());
    assert_eq!(files.map(|(path, _)| set.may_write(path)), [false, false, true, true]);
}

/// The launch goes on without a skill file it could not write. A file a person puts there later is theirs.
#[test]
fn a_skill_file_that_could_not_be_written_is_not_recorded_as_agentmuxs() {
    let dir = tempfile::tempdir().unwrap();
    let files = [(".claude/commands/deploy.md", "ours"), (".claude/commands/review.md", "ours too")];
    let set = SkillFiles::prepare(dir.path(), files.into_iter());
    std::fs::create_dir_all(dir.path().join(".claude/commands")).unwrap();
    std::fs::write(dir.path().join(files[1].0), files[1].1).unwrap();
    set.record(dir.path());
    std::fs::write(dir.path().join(files[0].0), "the person's").unwrap();
    let set = SkillFiles::prepare(dir.path(), files.into_iter());
    assert_eq!(files.map(|(path, _)| set.may_write(path)), [false, true]);
}

/// A skill changed in AgentMux still reaches the file AgentMux wrote, also when the list of those files was lost in between.
#[test]
fn a_skill_file_of_agentmuxs_own_is_still_updated_and_removed() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "deploy")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let meta = meta_for("a1", dir.path());
    assert_eq!(refresh_for_block(&meta, &s, &s, &s), 1);
    std::fs::remove_file(dir.path().join(crate::backend::agent_config::MANAGED_SKILL_FILES_MANIFEST)).unwrap();
    assert_eq!(refresh_for_block(&meta, &s, &s, &s), 0, "it reads the same, so it is ours again");
    std::fs::write(skill_md(dir.path(), "deploy"), "edited in the folder").unwrap();
    assert_eq!(refresh_for_block(&meta, &s, &s, &s), 1);
    s.skill_unbind("a1", "s1").unwrap();
    refresh_for_block(&meta, &s, &s, &s);
    assert!(!skill_md(dir.path(), "deploy").exists());
}

#[test]
fn a_skill_file_the_person_wrote_is_neither_replaced_nor_removed() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "deploy")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let theirs = skill_md(dir.path(), "deploy");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, "written by the user").unwrap();

    assert_eq!(refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s), 0);
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "written by the user");
    // Their edit stays, and so does the file once the skill is switched off.
    std::fs::write(&theirs, "edited since").unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    s.skill_unbind("a1", "s1").unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "edited since");
}

#[test]
fn our_own_skill_file_is_taken_back_when_the_list_of_what_we_wrote_is_lost() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "deploy")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    std::fs::remove_file(dir.path().join(crate::backend::agent_config::MANAGED_SKILL_FILES_MANIFEST)).unwrap();

    // It reads as we would write it, so it is ours: listed again, and removed with its skill.
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    s.skill_unbind("a1", "s1").unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    assert!(!skill_md(dir.path(), "deploy").exists());
}

#[test]
fn an_identical_command_file_of_the_persons_is_not_taken_over() {
    let s = store();
    agent(&s, "a1", "host");
    let command = Skill { skill_type: "prompt".to_string(), trigger: "deploy".to_string(), ..skill("s1", "deploy") };
    s.skill_upsert_unique_global(&command).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let command_file = |dir: &std::path::Path| dir.join(".claude").join("commands").join("deploy.md");
    // What AgentMux writes for this skill, in a folder with no file of that name.
    let fresh = tempfile::tempdir().unwrap();
    refresh_for_block(&meta_for("a1", fresh.path()), &s, &s, &s);
    let same = std::fs::read_to_string(command_file(fresh.path())).unwrap();

    // The person's own file reads the same, and is on no list.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(command_file(dir.path()).parent().unwrap()).unwrap();
    std::fs::write(command_file(dir.path()), &same).unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
    s.skill_unbind("a1", "s1").unwrap();
    refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);

    assert_eq!(std::fs::read_to_string(command_file(dir.path())).unwrap(), same);
}

#[test]
fn a_container_agent_gets_its_skills_the_same_way() {
    let s = store();
    agent(&s, "c1", "container");
    s.skill_upsert_unique_global(&skill("s1", "in-the-box")).unwrap();
    s.skill_bind(&s, "c1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();

    refresh_for_block(&meta_for("c1", dir.path()), &s, &s, &s);
    assert!(skill_md(dir.path(), "in-the-box").exists());
}

#[test]
fn a_block_that_is_not_an_agents_or_has_no_folder_is_left_alone() {
    let s = store();
    agent(&s, "a1", "host");
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(refresh_for_block(&MetaMapType::new(), &s, &s, &s), 0);
    assert_eq!(refresh_for_block(&meta_for("no-such-agent", dir.path()), &s, &s, &s), 0);
    assert_eq!(refresh_for_block(&meta_for("a1", &dir.path().join("gone")), &s, &s, &s), 0);
    assert!(!dir.path().join(".claude").exists());
}

#[test]
fn the_launched_name_fills_the_skill_templates_and_a_home_relative_folder_is_expanded() {
    let s = store();
    agent(&s, "a1", "host");
    let mut sk = skill("s1", "who-am-i");
    sk.content = "I am {{AGENT}}".to_string();
    s.skill_upsert_unique_global(&sk).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut meta = meta_for("a1", dir.path());
    meta.insert("agentName".to_string(), json!("Instance Two"));

    refresh_for_block(&meta, &s, &s, &s);
    let text = std::fs::read_to_string(skill_md(dir.path(), "who-am-i")).unwrap();
    assert!(text.contains("I am Instance Two"), "{text}");

    // `~` is the user's home, as `agent.open` leaves a default folder.
    let home = crate::backend::base::expand_home_dir_safe("~");
    let rel = format!("~/.agentmux-skill-refresh-test-{}", std::process::id());
    let under_home = crate::backend::base::expand_home_dir_safe(&rel);
    if home.is_dir() && std::fs::create_dir_all(&under_home).is_ok() {
        let mut meta = meta_for("a1", &under_home);
        meta.insert("cmd:cwd".to_string(), json!(rel));
        refresh_for_block(&meta, &s, &s, &s);
        let wrote = skill_md(&under_home, "who-am-i").exists();
        let _ = std::fs::remove_dir_all(&under_home);
        assert!(wrote, "a folder written as {rel} is refreshed");
    }
}

#[test]
fn a_resume_of_a_host_agent_in_a_folder_a_container_agent_can_write_keeps_its_skills_outside_it() {
    let s = store();
    agent(&s, "a1", "host");
    s.skill_upsert_unique_global(&skill("s1", "tidy-disk")).unwrap();
    s.skill_bind(&s, "a1", "s1").unwrap();
    let (data, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_dir = dir.path().to_string_lossy().into_owned();
    crate::backend::mcp_config_file::with_data_home(data.path(), || {
        crate::backend::mcp_folder_rule::mark(&work_dir);
        assert_eq!(refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s), 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing is written into the folder");
        let own = crate::backend::host_agent_files::dir_of(&work_dir, "a1").unwrap();
        let text = std::fs::read_to_string(crate::backend::host_agent_files::plugin_dir(&own).join("skills/tidy-disk/SKILL.md")).unwrap();
        assert!(text.contains("steps of tidy-disk"), "{text}");
        // A skill unbound since is gone from the plugin the next start.
        s.skill_unbind("a1", "s1").unwrap();
        refresh_for_block(&meta_for("a1", dir.path()), &s, &s, &s);
        assert!(!crate::backend::host_agent_files::plugin_dir(&own).join("skills/tidy-disk").exists());
    });
}

/// The repository's own exclude list, without its comments.
fn excluded(dir: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap_or_default();
    text.lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect()
}

/// One launch's writes into `dir`, as the config writers make them.
fn launch(dir: &std::path::Path, files: &[(&str, &str)]) {
    let skill_files = SkillFiles::prepare(dir, files.iter().copied());
    for (path, content) in files.iter().filter(|(path, _)| skill_files.may_write(path)) {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, content).unwrap();
    }
    skill_files.record(dir);
}

#[test]
fn a_second_start_in_a_folder_waits_until_the_first_has_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let files = [(".claude/commands/go.md", "body")];
    let first = SkillFiles::prepare(dir.path(), files.into_iter());
    let (done, waited) = std::sync::mpsc::channel();
    let at = dir.path().to_path_buf();
    let second = std::thread::spawn(move || {
        launch(&at, &files);
        done.send(()).unwrap();
    });
    assert!(waited.recv_timeout(std::time::Duration::from_millis(200)).is_err());
    first.record(dir.path());
    waited.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    second.join().unwrap();
}

#[test]
fn what_agentmux_makes_in_a_project_is_kept_out_of_its_commits() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git/info")).unwrap();
    let files = [(".claude/settings.json", "{}"), (".claude/skills/review/SKILL.md", "body"), (".claude/commands/go.md", "body")];
    launch(dir.path(), &files);
    launch(dir.path(), &files);
    assert_eq!(
        excluded(dir.path()),
        ["/.claude/commands/go.md", "/.claude/settings.json", "/.claude/skills/review/SKILL.md", "/.claude/.agentmux-*"]
    );
}

#[test]
fn a_projects_own_settings_and_commands_are_not_hidden_from_git() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git/info")).unwrap();
    std::fs::create_dir_all(dir.path().join(".claude/commands")).unwrap();
    std::fs::write(dir.path().join(".claude/settings.json"), "mine").unwrap();
    std::fs::write(dir.path().join(".claude/commands/go.md"), "mine").unwrap();
    launch(dir.path(), &[(".claude/settings.json", "{}"), (".claude/commands/go.md", "body")]);
    assert_eq!(excluded(dir.path()), ["/.claude/.agentmux-*"]);
}
