// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Windows service writes to the Windows Event Log (docs/specs/SPEC_WINDOWS_HEADLESS_AS_A_SERVICE_2026_11_20.md, E):
//! when it starts, when it is asked to stop, when it has stopped and when it ends by itself or does not start. A service has no
//! console, so these entries, with `server.log`, are where a person looks first. They go to the Application log under the
//! source "AgentMux Headless".
//!
//! What each entry says and its number is decided here, as plain data that tests read; only writing it and registering the source
//! need Windows. The source is registered by the administrator step (it writes to the registry) with `EventCreate.exe` as the
//! file of message texts: that program's messages numbered 1 to 1000 are "%1", the entry's own text, so Event Viewer shows what the
//! service wrote and not a note that the description cannot be found.

#![cfg_attr(not(windows), allow(dead_code))]

/// The source name Event Viewer shows.
pub const SOURCE: &str = "AgentMux Headless";

/// How serious an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Information,
    Error,
}

/// Something the service did or met.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// The server answers: the service reports running.
    Started { service: &'a str, version: &'a str },
    /// The service manager asked it to stop (a stop, or the computer shutting down).
    StopRequested { service: &'a str },
    /// The server is gone after a stop that was asked for.
    Stopped { service: &'a str },
    /// The server ended by itself, or a stop did not end it, with this exit code.
    Ended { service: &'a str, code: i32 },
    /// The server ended before it answered once.
    NotStarted { service: &'a str, code: i32 },
}

/// The entry for an event: its level, its number (1 to 1000: the range `EventCreate.exe` has texts for) and its text.
pub fn entry(event: &Event) -> (Level, u32, String) {
    match event {
        Event::Started { service, version } => (Level::Information, 1, format!("{service}: AgentMux Headless {version} is running. Its log is server.log in the service's data folder.")),
        Event::StopRequested { service } => (Level::Information, 2, format!("{service}: Windows asked it to stop; it is closing the server.")),
        Event::Stopped { service } => (Level::Information, 3, format!("{service}: stopped.")),
        Event::Ended { service, code } => (
            Level::Error,
            4,
            format!("{service}: the server ended with code {code}. Windows restarts the service after a minute, twice. `agentmux service status` says how it is; server.log in the service's data folder says why."),
        ),
        Event::NotStarted { service, code } => (
            Level::Error,
            5,
            format!("{service}: the server ended with code {code} before it answered, so the service did not start. server.log in the service's data folder says why (a port that is taken is the usual reason)."),
        ),
    }
}

/// The registry key (under `HKLM`) that names the source's message file.
pub fn source_key() -> String {
    format!("SYSTEM\\CurrentControlSet\\Services\\EventLog\\Application\\{SOURCE}")
}

/// The file of message texts the source names, and the kinds of entry it supports (information, warning, error).
pub const MESSAGE_FILE: &str = "%SystemRoot%\\System32\\EventCreate.exe";
pub const TYPES_SUPPORTED: u32 = 7;

#[cfg(windows)]
pub use imp::{register_source, report, unregister_source};

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::System::EventLog::{DeregisterEventSource, RegisterEventSourceW, ReportEventW, EVENTLOG_ERROR_TYPE, EVENTLOG_INFORMATION_TYPE};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
    };

    use super::{entry, source_key, Event, Level, MESSAGE_FILE, SOURCE, TYPES_SUPPORTED};

    fn wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Write one entry. The Event Log is a courtesy: a failure here is never a reason for the service not to run.
    pub fn report(event: &Event) {
        let (level, id, text) = entry(event);
        let (source, text) = (wide(SOURCE), wide(&text));
        let kind = match level {
            Level::Information => EVENTLOG_INFORMATION_TYPE,
            Level::Error => EVENTLOG_ERROR_TYPE,
        };
        // SAFETY: NUL-terminated strings that outlive the calls; one string is passed, as the count says; the handle is closed.
        unsafe {
            let handle = RegisterEventSourceW(std::ptr::null(), source.as_ptr());
            if handle.is_null() {
                return;
            }
            let strings = [text.as_ptr()];
            ReportEventW(handle, kind, 0, id, std::ptr::null_mut(), 1, 0, strings.as_ptr(), std::ptr::null());
            DeregisterEventSource(handle);
        }
    }

    /// Register the source (an administrator step): Event Viewer then shows the entries' own text.
    pub fn register_source() -> Result<(), String> {
        let (key, file, types) = (wide(&source_key()), wide(MESSAGE_FILE), TYPES_SUPPORTED);
        let (file_name, types_name) = (wide("EventMessageFile"), wide("TypesSupported"));
        // SAFETY: NUL-terminated names and buffers that outlive the calls; the key is closed on every path.
        unsafe {
            let mut hkey: HKEY = std::ptr::null_mut();
            let code = RegCreateKeyExW(HKEY_LOCAL_MACHINE, key.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, std::ptr::null(), &mut hkey, std::ptr::null_mut());
            if code != 0 {
                return Err(format!("cannot register the Event Log source {SOURCE} (Windows error {code})"));
            }
            let set_file = RegSetValueExW(hkey, file_name.as_ptr(), 0, REG_EXPAND_SZ, file.as_ptr().cast(), (file.len() * 2) as u32);
            let set_types = RegSetValueExW(hkey, types_name.as_ptr(), 0, REG_DWORD, (&types as *const u32).cast(), 4);
            RegCloseKey(hkey);
            if set_file != 0 || set_types != 0 {
                return Err(format!("cannot set the Event Log source {SOURCE} (Windows error {})", if set_file != 0 { set_file } else { set_types }));
            }
        }
        Ok(())
    }

    /// Remove the source's key (an administrator step). A key that is not there is not an error.
    pub fn unregister_source() {
        let key = wide(&source_key());
        // SAFETY: a NUL-terminated name that outlives the call.
        unsafe {
            RegDeleteKeyW(HKEY_LOCAL_MACHINE, key.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_has_its_own_number_in_the_range_the_message_file_has_texts_for_and_names_the_service() {
        let events = [
            Event::Started { service: "AgentMuxHeadless", version: "0.60.47" },
            Event::StopRequested { service: "AgentMuxHeadless" },
            Event::Stopped { service: "AgentMuxHeadless" },
            Event::Ended { service: "AgentMuxHeadless", code: 7 },
            Event::NotStarted { service: "AgentMuxHeadless", code: 1 },
        ];
        let entries: Vec<_> = events.iter().map(entry).collect();
        let mut ids: Vec<u32> = entries.iter().map(|e| e.1).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), events.len(), "one number for one kind of entry");
        for (_, id, text) in &entries {
            assert!((1..=1000).contains(id), "EventCreate.exe has texts for 1 to 1000 only: {id}");
            assert!(text.starts_with("AgentMuxHeadless: "), "{text}");
        }
    }

    #[test]
    fn a_start_a_stop_are_information_and_an_ending_by_itself_or_a_refusal_to_start_is_an_error_that_says_where_to_look() {
        assert_eq!(entry(&Event::Started { service: "S", version: "1.2.3" }).0, Level::Information);
        assert!(entry(&Event::Started { service: "S", version: "1.2.3" }).2.contains("1.2.3"));
        assert_eq!(entry(&Event::StopRequested { service: "S" }).0, Level::Information);
        assert_eq!(entry(&Event::Stopped { service: "S" }).0, Level::Information);
        let ended = entry(&Event::Ended { service: "S", code: 7 });
        assert_eq!(ended.0, Level::Error);
        assert!(ended.2.contains("code 7") && ended.2.contains("server.log"), "{}", ended.2);
        let refused = entry(&Event::NotStarted { service: "S", code: 1 });
        assert_eq!(refused.0, Level::Error);
        assert!(refused.2.contains("before it answered") && refused.2.contains("server.log"), "{}", refused.2);
    }

    #[test]
    fn the_source_is_registered_under_the_application_log_with_a_message_file_that_prints_the_entry_text() {
        assert_eq!(source_key(), "SYSTEM\\CurrentControlSet\\Services\\EventLog\\Application\\AgentMux Headless");
        assert!(MESSAGE_FILE.to_ascii_lowercase().ends_with("\\system32\\eventcreate.exe"));
        assert_eq!(TYPES_SUPPORTED, 7, "information (4) + warning (2) + error (1)");
    }
}
