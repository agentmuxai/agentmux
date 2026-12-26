// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::*;
use crate::backend::pack::sign_folder;
use crate::backend::widget::packages::WidgetState;
use crate::backend::widget::signature::test_keys;

const RUNNING: &str = "1.0.0";

/// What the app around the store does: which widgets saved data, and the widget scan.
struct App {
    widgets: Arc<WidgetPackages>,
    data: Arc<Mutex<BTreeSet<String>>>,
}

impl PackHost for App {
    fn has_data(&self, widget: &str) -> Option<bool> {
        Some(self.data.lock().unwrap().contains(widget))
    }

    fn purge_data(&self, widget: &str) -> Result<(), String> {
        self.data.lock().unwrap().remove(widget);
        Ok(())
    }

    fn move_data(&self, from: &str, to: &str) -> Result<(), String> {
        let mut data = self.data.lock().unwrap();
        if data.remove(from) {
            data.insert(to.to_string());
        }
        Ok(())
    }

    fn rescan(&self) {
        self.widgets.rescan(&Default::default());
    }
}

/// One computer with one AgentMux on it.
struct Computer {
    tmp: tempfile::TempDir,
    store: PackStore,
    app: App,
}

fn widgets_at(home: &Path) -> Arc<WidgetPackages> {
    let widgets = Arc::new(WidgetPackages::new(home.join("widgets"), &home.join("data"), "secret".into()));
    widgets.rescan(&Default::default());
    widgets
}

impl Computer {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("widgets")).unwrap();
        let widgets = widgets_at(tmp.path());
        let store = PackStore::new(widgets.clone(), RUNNING);
        let app = App { widgets, data: Arc::default() };
        Self { tmp, store, app }
    }

    /// As after an upgrade: what is this AgentMux's own is in `data` from now on.
    fn keeps_in(&mut self, data: &Path) {
        let widgets = Arc::new(WidgetPackages::new(self.tmp.path().join("widgets"), data, "secret".into()));
        widgets.rescan(&Default::default());
        self.store = PackStore::new(widgets.clone(), RUNNING);
        self.app.widgets = widgets;
    }

    /// AgentMux stops and starts again: what it held in memory is read from the disk.
    fn restart(&mut self) {
        repair_at_start(&self.tmp.path().join("widgets"));
        let widgets = widgets_at(self.tmp.path());
        self.store = PackStore::new(widgets.clone(), RUNNING);
        self.app.widgets = widgets;
        self.store.settle_at_start(&self.app);
    }

    fn stage(&self, source: &Path) -> Result<PackAsk, Refusal> {
        self.store.stage(source, None, &self.app)
    }

    fn answer(&self, ask: &PackAsk) -> Result<(), Refusal> {
        let signer = ask.signature.fingerprint.as_deref().unwrap_or_default();
        self.store.approve(&ask.id, &ask.question, &ask.hash, signer, &self.app)
    }

    fn install(&self, source: &Path) -> PackAsk {
        let ask = self.stage(source).unwrap();
        self.answer(&ask).unwrap();
        ask
    }

    fn pack(&self, id: &str) -> Option<PackInfo> {
        self.store.list(&self.app).unwrap().into_iter().find(|p| p.id == id)
    }

    fn widget(&self, id: &str) -> Option<WidgetPackageInfo> {
        self.app.widgets.rescan(&Default::default()).into_iter().find(|w| w.id == id)
    }

    fn page(&self, id: &str) -> Option<String> {
        std::fs::read_to_string(self.tmp.path().join("widgets").join(id).join("index.html")).ok()
    }

    fn saves(&self, widget: &str) {
        self.app.data.lock().unwrap().insert(widget.to_string());
    }

    fn widget_by_hand(&self, id: &str, body: &str, seed: Option<u8>) {
        let dir = self.tmp.path().join("widgets").join(id);
        write_widget(&dir, id, body, &[], seed);
        let info = self.widget(id).unwrap();
        self.app.widgets.approve(id, &info.hash, info.signature.fingerprint.as_deref().unwrap_or_default()).unwrap();
    }

    /// A pack folder outside AgentMux, of `widgets` as (id, page, permissions).
    fn source(&self, folder: &str, id: &str, version: &str, widgets: &[(&str, &str, &[&str])], seed: Option<u8>) -> PathBuf {
        let dir = self.tmp.path().join("sources").join(folder);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let listed: String = widgets.iter().map(|(w, _, _)| format!("  - widgets/{w}\n")).collect();
        let yaml = format!("manifestVersion: 1\nid: {id}\nversion: {version}\nname: A pack\nsummary: For a test.\nwidgets:\n{listed}");
        std::fs::write(dir.join("pack.yaml"), yaml).unwrap();
        for (widget, body, permissions) in widgets {
            write_widget(&dir.join("widgets").join(widget), widget, body, permissions, None);
        }
        if let Some(seed) = seed {
            sign_folder(&dir, &[seed; 32], RUNNING).unwrap();
        }
        dir
    }
}

