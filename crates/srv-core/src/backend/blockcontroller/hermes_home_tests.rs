// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const URL: &str = "http://ollama.example.org:11434/v1";

fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn dirs(d: &[&str]) -> Vec<String> {
    d.iter().map(|s| s.to_string()).collect()
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn an_agent_that_names_an_endpoint_gets_its_own_home_with_the_block_and_the_account_home_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let mut env = env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_MODEL", "qwen3:32b"), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "uid-1")]);
    prepare_home(&mut env).unwrap();
    let own = shared.join("profiles").join("uid-1");
    assert_eq!(env["HERMES_HOME"], own.to_str().unwrap(), "the agent runs in its own home");
    let first = read(&own.join("config.yaml"));
    assert!(first.contains("base_url: \"http://ollama.example.org:11434/v1\"") && first.contains("default: \"qwen3:32b\""));
    assert!(!shared.join("config.yaml").exists(), "the account's home holds no file of ours");
    // A second launch of the same agent (its env is built again from the account's home) changes nothing.
    let stamp = std::fs::metadata(own.join("config.yaml")).unwrap().modified().unwrap();
    let mut again = env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_MODEL", "qwen3:32b"), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "uid-1")]);
    prepare_home(&mut again).unwrap();
    assert_eq!(read(&own.join("config.yaml")), first);
    assert_eq!(std::fs::metadata(own.join("config.yaml")).unwrap().modified().unwrap(), stamp, "an unchanged answer is not rewritten");
    let leftovers: Vec<_> = std::fs::read_dir(&own).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(leftovers, ["config.yaml"], "no temporary file is left, and no copy of the account's");
}

#[test]
fn two_agents_of_one_account_keep_their_own_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    for (uid, url) in [("a", "http://one.example.org/v1"), ("b", "http://two.example.org/v1")] {
        let mut env = env_of(&[("OPENAI_BASE_URL", url), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", uid)]);
        prepare_home(&mut env).unwrap();
    }
    let config = |uid: &str| read(&shared.join("profiles").join(uid).join("config.yaml"));
    assert!(config("a").contains("one.example.org") && !config("a").contains("two.example.org"));
    assert!(config("b").contains("two.example.org") && !config("b").contains("one.example.org"));
}

#[test]
fn an_agent_with_no_uid_or_no_account_home_keeps_the_environment_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let home = shared.to_str().unwrap();
    for pairs in [
        vec![("HERMES_HOME", home)],
        vec![("OPENAI_BASE_URL", URL), ("HERMES_HOME", home)],
        vec![("OPENAI_BASE_URL", URL), ("HERMES_HOME", home), ("AGENTMUX_AGENT_UID", "../..")],
        vec![("OPENAI_BASE_URL", URL), ("AGENTMUX_AGENT_UID", "uid-1")],
    ] {
        let mut env = env_of(&pairs);
        let before = env.clone();
        prepare_home(&mut env).unwrap();
        assert_eq!(env, before, "{pairs:?}");
    }
    assert!(!shared.exists(), "nothing was created");
}

#[test]
fn a_uid_cannot_name_a_folder_outside_the_profiles_folder() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let mut env = env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "../evil/x")]);
    prepare_home(&mut env).unwrap();
    assert_eq!(env["HERMES_HOME"], shared.join("profiles").join("evilx").to_str().unwrap());
}

