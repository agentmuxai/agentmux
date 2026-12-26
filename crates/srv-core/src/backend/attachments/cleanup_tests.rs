// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use super::*;
use crate::backend::mps::Broker;
use crate::backend::wconfig::ConfigState;

const DAY: u64 = 24 * 60 * 60;

struct Files {
    dir: tempfile::TempDir,
    svc: Service,
}

impl Files {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let svc = Service::new(Store::new(dir.path().join("attachments")), Arc::new(Broker::new()), Arc::new(ConfigState::new()));
        Self { dir, svc }
    }

    /// A text file as a message sends it: the original, what is derived from it, the mark, and the agent's copy.
    fn send(&self, name: &str, text: &str) -> (String, PathBuf) {
        let store = self.svc.store();
        let src = self.dir.path().join(name);
        std::fs::write(&src, text).unwrap();
        let (tmp, id, _) = store.copy_in(&src, |_| true).unwrap();
        store.commit_named(&tmp, &id, name, 2000).unwrap();
        store.mark_sent(&id);
        let copy = store.named_link(&id, name).unwrap();
        (id, copy)
    }

    fn age(&self, id: &str, days: u64) {
        let then = SystemTime::now() - Duration::from_secs(days * DAY);
        for p in walk_files(self.svc.store().root()).unwrap() {
            if p.to_string_lossy().contains(id) {
                std::fs::File::options().write(true).open(&p).unwrap().set_modified(then).unwrap();
            }
        }
    }

    fn of(&self, id: &str) -> usize {
        walk_files(self.svc.store().root()).unwrap().iter().filter(|p| p.to_string_lossy().contains(id)).count()
    }

    fn measure(&self, named: &[&String]) -> Plan {
        measure(self.svc.store(), Some(&named.iter().map(|id| id.to_string()).collect()), SystemTime::now())
    }

    fn has_original(&self, id: &str) -> bool {
        self.svc.store().has_blob(id)
    }
}

/// The files of a conversation that is gone are counted, and the clean-up removes them, all of each. A file that a
/// conversation still names keeps its original whatever its age.
#[test]
fn files_nothing_names_are_counted_and_removed_and_named_ones_keep_their_original() {
    let f = Files::new();
    let (gone, _) = f.send("gone.txt", "from a conversation that is gone");
    let (kept, _) = f.send("kept.txt", "from a conversation that is still there");
    f.age(&gone, 8);
    f.age(&kept, 8);
    let plan = f.measure(&[&kept]);
    assert_eq!((plan.usage.kept.files, plan.usage.gone.files, plan.usage.copies.files), (1, 1, 0));
    assert!(plan.usage.gone.bytes >= 2 * 32, "the original and its second copy: {:?}", plan.usage);
    let removed = f.svc.remove_sent_files(&f.measure(&[&kept]), &plan);
    assert_eq!(removed, Removed { files: 1, bytes: plan.usage.gone.bytes, left: 0 });
    assert_eq!(f.of(&gone), 0, "nothing of it stays, nor its folder");
    assert!(!f.svc.store().root().join("named").join(&gone).exists());
    assert!(f.has_original(&kept) && f.of(&kept) > 2);
}

/// A file used in the last week may be in a draft or on its way: it stays, and so does everything when what is still
/// named is not known.
#[test]
fn a_file_used_this_week_stays_and_so_does_everything_when_the_history_cannot_be_read() {
    let f = Files::new();
    let (id, _) = f.send("a.txt", "used six days ago");
    f.age(&id, 6);
    assert_eq!(f.measure(&[]).usage.gone, SentFilesPart::default());
    f.age(&id, 20);
    assert_eq!(f.measure(&[]).usage.gone.files, 1);
    let unknown = measure(f.svc.store(), None, SystemTime::now());
    assert_eq!((unknown.usage.gone.files, unknown.usage.kept.files), (0, 1));
}

/// The agent's second copy goes when it is a month old, unchanged and its original is there. A copy the agent changed
/// always stays, also when the conversation is gone.
#[test]
fn an_old_second_copy_goes_and_one_the_agent_changed_never_does() {
    let f = Files::new();
    let (plain, plain_copy) = f.send("plain.txt", "as it was sent");
    let (young, young_copy) = f.send("young.txt", "sent three weeks ago");
    let (edited, edited_copy) = f.send("edited.txt", "before the agent's work");
    let (lost, lost_copy) = f.send("lost.txt", "its original is missing");
    std::fs::write(&edited_copy, "after the agent's work!").unwrap();
    std::fs::remove_file(f.svc.store().find_blob(&lost).unwrap().0).unwrap();
    for id in [&plain, &edited, &lost] {
        f.age(id, 31);
    }
    f.age(&young, 21);
    let all = [&plain, &young, &edited, &lost];
    let plan = f.measure(&all);
    assert_eq!((plan.usage.copies.files, plan.usage.gone.files), (1, 0));
    assert_eq!(f.svc.remove_sent_files(&f.measure(&all), &plan).files, 1);
    assert!(!plain_copy.exists() && f.has_original(&plain));
    assert!(young_copy.exists() && edited_copy.exists() && lost_copy.exists());

    // Now nothing names the one the agent changed: the original goes, its work stays, and is not offered again.
    let plan = f.measure(&[&plain, &young, &lost]);
    assert_eq!(f.svc.remove_sent_files(&plan.clone(), &plan).files, 1);
    assert!(!f.has_original(&edited) && edited_copy.exists());
    assert_eq!(f.measure(&[&plain, &young, &lost]).usage.gone.files, 0);
}

/// Only what the person was shown goes, and only while it is still as they were shown it.
#[test]
fn a_removal_takes_no_more_than_was_shown_and_nothing_that_was_used_since() {
    let f = Files::new();
    let (shown, _) = f.send("shown.txt", "one");
    let (used, _) = f.send("used.txt", "two");
    let (copied, copy) = f.send("copied.txt", "three");
    for id in [&shown, &used] {
        f.age(id, 40);
    }
    f.age(&copied, 40);
    let plan = f.measure(&[&copied]);
    assert_eq!((plan.usage.gone.files, plan.usage.copies.files), (2, 1));
    let (later, _) = f.send("later.txt", "four");
    f.age(&later, 40);
    let now = f.measure(&[&copied]);
    // Between the second look and the removal.
    f.svc.store().mark_sent(&used);
    f.svc.store().touch(&copied, &super::super::store::fingerprint(2000));
    let removed = f.svc.remove_sent_files(&now, &plan);
    assert_eq!((removed.files, removed.left), (1, 2));
    assert!(!f.has_original(&shown) && f.has_original(&used) && f.has_original(&later) && copy.exists());
}