fn write_widget(dir: &Path, id: &str, body: &str, permissions: &[&str], seed: Option<u8>) {
    std::fs::create_dir_all(dir).unwrap();
    let manifest = serde_json::json!({
        "manifestVersion": 1, "id": id, "name": id, "version": "1.0.0", "permissions": permissions,
        "contributes": { "panes": [{ "name": "main" }] },
    });
    std::fs::write(dir.join("widget.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("index.html"), body).unwrap();
    if let Some(seed) = seed {
        let hash = package_hash(&hash_files(dir).unwrap());
        std::fs::write(dir.join(signature::SIG_FILE), test_keys::sig_file(seed, id, "1.0.0", &hash)).unwrap();
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, Refusal>) -> &'static str {
    result.unwrap_err().code
}

#[test]
fn a_pack_installs_only_on_the_persons_answer_and_only_what_was_shown() {
    let pc = Computer::new();
    let source = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &["storage"]), ("acme.b", "b1", &[])], Some(7));
    let ask = pc.stage(&source).unwrap();
    assert_eq!(ask.change, PackChange::Install);
    assert_eq!(ask.signature.state, SignatureState::SignedNew);
    assert!(ask.widgets.iter().all(|w| w.change == PackWidgetChange::Added && w.added_permissions.is_empty()));
    assert!(pc.page("acme.a").is_none(), "asking puts nothing in place");
    assert!(pc.pack("acme.desk").is_none());
    assert_eq!(pc.store.waiting(&pc.app), vec![ask.clone()]);

    let fingerprint = ask.signature.fingerprint.clone().unwrap();
    let (question, hash, key) = (ask.question.as_str(), ask.hash.as_str(), fingerprint.as_str());
    for (question, hash, signer) in [("another", hash, key), (question, question, key), (question, hash, "")] {
        assert_eq!(code(pc.store.approve("acme.desk", question, hash, signer, &pc.app)), "changed");
    }
    // The source changes after the question: what was shown is what goes in.
    std::fs::write(source.join("widgets/acme.a/index.html"), "other").unwrap();
    pc.answer(&ask).unwrap();

    assert_eq!(pc.page("acme.a").as_deref(), Some("a1"));
    let widget = pc.widget("acme.b").unwrap();
    assert_eq!(widget.state, WidgetState::Approved);
    assert_eq!(widget.pack.as_deref(), Some("acme.desk"));
    assert_eq!(widget.signature.state, SignatureState::Signed, "the pack's signature covers it");
    let pack = pc.pack("acme.desk").unwrap();
    assert_eq!((pack.state, pack.version.as_str(), pack.previous), (PackState::Ok, "1.0.0", None));
    assert!(pc.store.waiting(&pc.app).is_empty());
}

#[test]
fn a_waiting_copy_that_changed_is_refused_and_an_old_question_goes() {
    let pc = Computer::new();
    let source = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None);
    let ask = pc.stage(&source).unwrap();
    let waiting = pc.tmp.path().join("data").join(WAITING_DIR).join("acme.desk");
    std::fs::write(waiting.join("pack/widgets/acme.a/index.html"), "swapped").unwrap();
    assert_eq!(code(pc.answer(&ask)), "changed");
    assert!(pc.page("acme.a").is_none());

    pc.stage(&source).unwrap();
    let text = std::fs::read_to_string(waiting.join("ask.json")).unwrap();
    let mut kept: Value = serde_json::from_str(&text).unwrap();
    kept["stagedAt"] = json!(chrono::Utc::now().timestamp() - WAITING_SECS - 1);
    std::fs::write(waiting.join("ask.json"), kept.to_string()).unwrap();
    assert!(pc.store.waiting(&pc.app).is_empty());
    assert!(!waiting.exists());

    // A second question for the same pack has its own id: the first one's answer no longer counts, nor cancels it.
    let first = pc.stage(&source).unwrap();
    let ask = pc.stage(&source).unwrap();
    assert_ne!(first.question, ask.question);
    assert_eq!(code(pc.answer(&first)), "changed");
    pc.store.cancel("acme.desk", &first.question);
    assert_eq!(pc.store.waiting(&pc.app), vec![ask.clone()]);
    pc.store.cancel("acme.desk", &ask.question);
    assert_eq!(code(pc.answer(&ask)), "gone");
}

