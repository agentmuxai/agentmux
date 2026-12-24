// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows: AgentMux must not run with Redirection Guard.
//!
//! Redirection Guard is a Windows process mitigation that refuses to follow a junction made by a user without
//! administrator rights. An installer switches it on for itself, a program it starts inherits it, and every program
//! that one starts inherits it in turn; a process cannot switch it off. An AgentMux started that way hands it to every
//! agent, where a junction then fails ("Permission denied", node's `UNKNOWN`), and to the next version it installs.
//!
//! So a launcher that finds itself guarded starts itself once more with the desktop shell as the new process's parent,
//! which is what decides what is inherited, with the same command line, environment and working folder, and leaves.
//! The new one is created suspended and checked before it runs. A launcher that cannot do this carries on as it is
//! and says why in its log. It does not try when:
//! - it runs as administrator (a process started under the shell would not);
//! - it is the Store package (a process started this way would not carry the package's identity);
//! - it is a debug build (a developer's `task dev` waits on the process it started);
//! - it was asked for `--diag`, which prints and leaves.
//!
//! The verbs that are waited on (the uninstaller's, the firewall helper, `--version`) have returned before this runs.

/// Set in the environment of the copy this starts: it never starts another.
const MARK_ENV: &str = "AGENTMUX_UNGUARDED_RELAUNCH";

/// What to do about the guard.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Not guarded: nothing to do.
    Nothing,
    /// Start an unguarded copy and leave.
    Relaunch,
    /// Guarded, and left so for the reason given.
    CarryOn(&'static str),
}

/// `args` are the launcher's own, the program first. `packaged`: this is the Store package.
fn decide(guarded: bool, marked: bool, args: &[String], release: bool, packaged: bool) -> Step {
    if !guarded {
        return Step::Nothing;
    }
    if marked {
        return Step::CarryOn("it was already started again once for this");
    }
    if !release {
        return Step::CarryOn("a debug build is not started again");
    }
    if packaged {
        return Step::CarryOn("it is the Store package, whose identity a copy started this way would not have");
    }
    if args.get(1).map(String::as_str) == Some("--diag") {
        return Step::CarryOn("--diag prints here and leaves");
    }
    Step::Relaunch
}

