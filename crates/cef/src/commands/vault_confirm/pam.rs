// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The system's own check of the person's login password, through PAM
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §4.3).
//
// `libpam.so.0` is opened when first needed, not linked, so a system without PAM loses only this way. One handle per
// attempt, on the calling thread. The password is held in a zeroed buffer for the call and goes nowhere else: not to srv,
// a log or an error text. The system's own lines (a fingerprint prompt, a lockout notice) go to `on_line` as they arrive.

use std::path::Path;

use super::password::choose_service;

/// What the system said about a password.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Right,
    Wrong,
    /// The system itself reports the account locked or the tries used up.
    Locked,
    /// PAM could not give an answer (not installed, not configured, a stack that fails): not the person's mistake.
    Unavailable(String),
}

/// Which PAM service would be asked, or why this way is not available here.
pub fn availability() -> Result<&'static str, String> {
    let service = choose_service(Path::new("/etc/pam.d/agentmux").is_file(), Path::new("/etc/pam.d/login").is_file())
        .ok_or_else(|| "this system has neither /etc/pam.d/agentmux nor /etc/pam.d/login".to_string())?;
    imp::check_library()?;
    Ok(service)
}

/// The name of the account AgentMux runs as.
pub fn current_user() -> Option<String> {
    imp::current_user()
}

/// Asks the system whether `password` is `user`'s, through `service`. Blocks until PAM answers (a failed check waits about
/// two seconds by design, a fingerprint reader up to its own timeout), so call it from a thread that may block.
pub fn authenticate(service: &str, user: &str, password: &str, on_line: &(dyn Fn(&str) + Sync)) -> Verdict {
    imp::authenticate(service, user, password, on_line)
}

/// Whether a system line says the account is locked.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn says_locked(line: &str) -> bool {
    line.to_lowercase().contains("lock")
}

#[cfg(target_os = "linux")]
mod imp {
    use std::cell::RefCell;
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::sync::OnceLock;

    use zeroize::Zeroizing;

    use super::{says_locked, Verdict};

    const PAM_SUCCESS: c_int = 0;
    const PAM_BUF_ERR: c_int = 5;
    const PAM_AUTH_ERR: c_int = 7;
    const PAM_MAXTRIES: c_int = 11;
    const PAM_CONV_ERR: c_int = 19;
    const PAM_DISALLOW_NULL_AUTHTOK: c_int = 1;
    const PAM_PROMPT_ECHO_OFF: c_int = 1;
    const PAM_PROMPT_ECHO_ON: c_int = 2;
    const PAM_ERROR_MSG: c_int = 3;
    const PAM_TEXT_INFO: c_int = 4;
    /// The most messages PAM sends in one call is a handful; more than this is not PAM.
    const MOST_MESSAGES: c_int = 32;
    /// A system line is shown whole up to this length.
    const MOST_LINE: usize = 240;

    #[repr(C)]
    struct PamMessage {
        msg_style: c_int,
        msg: *const c_char,
    }

    #[repr(C)]
    struct PamResponse {
        resp: *mut c_char,
        resp_retcode: c_int,
    }

    type ConvFn = extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

    #[repr(C)]
    struct PamConv {
        conv: ConvFn,
        appdata_ptr: *mut c_void,
    }

    type StartFn = unsafe extern "C" fn(*const c_char, *const c_char, *const PamConv, *mut *mut c_void) -> c_int;
    type AuthFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
    type EndFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

    struct Lib {
        start: StartFn,
        authenticate: AuthFn,
        end: EndFn,
    }