#[test]
fn an_answer_counts_only_for_what_the_question_compared_with() {
    let pc = Computer::new();
    pc.widget_by_hand("acme.a", "by hand", None);
    let ask = pc.stage(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None)).unwrap();
    // The widget the pack would take over changes after the question.
    std::fs::write(pc.tmp.path().join("widgets/acme.a/index.html"), "newer work").unwrap();
    assert_eq!(code(pc.answer(&ask)), "changed");
    assert_eq!(pc.page("acme.a").as_deref(), Some("newer work"));
    let again = pc.store.waiting(&pc.app).remove(0);
    assert_ne!(again.question, ask.question);
    pc.answer(&again).unwrap();

    // So does the installed version.
    let two = pc.stage(&pc.source("two", "acme.desk", "2.0.0", &[("acme.a", "a2", &[])], None)).unwrap();
    let record = pc.tmp.path().join("packs/acme.desk").join(RECORD_FILE);
    let mut kept: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    kept["hash"] = json!("something else");
    std::fs::write(&record, kept.to_string()).unwrap();
    assert_eq!(code(pc.answer(&two)), "changed");
}

#[test]
fn a_pack_whose_record_cant_be_read_is_removed_with_its_data_kept_and_nothing_replaces_it() {
    let pc = Computer::new();
    let source = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None);
    pc.install(&source);
    pc.saves("acme.a");
    std::fs::write(pc.tmp.path().join("packs/acme.desk").join(RECORD_FILE), "not json").unwrap();
    let pack = pc.pack("acme.desk").unwrap();
    assert_eq!((pack.state, pack.can_keep_data), (PackState::Broken, None));
    assert_eq!(code(pc.stage(&source)), "damaged");
    let lone = pc.tmp.path().join("lone").join("acme.a");
    write_widget(&lone, "acme.a", "mine", &[], None);
    assert!(packages::install(&pc.tmp.path().join("widgets"), &lone, true).is_err(), "still the pack's widget");
    pc.store.remove("acme.desk", true, &pc.app).unwrap();
    assert!(pc.page("acme.a").is_none());
    assert_eq!(pc.app.has_data("acme.a"), Some(true));
}

#[test]
fn a_signed_pack_that_comes_back_under_another_key_or_none_is_refused() {
    let pc = Computer::new();
    let widgets: &[(&str, &str, &[&str])] = &[("acme.a", "a1", &[])];
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", widgets, Some(7)));
    pc.saves("acme.a");
    for seed in [Some(8), None] {
        let other = pc.source("other", "acme.desk", "2.0.0", &[("acme.a", "theirs", &[])], seed);
        assert_eq!(code(pc.stage(&other)), "other-maker", "{seed:?}");
    }
    assert_eq!(pc.page("acme.a").as_deref(), Some("a1"));

    // Unsigned that starts to be signed, by any key, is an update.
    pc.install(&pc.source("plain", "acme.plain", "1.0.0", &[("acme.p", "p1", &[])], None));
    let signed = pc.source("plain", "acme.plain", "1.1.0", &[("acme.p", "p2", &[])], Some(9));
    assert_eq!(pc.install(&signed).change, PackChange::Update);
}

#[test]
fn an_older_version_is_a_downgrade_and_going_back_keeps_the_data() {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &["storage"])], Some(7)));
    pc.saves("acme.a");
    let two = pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a2", &["storage", "files"])], Some(7));
    let listed = pc.pack("acme.desk").unwrap();
    assert_eq!((listed.newer.as_deref(), listed.source_problem), (Some("2.0.0"), None));
    let ask = pc.install(&two);
    assert_eq!(ask.change, PackChange::Update);
    assert_eq!(ask.widgets[0].added_permissions, ["files".to_string()]);
    assert_eq!(pc.pack("acme.desk").unwrap().previous.as_deref(), Some("1.0.0"));

    let older = pc.source("older", "acme.desk", "1.5.0", &[("acme.a", "a15", &[])], Some(7));
    assert_eq!(pc.stage(&older).unwrap().change, PackChange::Downgrade);
    pc.store.waiting(&pc.app).iter().for_each(|ask| pc.store.cancel(&ask.id, &ask.question));

    let back = pc.store.stage_previous("acme.desk", None, &pc.app).unwrap();
    assert_eq!((back.change, back.rollback, back.version.as_str()), (PackChange::Downgrade, true, "1.0.0"));
    assert_eq!(back.widgets[0].dropped_permissions, ["files".to_string()]);
    pc.answer(&back).unwrap();
    assert_eq!(pc.page("acme.a").as_deref(), Some("a1"));
    assert_eq!(pc.app.has_data("acme.a"), Some(true));
    assert_eq!(pc.pack("acme.desk").unwrap().previous, None);
    assert_eq!(code(pc.store.stage_previous("acme.desk", None, &pc.app)), "no-previous");
}