/// An environment block for `CreateProcessW` with `CREATE_UNICODE_ENVIRONMENT`: each `name=value` ended by a zero,
/// and one more at the end, sorted by name without regard to case as `CreateProcessW` documents it.
#[cfg(windows)]
fn environment_block(vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut vars: Vec<_> = vars.collect();
    vars.sort_by_cached_key(|(name, _)| name.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (name, value) in vars {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// Run before any thread or child exists. `true`: an unguarded copy of this launcher has started and this one is to
/// leave without doing anything else.
#[cfg(windows)]
pub(crate) fn relaunch_if_guarded(args: &[String]) -> bool {
    let marked = std::env::var_os(MARK_ENV).is_some();
    // Never passed on: an agent's own AgentMux must be free to do this for itself.
    std::env::remove_var(MARK_ENV);
    match decide(win::own_guarded(), marked, args, !cfg!(debug_assertions), crate::autostart::packaged::is_packaged()) {
        Step::Nothing => false,
        Step::CarryOn(why) => {
            crate::log(&format!("redirection guard is on for this launcher, so junctions will fail for its agents: {why}"));
            false
        }
        Step::Relaunch => match win::relaunch_under_shell() {
            Ok(pid) => {
                crate::log(&format!("redirection guard was on: started again as pid {pid} without it, and leaving"));
                true
            }
            Err(why) => {
                crate::log(&format!("redirection guard is on for this launcher, so junctions will fail for its agents: {why}"));
                false
            }
        },
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Environment::GetCommandLineW;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetProcessMitigationPolicy, InitializeProcThreadAttributeList,
        OpenProcess, OpenProcessToken, ResumeThread, TerminateProcess, UpdateProcThreadAttribute, CREATE_SUSPENDED,
        CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION,
        PROCESS_QUERY_INFORMATION, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, STARTUPINFOEXW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetShellWindow, GetWindowThreadProcessId};

    /// `PROCESS_MITIGATION_POLICY::ProcessRedirectionTrustPolicy`; bit 0 of its flags is "enforced".
    const REDIRECTION_TRUST: i32 = 16;

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    /// Whether `process` has the guard enforced; `None` when Windows does not say (a build of it with no such policy).
    fn guarded(process: HANDLE) -> Option<bool> {
        let mut flags: u32 = 0;
        let ok = unsafe { GetProcessMitigationPolicy(process, REDIRECTION_TRUST, (&mut flags as *mut u32).cast::<c_void>(), std::mem::size_of::<u32>()) };
        (ok != 0).then_some(flags & 1 != 0)
    }

    pub(super) fn own_guarded() -> bool {
        guarded(unsafe { GetCurrentProcess() }) == Some(true)
    }

    fn token_of(process: HANDLE) -> Result<Handle, String> {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(format!("a process token could not be read: {}", std::io::Error::last_os_error()));
        }
        Ok(Handle(token))
    }

    fn elevated(token: &Handle) -> Result<bool, String> {
        let mut out = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        if unsafe { GetTokenInformation(token.0, TokenElevation, (&mut out as *mut TOKEN_ELEVATION).cast::<c_void>(), size, &mut len) } == 0 {
            return Err(format!("elevation could not be read: {}", std::io::Error::last_os_error()));
        }
        Ok(out.TokenIsElevated != 0)
    }

    /// The `TOKEN_USER` of `token`, in a buffer aligned for it; its SID points into the same buffer.
    fn user_of(token: &Handle) -> Result<Vec<u64>, String> {
        let mut len = 0u32;
        unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast::<c_void>(), len, &mut len) } == 0 {
            return Err(format!("a process's user could not be read: {}", std::io::Error::last_os_error()));
        }
        Ok(buf)
    }

    fn same_user(a: &Handle, b: &Handle) -> Result<bool, String> {
        let (a, b) = (user_of(a)?, user_of(b)?);
        Ok(unsafe { EqualSid((*a.as_ptr().cast::<TOKEN_USER>()).User.Sid, (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid) } != 0)
    }

    /// The desktop shell of this session, opened so that it can be named as a new process's parent. Only a shell that
    /// is this user's, not elevated and not guarded itself will do.
    fn shell() -> Result<Handle, String> {
        let own = token_of(unsafe { GetCurrentProcess() })?;
        if elevated(&own)? {
            return Err("it runs as administrator, and a copy started by the desktop shell would not".to_string());
        }
        let mut pid = 0u32;
        let window = unsafe { GetShellWindow() };
        if window.is_null() || unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0 || pid == 0 {
            return Err("there is no desktop shell in this session".to_string());
        }
        let shell = Handle(unsafe { OpenProcess(PROCESS_CREATE_PROCESS | PROCESS_QUERY_INFORMATION, 0, pid) });
        if shell.0.is_null() {
            return Err(format!("the desktop shell could not be opened: {}", std::io::Error::last_os_error()));
        }
        let token = token_of(shell.0)?;
        if elevated(&token)? || !same_user(&own, &token)? {
            return Err("the desktop shell runs as another user or as administrator".to_string());
        }
        match guarded(shell.0) {
            Some(false) => {}
            Some(true) => return Err("the desktop shell is guarded too".to_string()),
            None => return Err(format!("the desktop shell's guard setting could not be read: {}", std::io::Error::last_os_error())),
        }
        Ok(shell)
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }

    /// Start this program again as a child of the desktop shell, with this process's command line, environment (and
    /// the mark) and working folder. It runs only when it is seen to be unguarded. Returns its process id.
    pub(super) fn relaunch_under_shell() -> Result<u32, String> {
        let shell = shell()?;
        let exe = std::env::current_exe().map_err(|e| format!("its own path could not be read: {e}"))?;
        let exe = wide(exe.as_os_str());
        let mut command_line: Vec<u16> = unsafe {
            let start = GetCommandLineW();
            let mut len = 0;
            while *start.add(len) != 0 {
                len += 1;
            }
            std::slice::from_raw_parts(start, len).iter().copied().chain([0]).collect()
        };
        let environment = super::environment_block(std::env::vars_os().chain([(super::MARK_ENV.into(), "1".into())]));
        let folder = std::env::current_dir().ok().map(|d| wide(d.as_os_str()));

        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
        let mut list = vec![0usize; size.div_ceil(std::mem::size_of::<usize>()).max(1)];
        let attributes = list.as_mut_ptr().cast::<c_void>();
        if unsafe { InitializeProcThreadAttributeList(attributes, 1, 0, &mut size) } == 0 {
            return Err(format!("the process attributes could not be made: {}", std::io::Error::last_os_error()));
        }
        // Read by CreateProcessW through the list, so it outlives the call.
        let parent: HANDLE = shell.0;
        let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let created = unsafe {
            let set = UpdateProcThreadAttribute(
                attributes,
                0,
                PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                (&parent as *const HANDLE).cast::<c_void>(),
                std::mem::size_of::<HANDLE>(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = attributes;
            let ok = set != 0
                && CreateProcessW(
                    exe.as_ptr(),
                    command_line.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                    environment.as_ptr().cast::<c_void>(),
                    folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
                    &startup.StartupInfo,
                    &mut info,
                ) != 0;
            let error = std::io::Error::last_os_error();
            DeleteProcThreadAttributeList(attributes);
            if ok { Ok(()) } else { Err(format!("it could not be started again: {error}")) }
        };
        created?;
        let (process, thread) = (Handle(info.hProcess), Handle(info.hThread));
        if guarded(process.0) != Some(false) {
            unsafe { TerminateProcess(process.0, 1) };
            return Err("the copy started under the desktop shell was guarded too".to_string());
        }
        // This process was what the person started, so it may hand on the right to come to the front.
        unsafe { AllowSetForegroundWindow(info.dwProcessId) };
        if unsafe { ResumeThread(thread.0) } == u32::MAX {
            let error = std::io::Error::last_os_error();
            unsafe { TerminateProcess(process.0, 1) };
            return Err(format!("the copy could not be let run: {error}"));
        }
        Ok(info.dwProcessId)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("agentmux.exe").chain(rest.iter().copied()).map(str::to_string).collect()
    }

    #[test]
    fn only_a_guarded_release_launcher_is_started_again_and_only_once() {
        assert_eq!(decide(false, false, &args(&[]), true, false), Step::Nothing);
        assert_eq!(decide(false, true, &args(&[]), true, false), Step::Nothing, "the copy itself, unguarded");
        assert_eq!(decide(false, false, &args(&[]), true, true), Step::Nothing);
        assert_eq!(decide(true, false, &args(&[]), true, false), Step::Relaunch);
        assert_eq!(decide(true, false, &args(&["--background"]), true, false), Step::Relaunch);
        assert!(matches!(decide(true, true, &args(&[]), true, false), Step::CarryOn(_)), "no loop");
        assert!(matches!(decide(true, false, &args(&[]), false, false), Step::CarryOn(_)), "task dev waits on its process");
        assert!(matches!(decide(true, false, &args(&[]), true, true), Step::CarryOn(_)), "the Store package keeps its identity");
        assert!(matches!(decide(true, false, &args(&["--diag", "sagas"]), true, false), Step::CarryOn(_)));
    }

    #[cfg(windows)]
    #[test]
    fn the_environment_block_is_each_pair_ended_by_a_zero_and_one_more_sorted_by_name() {
        let block = environment_block([("b C".into(), "x=y".into()), ("A".into(), "1".into())].into_iter());
        assert_eq!(String::from_utf16(&block).unwrap(), "A=1\0b C=x=y\0\0");
        assert_eq!(environment_block(std::iter::empty()), [0]);
    }
}
