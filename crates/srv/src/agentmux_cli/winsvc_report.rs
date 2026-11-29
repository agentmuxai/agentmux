// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a person's own terminal can learn about an installed Windows service without being an administrator: the version in its
//! program folder, and the facts `doctor` judges (docs/specs/SPEC_WINDOWS_HEADLESS_AS_A_SERVICE_2026_11_20.md, E). Both read what
//! Windows and the program folder (readable by everyone, writable by administrators) say; neither touches the service.

use std::time::SystemTime;

use windows_service::service::ServiceAccess;

use super::doctor::WindowsService;
use super::winsvc_plan as plan;
use super::winsvc_win::{self as win, Known};
use super::winservice;

/// The program folder's layout for `channel`, as Windows says where the system's folders are (the version in it is not known).
fn layout_of(channel: &str) -> Option<plan::Layout> {
    Some(plan::layout(&win::known_folder(Known::ProgramFiles).ok()?, &win::known_folder(Known::ProgramData).ok()?, channel, "0"))
}

/// The version the service's `current` link leads to: the name of the version folder it points at.
pub fn installed_version(channel: &str) -> Option<String> {
    let layout = layout_of(channel)?;
    let version = std::fs::canonicalize(&layout.current).ok()?.file_name()?.to_string_lossy().into_owned();
    plan::version_is_valid(&version).then_some(version)
}

/// When the server last started, as the local date and time: it writes a new key file at every start, and a person may read it.
fn last_start(channel: &str, version: &str) -> Option<String> {
    let layout = layout_of(channel)?;
    let written = std::fs::metadata(plan::key_file(&layout.data_root, channel, version)).ok()?.modified().ok()?;
    Some(local_time(written))
}

fn local_time(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(at).format("%Y-%m-%d %H:%M").to_string()
}

/// The installed service of `channel` as `doctor` judges it; `None` when there is none.
pub fn doctor_facts(channel: &str) -> Option<WindowsService> {
    let name = winservice::service_name(channel);
    let service = win::open(&name, ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG).ok()?;
    let (status, config) = (service.query_status().ok()?, service.query_config().ok()?);
    let version = installed_version(channel);
    Some(WindowsService {
        state: win::state_word(status.current_state).to_string(),
        account: config.account_name.map(|a| a.to_string_lossy().into_owned()).unwrap_or_default(),
        expected_account: winservice::virtual_account(channel),
        program: config.executable_path.to_string_lossy().into_owned(),
        last_start: version.as_deref().and_then(|v| last_start(channel, v)),
        version,
        name,
    })
}