#[test]
fn a_widget_installed_by_hand_moves_in_with_its_data_unless_someone_else_signed_it() {
    let pc = Computer::new();
    pc.widget_by_hand("acme.a", "by hand", None);
    pc.saves("acme.a");
    let ask = pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7)));
    assert!(ask.widgets[0].replaces_installed_widget);
    assert_eq!(ask.widgets[0].change, PackWidgetChange::Updated);
    assert_eq!(pc.page("acme.a").as_deref(), Some("a1"));
    assert_eq!(pc.app.has_data("acme.a"), Some(true));

    pc.widget_by_hand("beta.b", "theirs", Some(3));
    let other = pc.source("beta", "beta.desk", "1.0.0", &[("beta.b", "ours", &[])], Some(4));
    assert_eq!(code(pc.stage(&other)), "other-maker");
    assert_eq!(pc.page("beta.b").as_deref(), Some("theirs"));
}

#[test]
fn a_widget_of_a_pack_changes_only_with_its_pack() {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None));
    let lone = pc.tmp.path().join("lone").join("acme.a");
    write_widget(&lone, "acme.a", "mine", &[], None);
    let err = packages::install(&pc.tmp.path().join("widgets"), &lone, true).unwrap_err();
    assert!(err.contains("acme.desk"), "{err}");
    let second = pc.source("second", "acme.other", "1.0.0", &[("acme.a", "x", &[])], None);
    assert_eq!(code(pc.stage(&second)), "taken");

    std::fs::write(pc.tmp.path().join("widgets/acme.a/index.html"), "edited").unwrap();
    assert_eq!(pc.pack("acme.desk").unwrap().state, PackState::Broken);
}

#[test]
fn a_pack_under_our_own_name_is_from_nobody_and_pins_nothing() {
    let pc = Computer::new();
    let source = pc.source("ours", "agentmux.x", "1.0.0", &[("agentmux.w", "w", &[])], Some(5));
    let ask = pc.stage(&source).unwrap();
    assert!(ask.unknown_maker);
    assert_eq!((ask.signature.state, ask.signature.fingerprint.clone()), (SignatureState::Unsigned, None));
    pc.answer(&ask).unwrap();
    assert!(!pc.app.widgets.pins().contains_key("agentmux"));
    let pack = pc.pack("agentmux.x").unwrap();
    assert!(pack.unknown_maker && pack.can_keep_data == Some(false));
    pc.saves("agentmux.w");
    pc.store.remove("agentmux.x", false, &pc.app).unwrap();
    assert_eq!(pc.app.has_data("agentmux.w"), Some(false), "there is nobody to keep it for");
}

#[test]
fn removing_deletes_the_widgets_and_their_data_or_keeps_it_for_the_same_key() {
    for (again, kept) in [(Some(7), true), (Some(8), false), (None, false)] {
        let mut pc = Computer::new();
        let widgets: &[(&str, &str, &[&str])] = &[("acme.a", "a1", &[])];
        let source = pc.source("desk", "acme.desk", "1.0.0", widgets, Some(7));
        pc.install(&source);
        pc.saves("acme.a");
        pc.store.remove("acme.desk", false, &pc.app).unwrap();
        assert!(pc.page("acme.a").is_none());
        assert!(pc.pack("acme.desk").is_none());
        assert!(pc.app.widgets.approval("acme.a").is_none(), "a later package here starts unapproved");
        assert_eq!(pc.app.has_data("acme.a"), Some(true), "kept unless the person says delete");

        // Another key may still ask, and is shown as not the publisher's usual one.
        let next = pc.source("next", "acme.desk", "1.0.0", &[("acme.a", "next", &[])], again);
        pc.restart();
        let ask = pc.install(&next);
        assert_eq!(ask.widgets[0].has_data, Some(kept), "{again:?}");
        assert_eq!(pc.app.has_data("acme.a"), Some(kept), "{again:?}");
        if !kept {
            // Set aside, not deleted: it is there for its own maker.
            let aside = format!("acme.a@{}", test_keys::public_key(7));
            assert_eq!(pc.app.has_data(&aside), Some(true), "{again:?}");
            pc.store.remove("acme.desk", true, &pc.app).unwrap();
            pc.install(&pc.source("back", "acme.desk", "1.0.0", widgets, Some(7)));
            assert_eq!((pc.app.has_data("acme.a"), pc.app.has_data(&aside)), (Some(true), Some(false)), "{again:?}");
        }
    }

    let pc = Computer::new();
    let source = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None);
    pc.install(&source);
    pc.saves("acme.a");
    assert_eq!(pc.pack("acme.desk").unwrap().can_keep_data, Some(false));
    pc.store.remove("acme.desk", false, &pc.app).unwrap();
    assert_eq!(pc.app.has_data("acme.a"), Some(false), "nobody signed it: there is nobody to keep it for");
    assert!(!pc.tmp.path().join("packs/acme.desk").exists());
}