#[test]
fn an_agent_that_names_no_endpoint_has_its_own_home_on_the_accounts_settings_and_never_a_copy_of_its_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    std::fs::create_dir_all(shared.join("memories")).unwrap();
    std::fs::write(shared.join("config.yaml"), "display:\n  compact: true\n").unwrap();
    std::fs::write(shared.join("auth.json"), "{\"token\":1}").unwrap();
    std::fs::write(shared.join(".env"), "KEY=1\nOTHER=\"two words\"\n").unwrap();
    std::fs::write(shared.join("memories").join("MEMORY.md"), "mixed").unwrap();
    std::fs::write(shared.join("state.db"), "sessions").unwrap();
    let mut env = env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "uid-1"), ("OTHER", "set by the launch")]);
    prepare_home(&mut env).unwrap();
    let own = shared.join("profiles").join("uid-1");
    assert_eq!(env["HERMES_HOME"], own.to_str().unwrap());
    // Hermes reads the account's `auth.json` as the root store of its profile folder: the folder is `<root>/profiles/<name>`.
    assert_eq!(own.parent().unwrap().file_name().unwrap(), "profiles");
    assert_eq!(own.parent().unwrap().parent().unwrap(), shared);
    assert_eq!(read(&own.join("config.yaml")), "display:\n  compact: true\n", "the account's settings, with no skills folder to read yet");
    assert!(!own.join("auth.json").exists() && !own.join(".env").exists(), "no copy of the sign-in is left in the agent's home");
    assert_eq!((env["KEY"].as_str(), env["OTHER"].as_str()), ("1", "set by the launch"), "the account's keys are the process's, the launch's own win");
    // What the account's home holds is kept as it is, and not split or copied.
    assert_eq!(read(&shared.join("auth.json")), "{\"token\":1}");
    assert_eq!(read(&shared.join("memories").join("MEMORY.md")), "mixed");
    assert_eq!(read(&shared.join("state.db")), "sessions");
    assert!(!own.join("memories").exists() && !own.join("state.db").exists());
}

#[test]
fn the_account_env_is_read_as_dotenv_reads_a_plain_file() {
    let got = parse_dotenv("# c\n\nA=1\nexport B = two  \nC=\"x y\" # t\nD='q'\nE=v # note\n1BAD=x\nF G=h\nNOEQUALS\nH=\"open\nK=\"a\\\"b\"\nL=\"l1\\nl2\"\nM='it\\'s'\n");
    let want: Vec<(String, String)> = [("A", "1"), ("B", "two"), ("C", "x y"), ("D", "q"), ("E", "v"), ("K", "a\"b"), ("L", "l1\nl2"), ("M", "it's")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    assert_eq!(got, want);
}

#[test]
fn the_account_env_takes_the_last_assignment_and_expands_references_as_dotenv_does() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    std::fs::create_dir_all(&shared).unwrap();
    let file = "OPENAI_API_KEY=old\nOPENAI_API_KEY=new\nTWICE_49793=1\nTWICE_49793=2\nBASE_KEY=x\nANTHROPIC_API_KEY=${BASE_KEY}\nMINE=file\n\
                REFS=a-${BASE_KEY}-${TWICE_49793}-${MINE}-$BASE_KEY\nGONE=<${NOT_SET_ANYWHERE_49793}>\n\
                BACK=${NOT_SET_ANYWHERE_49793:-fallback}\nBASE_KEY=${BASE_KEY}2\nOPEN=${BASE_KEY\nODD=${a:b}\n";
    std::fs::write(shared.join(".env"), file).unwrap();
    let mut env = env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u"), ("MINE", "the launch's")]);
    prepare_home(&mut env).unwrap();
    let got = |key: &str| env[key].as_str();
    assert_eq!(got("OPENAI_API_KEY"), "new", "the last assignment of a key");
    assert_eq!(got("ANTHROPIC_API_KEY"), "x", "a reference reads what the file assigned above it");
    assert_eq!(got("REFS"), "a-x-2-the launch's-$BASE_KEY", "the launch's own value wins; a bare $NAME is text");
    assert_eq!((got("GONE"), got("BACK")), ("<>", "fallback"));
    assert_eq!((got("BASE_KEY"), got("MINE")), ("x2", "the launch's"));
    assert_eq!((got("OPEN"), got("ODD")), ("${BASE_KEY", "${a:b}"), "text that is no reference stays");
}

#[test]
fn a_reference_reads_the_file_before_the_inherited_environment() {
    let launch = |name: &str| (name == "MINE").then(|| "launch".to_string());
    let inherited = |name: &str| Some(format!("inherited-{name}"));
    let pairs = [("BASE", "file"), ("MINE", "file"), ("REF", "${BASE}-${MINE}-${ELSE}")].map(|(k, v)| (k.to_string(), v.to_string()));
    let got = resolve_dotenv(pairs.to_vec(), &launch, &inherited);
    assert_eq!(got[2].1, "file-launch-inherited-ELSE");
}

