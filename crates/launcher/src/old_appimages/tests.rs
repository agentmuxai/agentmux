use super::*;

fn touch(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn appimage(dir: &Path, version: &str) -> PathBuf {
    let file = dir.join(format!("AgentMux_{version}_amd64.AppImage"));
    touch(&file, "appimage");
    touch(&agentmux_common::runtime_mode::appimage_channel_file(&file), "stable\n");
    file
}

fn entry(apps: &Path, icons: &Path, hash: &str, target: &Path) {
    touch(
        &apps.join(format!("appimagekit_{hash}-AgentMux.desktop")),
        &format!("[Desktop Entry]\nType=Application\nName=AgentMux\nExec=\"{}\" %U\nIcon=appimagekit_{hash}_agentmux\n", target.display()),
    );
    for size in ["64x64", "256x256"] {
        touch(&icons.join("hicolor").join(size).join("apps").join(format!("appimagekit_{hash}_agentmux.png")), "png");
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn only_the_release_s_file_names_carry_a_version() {
    assert_eq!(appimage_version("AgentMux_0.60.28_amd64.AppImage"), Some((0, 60, 28)));
    assert_eq!(appimage_version("AgentMux_0.60.28_amd64-2.AppImage"), Some((0, 60, 28)));
    // What AppImageLauncher's integration makes of them.
    assert_eq!(appimage_version("AgentMux_0.60.29_amd64_9f8e7d.AppImage"), Some((0, 60, 29)));
    assert_eq!(appimage_version("AgentMux_0.60.29_amd64-2_9F8E7D12.AppImage"), Some((0, 60, 29)));
    assert_eq!(appimage_version("AgentMux_0.60.29_amd64_9.AppImage"), Some((0, 60, 29)), "one hex digit is enough");
    for other in [
        "AgentMux_0.60.29_amd64_.AppImage",
        "AgentMux_0.60.29_amd64_zzzzzz.AppImage",
        "AgentMux_0.60.29_amd64_9f8e7d_9f8e7d.AppImage",
        "AgentMux_0.60.29_amd64-_9f8e7d.AppImage",
        "AgentMux_0.60.29_amd64-x_9f8e7d.AppImage",
        "AgentMux_0.60.29_amd64_9f8e7d.AppImage.agentmux-channel",
        "AgentMux_0.60.28_amd64.AppImage.agentmux-channel",
        "AgentMux_0.60.28_amd64.AppImage.part",
        "AgentMux_0.60.28_amd64-x.AppImage",
        "AgentMux_0.60.28-rc1_amd64.AppImage",
        "AgentMux_0.60_amd64.AppImage",
        "agentmux_0.60.28_amd64.AppImage",
        "Other_0.60.28_amd64.AppImage",
        "AgentMux_0.60.28_arm64.AppImage",
    ] {
        assert_eq!(appimage_version(other), None, "{other}");
    }
}

#[test]
fn desktop_entries_name_the_file_they_start() {
    let exec = |l: &str| exec_target(&format!("[Desktop Entry]\nName=x\n{l}\nIcon=y\n"));
    assert_eq!(exec("Exec=\"/home/u/Applications/AgentMux_0.60.1_amd64.AppImage\" %U"), Some(PathBuf::from("/home/u/Applications/AgentMux_0.60.1_amd64.AppImage")));
    assert_eq!(exec("Exec=/home/u/Apps/AgentMux_0.60.1_amd64.AppImage %F"), Some(PathBuf::from("/home/u/Apps/AgentMux_0.60.1_amd64.AppImage")));
    assert_eq!(exec(r#"Exec="/home/u/My \"Apps\"/a b.AppImage" %U"#), Some(PathBuf::from(r#"/home/u/My "Apps"/a b.AppImage"#)));
    assert_eq!(exec("Exec=agentmux %U"), None, "a program found by name is not a file here");
    assert_eq!(exec_target("[Desktop Entry]\nName=x\n"), None);
}

#[test]
fn versions_compare_as_numbers_and_other_channels_and_other_names_stay() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let running = appimage(dir, "0.60.12");
    appimage(dir, "0.60.9");
    appimage(dir, "0.60.10");
    appimage(dir, "0.60.13");
    // srv's copy beside a file of another channel, recorded for it.
    let other = dir.join("AgentMux_0.60.8_amd64-2.AppImage");
    touch(&other, "x");
    touch(&agentmux_common::runtime_mode::appimage_channel_file(&other), "dev-lab\n");
    touch(&dir.join("notes.txt"), "keep");
    touch(&dir.join("AgentMux_0.60.7_amd64.AppImage.part"), "partial");
    let stale: Vec<String> = stale_appimages(&running, "0.60.12", None).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    // As strings, "0.60.9" would sort after "0.60.12" and be kept.
    assert_eq!(stale, ["AgentMux_0.60.10_amd64.AppImage", "AgentMux_0.60.9_amd64.AppImage"]);
    assert!(stale_appimages(&running, "dev", None).is_empty());
    assert!(stale_appimages(&dir.join("missing/AgentMux_0.60.12_amd64.AppImage"), "0.60.12", None).is_empty());
}

#[test]
fn removes_old_files_records_entries_and_icons_and_keeps_the_running_ones() {
    let root = tempfile::tempdir().unwrap();
    let apps_folder = root.path().join("Applications");
    let apps = root.path().join("share/applications");
    let icons = root.path().join("share/icons");
    let proc = root.path().join("proc");
    std::fs::create_dir_all(&proc).unwrap();
    let old1 = appimage(&apps_folder, "0.60.1");
    let old2 = appimage(&apps_folder, "0.60.2");
    let running = appimage(&apps_folder, "0.60.3");
    entry(&apps, &icons, "aaa", &old1);
    entry(&apps, &icons, "bbb", &old2);
    entry(&apps, &icons, "ccc", &running);
    // AgentMux's own entry for the removed file, one for the running file, and another program's.
    touch(&apps.join("agentmux-stable-0.60.1.desktop"), &format!("[Desktop Entry]\nExec=\"{}\" %F\n", old1.display()));
    touch(&apps.join("agentmux-stable-0.60.3.desktop"), &format!("[Desktop Entry]\nExec=\"{}\" %F\n", running.display()));
    touch(&apps.join("agentmux-dev.desktop"), "[Desktop Entry]\nExec=\"/home/u/dev/agentmux\" %F\n");
    touch(&apps.join("firefox.desktop"), &format!("[Desktop Entry]\nExec=\"{}\"\n", old1.display()));
    // An entry for a file an earlier clean-up already removed, and for a file elsewhere that still exists.
    entry(&apps, &icons, "ddd", &apps_folder.join("AgentMux_0.59.9_amd64.AppImage"));
    let elsewhere = appimage(&root.path().join("Elsewhere"), "0.59.1");
    entry(&apps, &icons, "eee", &elsewhere);

    let done = prune(&running, "0.60.3", &proc, (&apps, &icons), None);
    assert_eq!(done, Pruned { files: 2, bytes: 16, launchers: 4, icons: 6, in_use: 0 });
    assert_eq!(names(&apps_folder), ["AgentMux_0.60.3_amd64.AppImage", "AgentMux_0.60.3_amd64.AppImage.agentmux-channel"]);
    assert_eq!(
        names(&apps),
        [
            "agentmux-dev.desktop",
            "agentmux-stable-0.60.3.desktop",
            "appimagekit_ccc-AgentMux.desktop",
            "appimagekit_eee-AgentMux.desktop",
            "firefox.desktop"
        ]
    );
    assert_eq!(names(&icons.join("hicolor/256x256/apps")), ["appimagekit_ccc_agentmux.png", "appimagekit_eee_agentmux.png"]);
    assert!(elsewhere.is_file());
    // Nothing left to do the second time.
    assert_eq!(prune(&running, "0.60.3", &proc, (&apps, &icons), None), Pruned::default());
}

#[cfg(unix)]
#[test]
fn a_file_a_process_runs_from_stays_with_its_entry() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Applications");
    let apps = root.path().join("apps");
    let icons = root.path().join("icons");
    let proc = root.path().join("proc");
    let old_exe = appimage(&folder, "0.60.1");
    let old_env = appimage(&folder, "0.60.2");
    let old_free = appimage(&folder, "0.60.3");
    let running = appimage(&folder, "0.60.4");
    // The runtime that holds a mount runs from the file; an agent's shell only carries APPIMAGE.
    std::fs::create_dir_all(proc.join("101")).unwrap();
    symlink(&old_exe, proc.join("101/exe")).unwrap();
    touch(&proc.join("102/environ"), &format!("HOME=/home/u\0APPIMAGE={}\0PATH=/bin\0", old_env.display()));
    touch(&proc.join("self/environ"), "APPIMAGE=/nowhere\0");
    touch(&proc.join("103/environ"), &format!("NOTAPPIMAGE={}\0", old_free.display()));
    for (hash, file) in [("a", &old_exe), ("b", &old_env), ("c", &old_free)] {
        entry(&apps, &icons, hash, file);
    }
    assert!(in_use(&proc, &old_exe) && in_use(&proc, &old_env));
    assert!(!in_use(&proc, &old_free) && !in_use(&proc, &running));

    let done = prune(&running, "0.60.4", &proc, (&apps, &icons), None);
    assert_eq!((done.files, done.in_use, done.launchers, done.icons), (1, 2, 1, 2));
    assert!(old_exe.is_file() && old_env.is_file() && !old_free.exists());
    assert_eq!(names(&apps), ["appimagekit_a-AgentMux.desktop", "appimagekit_b-AgentMux.desktop"]);
}

#[test]
fn a_running_file_that_is_gone_removes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let old = appimage(root.path(), "0.60.1");
    let gone = root.path().join("AgentMux_0.60.2_amd64.AppImage");
    let done = prune(&gone, "0.60.2", &root.path().join("proc"), (&root.path().join("apps"), &root.path().join("icons")), None);
    assert_eq!(done, Pruned::default());
    assert!(old.is_file());
}

/// The delayed thread removes what `prune` does, after its delay and not before.
#[test]
fn the_thread_prunes_after_its_delay() {
    agentmux_common::home::name_a_temp_one_for_tests();
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Applications");
    let apps = root.path().join("apps");
    let icons = root.path().join("icons");
    let old = appimage(&folder, "0.60.1");
    let running = appimage(&folder, "0.60.2");
    entry(&apps, &icons, "aaa", &old);
    let handle = spawn_prune(std::time::Duration::from_millis(300), running.clone(), "0.60.2", (apps.clone(), icons.clone())).unwrap();
    assert!(old.is_file(), "nothing is removed before the delay");
    handle.join().unwrap();
    assert!(!old.exists() && running.is_file());
    assert!(names(&apps).is_empty());
}

/// Against the real `/proc`: a process started from the file counts, and stops counting when it ends.
#[cfg(target_os = "linux")]
#[test]
fn a_real_process_started_from_the_file_is_in_use() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("AgentMux_0.60.1_amd64.AppImage");
    // A copy of the shell, not of `sleep`: where coreutils is one multi-call program, a copy of `sleep`
    // under another name doesn't know what to run and exits at once. The trailing `:` keeps the shell
    // from exec'ing `sleep` in its own place, so the process stays this file.
    std::fs::copy("/bin/sh", &file).unwrap();
    let mut child = std::process::Command::new(&file).args(["-c", "sleep 30; :"]).spawn().unwrap();
    // Wait (bounded) for the process to show in /proc.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !in_use(Path::new("/proc"), &file) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(in_use(Path::new("/proc"), &file));
    assert!(!in_use(Path::new("/proc"), &root.path().join("AgentMux_0.60.2_amd64.AppImage")));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!in_use(Path::new("/proc"), &file));
}