#[test]
fn a_widget_a_later_version_drops_keeps_its_data_while_the_pack_is_installed() {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[]), ("acme.b", "b1", &[])], None));
    pc.saves("acme.b");
    let ask = pc.install(&pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a1", &[])], None));
    assert_eq!(ask.removed_widgets, ["acme.b".to_string()], "its name, which here is its id");
    assert_eq!(ask.widgets[0].change, PackWidgetChange::Unchanged);
    assert!(pc.page("acme.b").is_none());
    assert_eq!(pc.app.has_data("acme.b"), Some(true));
    pc.store.remove("acme.desk", true, &pc.app).unwrap();
    assert_eq!(pc.app.has_data("acme.b"), Some(false), "removing with the data takes the dropped widget's too");
}

/// A pack that had `acme.a` and `acme.b`, and whose version now has only `acme.a`.
fn dropped_one(seed: Option<u8>) -> Computer {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[]), ("acme.b", "b1", &[])], seed));
    pc.install(&pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a1", &[])], seed));
    assert!(pc.page("acme.b").is_none());
    pc
}

#[test]
fn removing_a_pack_leaves_a_folder_the_person_put_at_an_id_it_dropped() {
    for (seed, delete) in [(None, false), (Some(7), false), (Some(7), true)] {
        let pc = dropped_one(seed);
        pc.saves("acme.b");
        write_widget(&pc.tmp.path().join("widgets/acme.b"), "acme.b", "mine", &[], None);
        pc.app.rescan();
        pc.store.remove("acme.desk", delete, &pc.app).unwrap();
        assert!(pc.page("acme.a").is_none(), "what the pack has goes");
        assert_eq!(pc.page("acme.b").as_deref(), Some("mine"));
        assert_eq!(pc.widget("acme.b").unwrap().state, WidgetState::NeedsApproval, "it was never approved");
        // What the pack saved there is still the pack's: kept for its maker, or deleted.
        assert_eq!(pc.app.has_data("acme.b"), Some(seed.is_some() && !delete));
    }
}

#[test]
fn removing_a_pack_leaves_a_dropped_widget_the_person_put_back_and_uses_with_what_it_saved() {
    for delete in [false, true] {
        let mut pc = dropped_one(Some(7));
        write_widget(&pc.tmp.path().join("widgets/acme.b"), "acme.b", "b1", &[], None);
        assert_eq!(pc.widget("acme.b").unwrap().state, WidgetState::Approved, "the very files the person approved");
        pc.saves("acme.b");
        pc.store.remove("acme.desk", delete, &pc.app).unwrap();
        for _ in 0..2 {
            assert_eq!(pc.page("acme.b").as_deref(), Some("b1"));
            assert_eq!(pc.widget("acme.b").unwrap().state, WidgetState::Approved);
            assert_eq!(pc.app.has_data("acme.b"), Some(true));
            assert!(pc.app.widgets.kept_data("acme.b").is_none(), "nothing of it is set apart for a maker");
            pc.restart();
        }
    }
}

