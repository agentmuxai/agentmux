// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The service's entry: reports to the service manager, checks the key folder, and serves the pipe until told to stop.

use crate::handler::Handler;
use crate::machine::{data_dir, folder_is_locked_down, ServiceDpapi};
use crate::pipe;
use crate::store::FileStore;
use agentmux_common::keysvc::policy::Rules;
use agentmux_common::keysvc::version::Version;
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{
    self, ServiceControlHandlerResult, ServiceStatusHandle,
};
use windows_service::{define_windows_service, service_dispatcher};

pub const NAME: &str = "AgentMuxKeyService";

/// The publisher and product the service gives a key to, compiled in so a file on disk cannot change them.
const PUBLISHER: &str = "AgentMux Corp";
const PRODUCT: &str = "AgentMux";

define_windows_service!(ffi_service_main, service_main);

/// Hands the thread to the service manager; returns when the service has stopped.
pub fn run() -> Result<(), windows_service::Error> {
    service_dispatcher::start(NAME, ffi_service_main)
}

fn service_main(_arguments: Vec<OsString>) {
    // A failure has no one to tell here: the service manager shows the stop, and the event log line comes with the
    // log slice.
    let _ = run_service();
}

fn status(state: ServiceState, exit: u32) -> ServiceStatus {
    let running = state == ServiceState::Running;
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code: ServiceExitCode::Win32(exit),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }
}

/// Connects to the pipe until the loop that waits on it has seen the stop: one connection can miss it by arriving
/// between the loop's check and its next instance.
fn wake_until_exited(exited: &AtomicBool) {
    for _ in 0..100 {
        if exited.load(Ordering::SeqCst) {
            return;
        }
        pipe::wake();
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn run_service() -> Result<(), windows_service::Error> {
    let stop = Arc::new(AtomicBool::new(false));
    let exited = Arc::new(AtomicBool::new(false));
    let on_control = {
        let (stop, exited) = (stop.clone(), exited.clone());
        move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                stop.store(true, Ordering::SeqCst);
                let exited = exited.clone();
                std::thread::spawn(move || wake_until_exited(&exited));
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };
    let handle: ServiceStatusHandle = service_control_handler::register(NAME, on_control)?;
    let Some(dir) = data_dir().filter(|d| folder_is_locked_down(d)) else {
        // The install makes the folder and locks it; a service that finds anything else does not run.
        return handle.set_service_status(status(ServiceState::Stopped, 1));
    };
    handle.set_service_status(status(ServiceState::Running, 0))?;
    let version = Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version([0, 0, 0, 0]));
    let handler = Arc::new(Handler::new(
        ServiceDpapi,
        FileStore::new(dir),
        version,
        Version([0, 0, 0, 0]),
    ));
    let rules = Arc::new(Rules {
        publisher: PUBLISHER.into(),
        product: PRODUCT.into(),
        floor: Version([0, 0, 0, 0]),
    });
    let served = pipe::serve(handler, rules, stop);
    exited.store(true, Ordering::SeqCst);
    handle.set_service_status(status(ServiceState::Stopped, u32::from(served.is_err())))
}