#[test]
fn a_moved_home_that_holds_copies_of_the_sign_in_has_them_taken_out_once() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let earlier = shared.join("agents").join("u");
    std::fs::create_dir_all(&earlier).unwrap();
    std::fs::write(earlier.join(".account-copy"), "this home holds copies of the account's settings and sign-in\n").unwrap();
    std::fs::write(earlier.join("auth.json"), "{}").unwrap();
    std::fs::write(earlier.join(".env"), "OPENAI_API_KEY=account\n").unwrap();
    let launch = || prepare_home(&mut env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")])).unwrap();
    launch();
    let own = shared.join("profiles").join("u");
    assert!(!own.join("auth.json").exists() && !own.join(".env").exists());
    // A sign-in file of Hermes's own for the agent, made after that, is left alone.
    std::fs::write(own.join("auth.json"), "{\"own\":1}").unwrap();
    launch();
    assert_eq!(read(&own.join("auth.json")), "{\"own\":1}");
}

#[test]
fn an_agent_of_the_earlier_layout_keeps_its_home_and_all_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let earlier = shared.join("agents").join("uid-1");
    std::fs::create_dir_all(earlier.join("memories")).unwrap();
    std::fs::write(earlier.join("memories").join("MEMORY.md"), "learned").unwrap();
    let mut env = env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "uid-1")]);
    prepare_home(&mut env).unwrap();
    let own = shared.join("profiles").join("uid-1");
    assert_eq!(env["HERMES_HOME"], own.to_str().unwrap());
    assert_eq!(read(&own.join("memories").join("MEMORY.md")), "learned");
    assert!(!earlier.exists());
}

#[test]
fn an_agent_that_names_an_endpoint_gets_none_of_the_accounts_settings_or_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("config.yaml"), "model:\n  default: mine\n").unwrap();
    std::fs::write(shared.join("auth.json"), "{}").unwrap();
    std::fs::write(shared.join(".env"), "OPENAI_API_KEY=account\n").unwrap();
    let mut env = env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "uid-1")]);
    prepare_home(&mut env).unwrap();
    let own = shared.join("profiles").join("uid-1");
    assert!(!own.join("auth.json").exists() && !own.join(".env").exists());
    assert!(read(&own.join("config.yaml")).contains(URL), "its own endpoint is the model, not the account's");
}

#[test]
fn an_agent_that_changes_between_the_account_and_an_endpoint_never_carries_one_into_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("config.yaml"), "model:\n  default: account-model\n").unwrap();
    std::fs::write(shared.join("auth.json"), "{}").unwrap();
    std::fs::write(shared.join(".env"), "OPENAI_API_KEY=account\n").unwrap();
    // An earlier build copied them into the agent's home: they are taken out when the agent names an endpoint.
    let own = shared.join("profiles").join("u");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join(".account-copy"), "this home holds copies of the account's settings and sign-in\n").unwrap();
    std::fs::write(own.join("auth.json"), "{}").unwrap();
    std::fs::write(own.join(".env"), "OPENAI_API_KEY=account\n").unwrap();
    std::fs::write(own.join("config.yaml"), "model:\n  default: account-model\n").unwrap();
    let launch = |url: Option<&str>| {
        let mut pairs = vec![("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")];
        pairs.extend(url.map(|u| ("OPENAI_BASE_URL", u)));
        prepare_home(&mut env_of(&pairs)).unwrap();
    };
    launch(None);
    assert!(read(&own.join("config.yaml")).contains("account-model"));
    assert!(!own.join("auth.json").exists() && !own.join(".env").exists(), "the copies an earlier build made are taken out, on an account launch too");
    std::fs::write(own.join("config.yaml"), "model:\n  default: mine\n").unwrap();
    // It now names an endpoint: nothing of the account's is in its home, and the endpoint is the model.
    launch(Some(URL));
    assert!(!own.join("auth.json").exists() && !own.join(".env").exists());
    let on_endpoint = read(&own.join("config.yaml"));
    assert!(on_endpoint.contains(URL) && !on_endpoint.contains("account-model") && !on_endpoint.contains("mine"), "{on_endpoint}");
    assert_eq!(read(&own.join(ACCOUNT_SETTINGS)), "model:\n  default: mine\n", "its settings are kept aside, not lost");
    // And back: its settings and the sign-in are there again, and the endpoint's block is not.
    launch(None);
    assert_eq!(read(&own.join("config.yaml")), "model:\n  default: mine\n");
    assert!(!own.join("auth.json").exists() && !own.join(".env").exists(), "the sign-in is read through the profile layout, not copied");
    assert!(!read(&own.join(ENDPOINT_SETTINGS)).is_empty(), "the file it had for the endpoint is kept aside");
}