#[test]
fn a_dropped_widget_that_comes_back_says_so_before_it_replaces_a_folder_the_person_put_there() {
    for seed in [None, Some(7)] {
        for back in [false, true] {
            let pc = dropped_one(seed);
            pc.saves("acme.b");
            let stage = || match back {
                true => pc.store.stage_previous("acme.desk", None, &pc.app).unwrap(),
                false => {
                    let widgets: [(&str, &str, &[&str]); 2] = [("acme.a", "a1", &[]), ("acme.b", "b1", &[])];
                    pc.stage(&pc.source("desk", "acme.desk", "3.0.0", &widgets, seed)).unwrap()
                }
            };
            let of_b = |ask: &PackAsk| ask.widgets.iter().find(|w| w.id == "acme.b").cloned().unwrap();

            let ask = stage();
            assert!(!of_b(&ask).replaces_installed_widget, "nothing is there");
            assert_eq!(of_b(&ask).has_data, Some(true), "what it saved is the pack's own");

            write_widget(&pc.tmp.path().join("widgets/acme.b"), "acme.b", "mine", &[], None);
            assert_eq!(code(pc.answer(&ask)), "changed", "that question didn't name the folder");
            assert_eq!(pc.page("acme.b").as_deref(), Some("mine"));

            let ask = stage();
            assert!(of_b(&ask).replaces_installed_widget, "the question says it takes the folder's place");
            assert_eq!(of_b(&ask).change, PackWidgetChange::Updated);
            assert_eq!(pc.page("acme.b").as_deref(), Some("mine"), "nothing moves before the answer");
            pc.answer(&ask).unwrap();
            assert_eq!(pc.page("acme.b").as_deref(), Some("b1"));
            assert_eq!(pc.app.has_data("acme.b"), Some(true));
        }
    }
}

/// The version on the computer, when it is wholly one of the two.
fn whole(pc: &Computer) -> &'static str {
    let version = pc.pack("acme.desk").unwrap().version;
    let (version, pages, gone) = match version.as_str() {
        "1.0.0" => ("1.0.0", [("acme.a", "a1"), ("acme.b", "b1")], "acme.c"),
        _ => ("2.0.0", [("acme.a", "a2"), ("acme.c", "c2")], "acme.b"),
    };
    for (id, body) in pages {
        assert_eq!(pc.page(id).as_deref(), Some(body), "{id} of {version}");
        assert_eq!(pc.widget(id).unwrap().state, WidgetState::Approved, "{id} of {version}");
    }
    assert_eq!(pc.page(gone), None, "{gone} of {version}");
    assert_eq!(pc.pack("acme.desk").unwrap().state, PackState::Ok);
    version
}

#[test]
fn an_update_stopped_at_any_step_leaves_the_old_version_or_the_new() {
    let mut ends = BTreeSet::new();
    for stop_at in 1.. {
        let mut pc = Computer::new();
        pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[]), ("acme.b", "b1", &[])], None));
        pc.saves("acme.a");
        let ask = pc.stage(&pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a2", &[]), ("acme.c", "c2", &[])], None)).unwrap();
        pc.store.stop_at.store(stop_at, Ordering::SeqCst);
        let stopped = catch_unwind(AssertUnwindSafe(|| pc.answer(&ask))).is_err();
        pc.restart();
        ends.insert(whole(&pc));
        assert_eq!(pc.app.has_data("acme.a"), Some(true));
        assert!(!pc.tmp.path().join("packs/.swap").exists());
        if !stopped {
            assert!(stop_at > 8, "only {stop_at} steps were tried");
            break;
        }
    }
    assert_eq!(ends, BTreeSet::from(["1.0.0", "2.0.0"]));
}

#[test]
fn a_removal_stopped_at_any_step_leaves_the_pack_or_nothing_of_it() {
    let mut ends = BTreeSet::new();
    for stop_at in 1.. {
        let mut pc = Computer::new();
        pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[]), ("acme.b", "b1", &[])], Some(7)));
        pc.store.stop_at.store(stop_at, Ordering::SeqCst);
        let stopped = catch_unwind(AssertUnwindSafe(|| pc.store.remove("acme.desk", false, &pc.app))).is_err();
        pc.restart();
        match pc.pack("acme.desk") {
            Some(_) => {
                assert_eq!(whole(&pc), "1.0.0");
                ends.insert("there");
            }
            None => {
                assert_eq!((pc.page("acme.a"), pc.page("acme.b")), (None, None));
                ends.insert("gone");
            }
        }
        assert!(!pc.tmp.path().join("packs/.swap").exists());
        if !stopped {
            break;
        }
    }
    assert_eq!(ends, BTreeSet::from(["gone", "there"]));
}

#[test]
fn a_takeover_drops_a_version_still_waiting_and_a_packs_widget_is_approved_only_as_the_pack_has_it() {
    let pc = Computer::new();
    pc.widget_by_hand("acme.a", "by hand", None);
    let lone = pc.tmp.path().join("lone").join("acme.a");
    write_widget(&lone, "acme.a", "newer by hand", &[], None);
    let widgets_dir = pc.tmp.path().join("widgets");
    packages::pending::offer(&widgets_dir, true, |into| packages::install(into, &lone, true)).unwrap();
    let waiting = pc.app.widgets.waiting("acme.a").unwrap();

    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None));
    assert!(pc.app.widgets.waiting("acme.a").is_none());
    assert!(pc.app.widgets.approve("acme.a", &waiting.hash, "").is_err());
    assert_eq!(pc.page("acme.a").as_deref(), Some("a1"));

    std::fs::write(widgets_dir.join("acme.a/index.html"), "edited").unwrap();
    let edited = pc.widget("acme.a").unwrap();
    let err = pc.app.widgets.approve("acme.a", &edited.hash, "").unwrap_err();
    assert!(err.contains("acme.desk"), "{err}");
}

