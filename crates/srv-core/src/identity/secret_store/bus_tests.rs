// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How often the Secret Service is asked and how many sessions are opened on it, counted by a stand-in service on a
//! message bus of this test's own. The bus has no service directories, so nothing on it can start a real keyring.
//!
//! It sets the message bus and the secret store for its whole process, so it is run by hand, alone:
//! `cargo nextest run -p agentmux-srv-core --run-ignored only on_a_bus_of_its_own`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const COLLECTION: &str = "/org/freedesktop/secrets/collection/login";

#[derive(Default)]
struct Counts {
    locked: AtomicBool,
    asked: AtomicUsize,
    plain_sessions: AtomicUsize,
    encrypted_sessions: AtomicUsize,
    searches: AtomicUsize,
    failing: AtomicBool,
}

impl Counts {
    /// (times the default collection was asked for, plain sessions, encrypted sessions) since the last call.
    fn take(&self) -> (usize, usize, usize) {
        (self.asked.swap(0, SeqCst), self.plain_sessions.swap(0, SeqCst), self.encrypted_sessions.swap(0, SeqCst))
    }
}

struct FakeService(Arc<Counts>);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl FakeService {
    fn open_session(&self, algorithm: &str, _input: Value<'_>) -> (OwnedValue, OwnedObjectPath) {
        // Any public key does for an encrypted session in which no secret is ever sent.
        let (count, output) = if algorithm == "plain" {
            (&self.0.plain_sessions, Value::from(""))
        } else {
            (&self.0.encrypted_sessions, Value::from(vec![2u8]))
        };
        count.fetch_add(1, SeqCst);
        (output.try_into().expect("a value"), path("/org/freedesktop/secrets/session/s1"))
    }

    fn read_alias(&self, _name: &str) -> OwnedObjectPath {
        self.0.asked.fetch_add(1, SeqCst);
        path(COLLECTION)
    }

    fn search_items(&self, _attributes: HashMap<String, String>) -> zbus::fdo::Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)> {
        self.0.searches.fetch_add(1, SeqCst);
        if self.0.failing.load(SeqCst) {
            return Err(zbus::fdo::Error::Failed("the stand-in can't search".to_string()));
        }
        Ok((Vec::new(), Vec::new()))
    }
}

struct FakeCollection(Arc<Counts>);

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl FakeCollection {
    #[zbus(property)]
    fn locked(&self) -> bool {
        self.0.locked.load(SeqCst)
    }
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).expect("an object path")
}

struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("a folder for the bus");
        let config = dir.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>unix:dir={}</listen><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/>\
                 </policy></busconfig>",
                dir.path().display()
            ),
        )
        .expect("the bus's configuration");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("its output")).read_line(&mut address).expect("its address");
        let address = address.trim().to_string();
        assert!(!address.is_empty(), "the private bus gave no address");
        Bus { daemon, address, _dir: dir }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// The stand-in service on a thread of its own, until it is dropped.
struct Keyring {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Keyring {
    fn start(address: &str, counts: Arc<Counts>) -> Self {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let (ready, is_ready) = std::sync::mpsc::channel();
        let address = address.to_string();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
            runtime.block_on(async move {
                let connection = zbus::connection::Builder::address(address.as_str())
                    .and_then(|b| b.serve_at("/org/freedesktop/secrets", FakeService(counts.clone())))
                    .and_then(|b| b.serve_at(COLLECTION, FakeCollection(counts)))
                    .and_then(|b| b.name("org.freedesktop.secrets"))
                    .expect("the stand-in keyring")
                    .build()
                    .await
                    .expect("the stand-in keyring on the private bus");
                let _ = ready.send(());
                let _ = stopped.await;
                let _ = connection.close().await;
            });
        });
        is_ready.recv().expect("the stand-in keyring started");
        Keyring { stop: Some(stop), thread: Some(thread) }
    }
}

impl Drop for Keyring {
    fn drop(&mut self) {
        let _ = self.stop.take().map(|stop| stop.send(()));
        let _ = self.thread.take().map(std::thread::JoinHandle::join);
    }
}

#[test]
#[ignore = "sets the message bus for its whole process and needs dbus-daemon: run by hand, alone"]
fn on_a_bus_of_its_own_callers_share_a_question_and_reads_share_a_session() {
    let bus = Bus::start();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    std::env::set_var("AGENTMUX_SECRET_STORE", "keychain");
    let counts = Arc::new(Counts::default());
    let keyring = Keyring::start(&bus.address, counts.clone());

    counts.locked.store(true, SeqCst);
    let callers: Vec<_> = (0..8)
        .map(|caller| {
            std::thread::spawn(move || {
                for read in 0..5 {
                    let refused = super::get_optional(&format!("bus-test-{caller}-{read}")).expect_err("read while locked");
                    assert!(refused.contains("locked"), "{refused}");
                }
            })
        })
        .collect();
    callers.into_iter().for_each(|c| c.join().expect("a caller"));
    let locked = counts.take();

    counts.locked.store(false, SeqCst);
    // An unlock is seen within a few seconds.
    std::thread::sleep(Duration::from_millis(2500));
    for read in 0..5 {
        assert_eq!(super::get_optional(&format!("bus-test-open-{read}")).expect("read while open"), None);
    }
    let open = counts.take();

    drop(keyring);
    let _keyring = Keyring::start(&bus.address, counts.clone());
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(super::get_optional("bus-test-after-restart").expect("read after the keyring restarted"), None);
    let restarted = counts.take();

    println!("(asked, plain sessions, encrypted sessions): 40 reads locked {locked:?}, 5 open {open:?}, 1 after a restart {restarted:?}");
    assert!(locked.0 <= 2, "40 reads while locked asked {} times", locked.0);
    assert_eq!((locked.1, locked.2), (0, 0), "sessions opened while locked");
    assert_eq!((open.1, open.2), (0, 1), "sessions for 5 reads");
    assert_eq!((restarted.1, restarted.2), (0, 1), "sessions after the keyring restarted");
}

#[test]
#[ignore = "sets the message bus for its whole process and needs dbus-daemon: run by hand, alone"]
fn on_a_bus_of_its_own_a_sign_in_that_cannot_be_read_is_not_tried_by_every_caller() {
    let bus = Bus::start();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    std::env::set_var("AGENTMUX_SECRET_STORE", "keychain");
    let counts = Arc::new(Counts::default());
    let _keyring = Keyring::start(&bus.address, counts.clone());
    let store = crate::backend::storage::store::Store::open_in_memory().expect("a store");
    store.muxbus_row_for_test();
    counts.failing.store(true, SeqCst);

    assert!(store.muxbus_load().is_err(), "the keyring refuses the search");
    let one_try = counts.searches.swap(0, SeqCst);
    assert!(one_try > 0, "the load reached the keyring");
    for _ in 0..20 {
        assert!(store.muxbus_load().is_err());
    }
    let twenty_loads = counts.searches.swap(0, SeqCst);
    // Once the wait has passed it is tried again.
    std::thread::sleep(Duration::from_millis(1500));
    assert!(store.muxbus_load().is_err());
    let later = counts.searches.load(SeqCst);

    println!("searches: one load {one_try}, the next 20 loads {twenty_loads}, one after the wait {later}");
    assert!(twenty_loads <= one_try, "20 more loads searched {twenty_loads} times");
    assert!(later > 0, "not tried again after the wait");
}