#[test]
fn an_agent_that_began_on_an_endpoint_gets_the_accounts_settings_when_it_leaves_it() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("config.yaml"), "display:\n  compact: true\n").unwrap();
    prepare_home(&mut env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")])).unwrap();
    prepare_home(&mut env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")])).unwrap();
    let text = read(&shared.join("profiles").join("u").join("config.yaml"));
    assert_eq!(text, "display:\n  compact: true\n", "the account's settings, and not the endpoint's block");
}

#[test]
fn the_accounts_skills_folder_is_read_by_every_agents_hermes_and_the_agents_own_are_not_shared() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    std::fs::create_dir_all(shared.join("skills").join("old-skill")).unwrap();
    for uid in ["a", "b"] {
        let mut env = env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", uid)]);
        prepare_home(&mut env).unwrap();
        let text = read(&shared.join("profiles").join(uid).join("config.yaml"));
        assert!(text.contains("skills:\n  external_dirs:\n    - \"") && text.contains("hermes") && text.contains("skills\""), "{text}");
        assert!(!shared.join("profiles").join(uid).join("skills").exists(), "an agent's own skills are made by Hermes in its own home");
    }
}

#[test]
fn the_libraries_folder_for_the_agent_is_read_beside_the_archive() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let library = dir.path().join("library");
    std::fs::create_dir_all(shared.join("skills")).unwrap();
    std::fs::create_dir_all(&library).unwrap();
    let mut env = env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "a"), (SKILLS_DIR_VAR, library.to_str().unwrap())]);
    prepare_home(&mut env).unwrap();
    let text = read(&shared.join("profiles").join("a").join("config.yaml"));
    let at = |p: &Path| text.find(&format!("- {}", quoted(&p.to_string_lossy()).unwrap())).unwrap_or(usize::MAX);
    assert!(at(&shared.join("skills")) < at(&library), "{text}");
    // A folder that is not there (yet) is left out.
    let mut gone = env_of(&[("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "b"), (SKILLS_DIR_VAR, "/nowhere/at/all")]);
    prepare_home(&mut gone).unwrap();
    assert!(!read(&shared.join("profiles").join("b").join("config.yaml")).contains("nowhere"));
}

#[test]
fn the_skills_block_follows_the_folder_and_leaves_the_rest_of_the_file_alone() {
    let own = "model:\n  default: x\n# note\n";
    let added = skills_edit(Some(own), &dirs(&["/s/skills"])).unwrap();
    assert!(added.starts_with(own) && added.contains("    - \"/s/skills\"\n"), "{added}");
    assert_eq!(skills_edit(Some(&added), &dirs(&["/s/skills"])), None, "the same folder changes nothing");
    let moved = skills_edit(Some(&added), &dirs(&["/t/skills"])).unwrap();
    assert!(moved.starts_with(own) && moved.contains("/t/skills") && !moved.contains("/s/skills"));
    assert_eq!(skills_edit(Some(&added), &[]).unwrap(), own, "no folder any more: only our block goes");
    assert_eq!(skills_edit(Some(own), &[]), None);
    assert_eq!(skills_edit(None, &[]), None);
    let two = skills_edit(None, &dirs(&["/a", "/b"])).unwrap();
    assert!(two.contains("    - \"/a\"\n    - \"/b\"\n"), "{two}");
    assert!(skills_edit(None, &dirs(&["/s"])).unwrap().starts_with(BEGIN));
}

#[test]
fn a_skills_key_of_the_persons_own_or_a_file_that_is_not_one_plain_mapping_is_left_alone() {
    let s = dirs(&["/s"]);
    assert_eq!(skills_edit(Some("skills:\n  creation_nudge_interval: 5\n"), &s), None);
    assert_eq!(skills_edit(Some("\"skills\": {}\n"), &s), None);
    assert_eq!(skills_edit(Some("[1, 2]\n"), &s), None);
    assert_eq!(skills_edit(Some("a: 1\n---\nb: 2\n"), &s), None);
    assert!(skills_edit(Some("a: 1\r\n"), &s).unwrap().contains("\r\n    - "), "a CRLF file gets CRLF lines");
}

#[test]
fn a_home_that_cannot_be_made_is_an_error_and_the_agent_is_never_left_on_the_accounts_home() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let own = shared.join("profiles").join("u");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("config.yaml"), [0xff, 0xfe, 0x00]).unwrap();
    let mut env = env_of(&[("OPENAI_BASE_URL", URL), ("HERMES_HOME", shared.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")]);
    assert!(prepare_home(&mut env).is_err());
    assert_eq!(env["HERMES_HOME"], own.to_str().unwrap(), "not the account's home, whatever failed");
}

#[test]
fn a_config_that_is_not_text_is_an_error_and_is_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.yaml"), [0xff, 0xfe, 0x00]).unwrap();
    assert!(write_config(dir.path(), Some(URL), None, false, &[]).is_err());
    assert_eq!(std::fs::read(dir.path().join("config.yaml")).unwrap(), [0xff, 0xfe, 0x00]);
}

#[test]
fn a_route_agents_gateway_token_reaches_hermes_by_reference_and_never_lands_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("hermes");
    let mut env = env_of(&[
        ("OPENAI_BASE_URL", URL),
        ("OPENAI_API_KEY", "amxg_secret_token"),
        ("HERMES_MODEL", "qwen3:32b"),
        ("HERMES_HOME", shared.to_str().unwrap()),
        ("AGENTMUX_AGENT_UID", "uid-1"),
    ]);
    prepare_home(&mut env).unwrap();
    let text = read(&shared.join("profiles").join("uid-1").join("config.yaml"));
    assert!(text.contains("  api_key: \"${OPENAI_API_KEY}\"\n"), "Hermes sends no-key-required to a custom endpoint unless the file names the key: {text}");
    assert!(!text.contains("amxg_secret_token"), "the token stays in the environment: {text}");
    assert_eq!(env["OPENAI_API_KEY"], "amxg_secret_token", "and the environment still carries it");
}

#[test]
fn a_moved_agent_takes_its_memory_to_the_new_account_and_no_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let account = |name: &str| dir.path().join("identities").join(name).join("hermes");
    for name in ["a", "b"] {
        std::fs::create_dir_all(account(name)).unwrap();
        std::fs::write(account(name).join("config.yaml"), format!("display:\n  name: {name}\n")).unwrap();
    }
    let launch = |name: &str| {
        let mut env = env_of(&[("HERMES_HOME", account(name).to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")]);
        prepare_home(&mut env).unwrap();
        PathBuf::from(&env["HERMES_HOME"])
    };
    let first = launch("a");
    std::fs::create_dir_all(first.join("memories")).unwrap();
    std::fs::write(first.join("memories").join("MEMORY.md"), "learned").unwrap();
    std::fs::write(first.join("auth.json"), "{}").unwrap();

    let second = launch("b");
    assert_eq!(second, account("b").join("profiles").join("u"));
    assert_eq!(read(&second.join("memories").join("MEMORY.md")), "learned");
    assert!(!second.join("auth.json").exists(), "the sign-in does not move");
    assert!(read(&second.join("config.yaml")).contains("name: b"), "the new account's settings");
    assert!(!first.exists(), "one home, not two that drift apart");
    // And back again, with the sign-in the agent made for itself under the first account.
    let back = launch("a");
    assert_eq!(read(&back.join("memories").join("MEMORY.md")), "learned");
    assert_eq!(read(&back.join("auth.json")), "{}");
}