#[test]
fn a_removal_with_the_data_stopped_anywhere_keeps_both_or_neither() {
    let mut ends = BTreeSet::new();
    for stop_at in 1.. {
        let mut pc = Computer::new();
        pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[]), ("acme.b", "b1", &[])], Some(7)));
        pc.saves("acme.a");
        pc.store.stop_at.store(stop_at, Ordering::SeqCst);
        let stopped = catch_unwind(AssertUnwindSafe(|| pc.store.remove("acme.desk", true, &pc.app))).is_err();
        pc.restart();
        let there = pc.pack("acme.desk").is_some();
        assert_eq!(pc.app.has_data("acme.a"), Some(there), "stopped at {stop_at}");
        ends.insert(there);
        if !stopped {
            break;
        }
    }
    assert_eq!(ends, BTreeSet::from([false, true]));
}

#[test]
fn a_reinstall_stopped_anywhere_still_gives_the_maker_its_data_back() {
    for stop_at in 1.. {
        let mut pc = Computer::new();
        let mine = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7));
        pc.install(&mine);
        pc.saves("acme.a");
        pc.store.remove("acme.desk", false, &pc.app).unwrap();
        pc.install(&pc.source("other", "acme.desk", "1.0.0", &[("acme.a", "x", &[])], Some(8)));
        pc.store.remove("acme.desk", true, &pc.app).unwrap();
        let ask = pc.stage(&mine).unwrap();
        pc.store.stop_at.store(stop_at, Ordering::SeqCst);
        let stopped = catch_unwind(AssertUnwindSafe(|| pc.answer(&ask))).is_err();
        pc.restart();
        let aside = format!("acme.a@{}", test_keys::public_key(7));
        // Read before any pack call: the widget may save as soon as AgentMux has started.
        let data = (pc.app.has_data("acme.a"), pc.app.has_data(&aside));
        let installed = pc.pack("acme.desk").is_some();
        assert_eq!(data, (Some(installed), Some(!installed)), "stopped at {stop_at}");
        if !stopped {
            break;
        }
    }
}

#[test]
fn an_earlier_version_whose_files_changed_is_not_brought_back() {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7)));
    pc.install(&pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a2", &[])], Some(7)));
    let previous = pc.tmp.path().join("packs/acme.desk/previous");
    std::fs::remove_file(previous.join(signature::PACK.sig_file)).unwrap();
    std::fs::write(previous.join("widgets/acme.a/index.html"), "not theirs").unwrap();
    assert_eq!(code(pc.store.stage_previous("acme.desk", None, &pc.app)), "changed");
}

#[test]
fn an_unsigned_version_of_a_pack_that_became_signed_is_not_shown_as_signed() {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None));
    pc.install(&pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a2", &[])], Some(7)));
    let back = pc.store.stage_previous("acme.desk", None, &pc.app).unwrap();
    pc.answer(&back).unwrap();
    assert_eq!(pc.widget("acme.a").unwrap().signature.fingerprint, None);
    let pack = pc.pack("acme.desk").unwrap();
    assert_eq!((pack.signature.fingerprint, pack.can_keep_data), (None, Some(true)), "the key still owns what was saved");
}

#[test]
fn a_journal_that_cant_be_read_is_set_aside_and_said_and_packs_go_on() {
    let mut pc = Computer::new();
    let source = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None);
    pc.install(&source);
    assert_eq!(pc.store.notice(), None);
    std::fs::create_dir_all(pc.tmp.path().join("packs/.swap/old")).unwrap();
    std::fs::write(pc.tmp.path().join("packs/.swap/old/kept.txt"), "moved").unwrap();
    std::fs::write(pc.tmp.path().join("packs/.swap/journal.json"), "").unwrap();
    pc.restart();
    assert!(pc.pack("acme.desk").is_some());
    pc.stage(&source).unwrap();
    let notice = pc.store.notice().unwrap();
    assert!(notice.contains(".unfinished-"), "{notice}");
}