/// The usual integrated case: the files AppImageLauncher integrated carry a hash suffix, and a record left behind by the
/// move was never repaired because the file was not started again.
#[test]
fn integrated_files_with_a_hash_suffix_go_with_their_entries() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Applications");
    let apps = root.path().join("apps");
    let icons = root.path().join("icons");
    let proc = root.path().join("proc");
    std::fs::create_dir_all(&proc).unwrap();
    let integrated = |version: &str, hash: &str| {
        let file = folder.join(format!("AgentMux_{version}_amd64_{hash}.AppImage"));
        touch(&file, "appimage");
        touch(&agentmux_common::runtime_mode::appimage_channel_file(&file), "stable\n");
        file
    };
    let old1 = integrated("0.60.1", "9f8e7d");
    let old2 = integrated("0.60.10", "1a2b3c4");
    let running = integrated("0.60.11", "abcdef0");
    let newer = integrated("0.60.12", "0123456");
    entry(&apps, &icons, "aaa", &old1);
    entry(&apps, &icons, "bbb", &old2);
    entry(&apps, &icons, "ccc", &running);

    let done = prune(&running, "0.60.11", &proc, (&apps, &icons), None);
    assert_eq!(done, Pruned { files: 2, bytes: 16, launchers: 2, icons: 4, in_use: 0 });
    assert!(!old1.exists() && !old2.exists() && running.is_file() && newer.is_file());
    assert_eq!(names(&apps), ["appimagekit_ccc-AgentMux.desktop"]);
}