    fn lib() -> Result<&'static Lib, String> {
        static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();
        LIB.get_or_init(|| {
            // SAFETY: dlopen and dlsym are given NUL-terminated names; the symbols are libpam's documented entry
            // points, whose signatures are the ones declared above.
            unsafe {
                let handle = libc::dlopen(c"libpam.so.0".as_ptr(), libc::RTLD_NOW);
                if handle.is_null() {
                    return Err("libpam isn't installed on this system".to_string());
                }
                let symbol = |name: &CStr| libc::dlsym(handle, name.as_ptr());
                let (start, authenticate, end) = (symbol(c"pam_start"), symbol(c"pam_authenticate"), symbol(c"pam_end"));
                if start.is_null() || authenticate.is_null() || end.is_null() {
                    return Err("libpam is missing what AgentMux needs".to_string());
                }
                Ok(Lib {
                    start: std::mem::transmute::<*mut c_void, StartFn>(start),
                    authenticate: std::mem::transmute::<*mut c_void, AuthFn>(authenticate),
                    end: std::mem::transmute::<*mut c_void, EndFn>(end),
                })
            }
        })
        .as_ref()
        .map_err(|e| e.clone())
    }

    pub fn check_library() -> Result<(), String> {
        lib().map(|_| ())
    }

    pub fn current_user() -> Option<String> {
        // SAFETY: getpwuid_r writes into the buffers given and sets `found` to its own result or null.
        unsafe {
            let mut entry: libc::passwd = std::mem::zeroed();
            let mut buffer = vec![0 as c_char; 4096];
            let mut found: *mut libc::passwd = std::ptr::null_mut();
            let rc = libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found);
            if rc != 0 || found.is_null() || entry.pw_name.is_null() {
                return None;
            }
            Some(CStr::from_ptr(entry.pw_name).to_string_lossy().into_owned())
        }
    }

    /// What the conversation needs: the password to give, and where the system's lines go.
    struct Talk<'a> {
        password: *const c_char,
        on_line: &'a (dyn Fn(&str) + Sync),
        lines: RefCell<Vec<String>>,
    }

    /// Frees the first `n` replies and the array, after a conversation that could not finish.
    unsafe fn release(replies: *mut PamResponse, n: isize) {
        for i in 0..n {
            let r = &mut *replies.offset(i);
            if !r.resp.is_null() {
                libc::free(r.resp as *mut c_void);
            }
        }
        libc::free(replies as *mut c_void);
    }

    fn line_of(text: &CStr) -> String {
        text.to_string_lossy().chars().filter(|c| !c.is_control()).take(MOST_LINE).collect()
    }

    extern "C" fn converse(n: c_int, msgs: *mut *const PamMessage, out: *mut *mut PamResponse, data: *mut c_void) -> c_int {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if n <= 0 || n > MOST_MESSAGES || msgs.is_null() || out.is_null() || data.is_null() {
                return PAM_CONV_ERR;
            }
            // SAFETY: `data` is the `Talk` that `authenticate` put in `appdata_ptr`, alive for the whole call; `msgs` is
            // an array of `n` message pointers (Linux-PAM's layout); the replies are allocated with calloc, as PAM frees them.
            unsafe {
                let talk = &*(data as *const Talk);
                let replies = libc::calloc(n as usize, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
                if replies.is_null() {
                    return PAM_BUF_ERR;
                }
                for i in 0..n as isize {
                    let message = *msgs.offset(i);
                    if message.is_null() {
                        release(replies, i);
                        return PAM_CONV_ERR;
                    }
                    let message = &*message;
                    match message.msg_style {
                        PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => {
                            let answer = if message.msg_style == PAM_PROMPT_ECHO_OFF { talk.password } else { c"".as_ptr() };
                            let copy = libc::strdup(answer);
                            if copy.is_null() {
                                release(replies, i);
                                return PAM_BUF_ERR;
                            }
                            (*replies.offset(i)).resp = copy;
                        }
                        PAM_ERROR_MSG | PAM_TEXT_INFO if !message.msg.is_null() => {
                            let line = line_of(CStr::from_ptr(message.msg));
                            (talk.on_line)(&line);
                            talk.lines.borrow_mut().push(line);
                        }
                        PAM_ERROR_MSG | PAM_TEXT_INFO => {}
                        _ => {
                            release(replies, i);
                            return PAM_CONV_ERR;
                        }
                    }
                }
                *out = replies;
            }
            PAM_SUCCESS
        }))
        .unwrap_or(PAM_CONV_ERR)
    }

    pub fn authenticate(service: &str, user: &str, password: &str, on_line: &(dyn Fn(&str) + Sync)) -> Verdict {
        let lib = match lib() {
            Ok(lib) => lib,
            Err(e) => return Verdict::Unavailable(e),
        };
        let (Ok(service), Ok(user)) = (CString::new(service), CString::new(user)) else {
            return Verdict::Unavailable("the service or account name is not usable".to_string());
        };
        let Ok(password) = CString::new(password).map(|c| Zeroizing::new(c.into_bytes_with_nul())) else {
            return Verdict::Wrong;
        };
        let talk = Talk { password: password.as_ptr() as *const c_char, on_line, lines: RefCell::new(Vec::new()) };
        let conv = PamConv { conv: converse, appdata_ptr: &talk as *const Talk as *mut c_void };
        let mut handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: the arguments are valid for the call; `conv` and `talk` outlive the handle, which is ended below on this thread.
        let rc = unsafe { (lib.start)(service.as_ptr(), user.as_ptr(), &conv, &mut handle) };
        if rc != PAM_SUCCESS || handle.is_null() {
            return Verdict::Unavailable(format!("PAM could not start (code {rc})"));
        }
        // SAFETY: `handle` came from a successful pam_start and is used only here, then ended once.
        let rc = unsafe { (lib.authenticate)(handle, PAM_DISALLOW_NULL_AUTHTOK) };
        unsafe { (lib.end)(handle, rc) };
        let locked = talk.lines.borrow().iter().any(|l| says_locked(l));
        match rc {
            PAM_SUCCESS => Verdict::Right,
            PAM_MAXTRIES => Verdict::Locked,
            PAM_AUTH_ERR if locked => Verdict::Locked,
            PAM_AUTH_ERR => Verdict::Wrong,
            other => Verdict::Unavailable(format!("PAM gave no answer (code {other})")),
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::Verdict;

    const NOT_HERE: &str = "the login password is checked through PAM, which this system does not use for this";

    pub fn check_library() -> Result<(), String> {
        Err(NOT_HERE.to_string())
    }

    pub fn current_user() -> Option<String> {
        None
    }

    pub fn authenticate(_service: &str, _user: &str, _password: &str, _on_line: &(dyn Fn(&str) + Sync)) -> Verdict {
        Verdict::Unavailable(NOT_HERE.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lockout_line_is_recognised() {
        assert!(says_locked("The account is locked due to 3 failed logins."));
        assert!(says_locked("Account LOCKED"));
        assert!(!says_locked("Place your finger on the reader"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn off_linux_the_way_is_not_available() {
        assert!(availability().is_err());
        assert!(matches!(authenticate("login", "x", "y", &|_| {}), Verdict::Unavailable(_)));
    }
}
