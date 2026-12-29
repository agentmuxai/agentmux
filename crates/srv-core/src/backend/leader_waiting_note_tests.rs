// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The note to a lead, from the delivery of the message to the lead's own process: the live environment, the global handler and a
//! real persistent controller. The note goes out on a thread of its own ([`arrived`]), and telling an agent that is between turns
//! starts one, which spawns tasks on srv's runtime.
//!
//! Each test runs in a program of its own: the store and the handler are the process's.

use std::time::{Duration, Instant};

use super::*;
use crate::backend::blockcontroller::persistent::PersistentSubprocessController;
use crate::backend::blockcontroller::{deliver_agent_message_from, register_controller, AgentDelivery, BlockControllerRuntimeStatus};
use crate::backend::mps::{Broker, EVENT_CONTROLLER_STATUS};
use crate::backend::obj::{Block, Tab};
use crate::backend::reactive::{get_global_handler, SenderDelivery};
use crate::backend::storage::filestore::FileStore;
use crate::test_support::ran_in_own_process;

pub(super) const LEAD_BLOCK: &str = "block-agenty";
const NOTE: &str = "[AgentMux] A message from drone to Beeb is waiting for you (id m-1,";

/// AgentY, who reads for Beeb, in an open pane with a running process that is between turns.
pub(super) struct IdleLead {
    controller: Arc<PersistentSubprocessController>,
    stdin: tokio::sync::mpsc::Receiver<String>,
    broker: Arc<Broker>,
    transcript: Arc<FileStore>,
}

fn pane_of(store: &Store, agent: &str, block: &str) {
    let mut pane = Block { oid: block.to_string(), ..Default::default() };
    pane.meta.insert("agentId".to_string(), serde_json::json!(agent));
    store.insert(&mut pane).unwrap();
}

impl IdleLead {
    /// Called inside the runtime, as srv's start does.
    pub(super) fn open() -> IdleLead {
        let store = Arc::new(Store::open_in_memory().unwrap());
        for (id, name, slug, block) in [("uid-beeb", "Beeb", "beeb", "block-beeb"), ("uid-agenty", "AgentY", "agenty", LEAD_BLOCK)] {
            let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1, "");
            def.slug = slug.to_string();
            store.agent_def_insert(&mut def).unwrap();
            pane_of(&store, id, block);
        }
        store.insert(&mut Tab { oid: "tab-1".into(), blockids: vec!["block-beeb".into(), LEAD_BLOCK.into()], ..Default::default() }).unwrap();
        install(store);

        let (broker, transcript) = (Arc::new(Broker::new()), Arc::new(FileStore::open_in_memory().unwrap()));
        let controller =
            Arc::new(PersistentSubprocessController::new("tab-1".into(), LEAD_BLOCK.into(), Some(broker.clone()), None, None, Some(transcript.clone())));
        controller.set_self_ref();
        let stdin = controller.take_stdin_for_test();
        register_controller(LEAD_BLOCK, controller.clone());
        let handler = get_global_handler();
        handler.register_agent("agenty", LEAD_BLOCK, None).unwrap();
        // As `bootstrap::background` wires it.
        handler.set_message_sender(Arc::new(|block: &str, text: &str, inline: &[serde_json::Value], from: &crate::backend::message_origin::MessageOrigin, expires: Option<i64>| {
            deliver_agent_message_from(block, text, None, from.clone(), inline, expires).map(|how| match how {
                AgentDelivery::Structured => SenderDelivery::Delivered,
                AgentDelivery::StructuredDeferred => SenderDelivery::Deferred,
                AgentDelivery::Pty => SenderDelivery::Pty,
            })
        }));
        IdleLead { controller, stdin, broker, transcript }
    }

    /// What the lead's process read next, if anything within `wait`.
    pub(super) fn reads(&mut self, wait: Duration) -> Option<String> {
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if let Ok(line) = self.stdin.try_recv() {
                return Some(line);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    /// How often the pane's own record holds the note.
    fn recorded(&self) -> usize {
        let kept = self.transcript.read_file(LEAD_BLOCK, "output").unwrap().unwrap_or_default();
        String::from_utf8_lossy(&kept).lines().filter(|line| line.contains(NOTE)).count()
    }

    fn shown_as_working(&self) -> bool {
        self.broker.read_event_history(EVENT_CONTROLLER_STATUS, &format!("block:{LEAD_BLOCK}"), 1).iter().any(|event| {
            serde_json::from_value::<BlockControllerRuntimeStatus>(event.data.clone().unwrap()).unwrap().turn_active
        })
    }
}

/// How many notes the audit log holds as delivered to the lead.
fn audited() -> usize {
    get_global_handler().get_audit_log(20).iter().filter(|e| e.success && e.outcome.as_deref() == Some("system_note")).count()
}

pub(super) fn within_five_seconds(is: impl Fn() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if is() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    is()
}

pub(super) fn a_message_for_beeb() -> Arrival {
    Arrival {
        block_id: "block-beeb".into(),
        sender: "drone".into(),
        trust: "self-declared".into(),
        msg_id: "m-1".into(),
        action: String::new(),
        asks_credential: false,
        origin: String::new(),
        digest: String::new(),
        failed: Default::default(),
    }
}

pub(super) fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap()
}

#[test]
fn a_lead_between_turns_gets_the_note_once_and_its_pane_shows_it() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let mut lead = IdleLead::open();
    arrived(a_message_for_beeb(), None);

    let line = lead.reads(Duration::from_secs(5)).expect("the lead's process gets the note");
    assert!(line.contains(NOTE), "{line}");
    assert!(within_five_seconds(|| audited() == 1), "the note is audited as delivered");
    assert_eq!(lead.recorded(), 1, "the lead's pane shows the note");
    assert!(lead.shown_as_working(), "the note started a turn, and the pane says so");
    assert_eq!(get_global_handler().recovered_lock_count(), 0, "nothing panicked under the handler's lock");
    assert_eq!(lead.reads(Duration::from_millis(300)), None, "once");
}

#[test]
fn a_lead_whose_process_is_starting_gets_the_note_once_it_runs() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let _srv = runtime.enter();
    let mut lead = IdleLead::open();
    lead.controller.starting_for_test(true);
    arrived(a_message_for_beeb(), None);
    assert!(within_five_seconds(|| audited() == 1), "the note is taken");
    assert_eq!(lead.reads(Duration::from_millis(100)), None, "a process that is starting reads nothing yet");

    lead.controller.starting_for_test(false);
    let line = lead.reads(Duration::from_secs(5)).expect("the queued note goes out once the process runs");
    assert!(line.contains(NOTE), "{line}");
    assert!(within_five_seconds(|| lead.recorded() == 1), "the lead's pane shows the note");
    assert_eq!(lead.reads(Duration::from_millis(700)), None, "once");
}

#[test]
fn a_message_delivered_outside_the_runtime_reaches_the_lead_as_well() {
    if ran_in_own_process() {
        return;
    }
    let runtime = runtime();
    let mut lead = {
        let _srv = runtime.enter();
        IdleLead::open()
    };
    assert!(tokio::runtime::Handle::try_current().is_err());
    arrived(a_message_for_beeb(), None);
    let line = lead.reads(Duration::from_secs(5)).expect("the lead's process gets the note");
    assert!(line.contains(NOTE), "{line}");
    assert!(within_five_seconds(|| lead.recorded() == 1), "the lead's pane shows the note");
    assert_eq!(get_global_handler().recovered_lock_count(), 0);
}