/// A file moved by the integration, and not started since, has no record beside it: the account-wide record
/// gives its channel. A file of another channel stays, and so does one nothing is known about while the running
/// one has a channel.
#[test]
fn an_integrated_file_without_a_record_beside_it_takes_the_account_record_s_channel() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Applications");
    let record = root.path().join("shared").join(agentmux_common::appimage_record::RECORD_FILE);
    let proc = root.path().join("proc");
    std::fs::create_dir_all(&proc).unwrap();
    let running = appimage(&folder, "0.60.5");
    let moved = folder.join("AgentMux_0.60.1_amd64_9f8e7d.AppImage");
    let foreign = folder.join("AgentMux_0.60.2_amd64_1111111.AppImage");
    let unknown = folder.join("AgentMux_0.60.3_amd64_2222222.AppImage");
    for file in [&moved, &foreign, &unknown] {
        touch(file, "appimage");
    }
    agentmux_common::appimage_record::remember(&record, &moved, "stable").unwrap();
    agentmux_common::appimage_record::remember(&record, &foreign, "dev-lab").unwrap();

    assert_eq!(stale_appimages(&running, "0.60.5", None), Vec::<PathBuf>::new(), "without the account record none is known");
    assert_eq!(stale_appimages(&running, "0.60.5", Some(&record)), [moved.clone()]);
    let done = prune(&running, "0.60.5", &proc, (&root.path().join("apps"), &root.path().join("icons")), Some(&record));
    assert_eq!(done.files, 1);
    assert!(!moved.exists() && foreign.is_file() && unknown.is_file() && running.is_file());
}