const HOLD_LOCK: &str = "AGENTMUX_TEST_HOLD_PACK_LOCK";

#[test]
fn a_change_another_process_is_making_is_left_alone() {
    // As the second process: hold the packs folder's lock until told to let go.
    if let Ok(root) = std::env::var(HOLD_LOCK) {
        let _lock = swap::lock(Path::new(&root)).unwrap();
        println!("holding");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        return;
    }
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], None));
    let ask = pc.stage(&pc.source("desk", "acme.desk", "2.0.0", &[("acme.a", "a2", &[])], None)).unwrap();
    pc.store.stop_at.store(3, Ordering::SeqCst);
    assert!(catch_unwind(AssertUnwindSafe(|| pc.answer(&ask))).is_err());
    let root = pc.tmp.path().join("packs");
    let journal = root.join(".swap/journal.json");
    assert!(journal.exists(), "a change is half made");

    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "backend::pack::store::tests::a_change_another_process_is_making_is_left_alone", "--nocapture"])
        .env(HOLD_LOCK, &root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.by_ref().any(|line| line.unwrap().contains("holding")), "the other process took the lock");

    repair_at_start(&pc.tmp.path().join("widgets"));
    assert!(journal.exists(), "left alone while the other process holds the lock");

    drop(child.stdin.take());
    lines.for_each(drop);
    assert!(child.wait().unwrap().success());
    repair_at_start(&pc.tmp.path().join("widgets"));
    assert!(!journal.exists());
}

#[test]
fn a_removal_stopped_before_the_approvals_went_leaves_none_after_a_start() {
    for stop_at in 1.. {
        let mut pc = Computer::new();
        pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7)));
        pc.store.stop_at.store(stop_at, Ordering::SeqCst);
        let stopped = catch_unwind(AssertUnwindSafe(|| pc.store.remove("acme.desk", false, &pc.app))).is_err();
        pc.restart();
        let installed = pc.pack("acme.desk").is_some();
        assert_eq!(pc.app.widgets.approval("acme.a").is_some(), installed, "stopped at {stop_at}");
        if !stopped {
            break;
        }
    }
}

#[test]
fn an_earlier_version_signed_over_by_another_key_is_not_brought_back() {
    let pc = Computer::new();
    pc.install(&pc.source("v1", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7)));
    pc.install(&pc.source("v2", "acme.desk", "2.0.0", &[("acme.a", "a2", &[])], Some(7)));
    sign_folder(&pc.tmp.path().join("packs/acme.desk/previous"), &[8; 32], RUNNING).unwrap();
    assert_eq!(code(pc.store.stage_previous("acme.desk", None, &pc.app)), "other-maker");
}

#[test]
fn a_widget_only_its_pack_signs_can_be_approved_as_the_list_shows_it() {
    let pc = Computer::new();
    pc.install(&pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7)));
    // As in a second AgentMux on the same folder: installed, not yet approved here.
    pc.app.widgets.forget_approval("acme.a").unwrap();
    let info = pc.widget("acme.a").unwrap();
    let shown = info.signature.fingerprint.unwrap();
    pc.app.widgets.approve("acme.a", &info.hash, &shown).unwrap();
}

#[test]
fn kept_data_is_still_only_its_makers_after_an_upgrade() {
    let mut pc = Computer::new();
    let home = pc.tmp.path().to_path_buf();
    let db = |version: &str| home.join("channels/stable/versions").join(version).join("data/db");
    let (old, new) = (db("0.59.26"), db("0.59.27"));
    std::fs::create_dir_all(&old).unwrap();
    rusqlite::Connection::open(old.join("objects.db")).unwrap().execute_batch("CREATE TABLE t (v TEXT)").unwrap();
    pc.keeps_in(old.parent().unwrap());
    let mine = pc.source("desk", "acme.desk", "1.0.0", &[("acme.a", "a1", &[])], Some(7));
    pc.install(&mine);
    pc.saves("acme.a");
    pc.store.remove("acme.desk", false, &pc.app).unwrap();

    crate::migrations::carry_forward::try_from_previous_version(&new, "0.59.27").unwrap().expect("carried");
    pc.keeps_in(new.parent().unwrap());
    pc.install(&pc.source("other", "acme.desk", "1.0.0", &[("acme.a", "x", &[])], Some(8)));
    assert_eq!(pc.app.has_data("acme.a"), Some(false), "another maker finds nothing of it");
    pc.store.remove("acme.desk", true, &pc.app).unwrap();
    pc.install(&mine);
    assert_eq!(pc.app.has_data("acme.a"), Some(true), "its maker gets it back");
}
