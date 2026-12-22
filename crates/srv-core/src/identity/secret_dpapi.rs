// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows DPAPI for the file store, where `systemd-creds` does not exist
//! (docs/specs/SPEC_HEADLESS_VAULT_KEY_PROTECTED_BY_THE_MACHINE_2026_12_14.md).
//!
//! A headless server that runs as a Windows service has no Credential Manager (its virtual account has no signed-in
//! session), so its secrets, the Vault key among them, are files. With DPAPI each file holds the entry protected by
//! `CryptProtectData`, bound to the entry's file name (as optional entropy), with `CRYPTPROTECT_UI_FORBIDDEN`: it never
//! shows a prompt, and a call that would need one fails.
//!
//! **What it protects against, plainly.** A copy of the secrets folder alone (a backup, an image, a synced folder) cannot
//! be opened on another machine, or by another account. Under the user scope only this account on this machine can
//! open it; under the machine scope, which is used only where the user scope does not work, any account on this machine
//! can. It is no barrier between programs running as the same account: they can ask Windows to open it, as
//! `systemd-creds` allows. **What it costs:** an entry cannot be opened after its account's profile is deleted or its
//! password is reset by an administrator, or when the data is moved to another machine: for the Vault key that means the
//! Vault's entries stay sealed until the key is put back.

use zeroize::Zeroizing;

/// Whose key protects an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only this account, on this machine.
    User,
    /// Any account on this machine: the fallback where the user scope does not work.
    Machine,
}

/// What protects and opens, so the rest can be tested without Windows.
pub trait Dpapi {
    /// The blob for `plain`, bound to `name`.
    fn protect(&self, name: &str, plain: &[u8], scope: Scope) -> Result<Vec<u8>, String>;
    /// The value inside `blob`, which must have been protected for `name`.
    fn unprotect(&self, name: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, String>;
}

/// The machine's own DPAPI. On any other system every call says it is Windows only.
pub struct WindowsDpapi;

/// The self-test: a round trip of a random value that must come back the same, with the user scope, then the machine scope.
/// The first scope that works is the one used; if neither does, why.
pub fn probe(dpapi: &dyn Dpapi) -> Result<Scope, String> {
    let test = uuid::Uuid::new_v4().simple().to_string();
    let mut why = String::new();
    for scope in [Scope::User, Scope::Machine] {
        let tried = dpapi.protect("agentmux-self-test", test.as_bytes(), scope).and_then(|blob| dpapi.unprotect("agentmux-self-test", &blob));
        match tried {
            Ok(back) if back.as_slice() == test.as_bytes() => return Ok(scope),
            Ok(_) => why = "the test value did not come back the same".to_string(),
            Err(e) => why = e,
        }
    }
    Err(why)
}

#[cfg(windows)]
mod windows_impl {
    use super::{Dpapi, Scope, WindowsDpapi};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};
    use zeroize::Zeroizing;

    /// Never show a prompt: a call that would need one fails.
    const UI_FORBIDDEN: u32 = 0x1;
    /// The key belongs to the machine, not to the account.
    const LOCAL_MACHINE: u32 = 0x4;

    fn blob_of(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }
    }

    /// The bytes Windows allocated for an answer, copied out, wiped and freed.
    fn take(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        if out.pbData.is_null() {
            return Zeroizing::new(Vec::new());
        }
        // SAFETY: Windows returned `cbData` bytes at `pbData`, allocated with LocalAlloc, which this call frees.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            LocalFree(out.pbData.cast());
            Zeroizing::new(bytes)
        }
    }

    impl Dpapi for WindowsDpapi {
        fn protect(&self, name: &str, plain: &[u8], scope: Scope) -> Result<Vec<u8>, String> {
            let (input, entropy) = (blob_of(plain), blob_of(name.as_bytes()));
            let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
            let flags = UI_FORBIDDEN | if scope == Scope::Machine { LOCAL_MACHINE } else { 0 };
            // SAFETY: every blob points at memory that outlives the call; `out` is filled by Windows and taken below.
            let done = unsafe { CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), flags, &mut out) };
            if done == 0 {
                return Err(format!("Windows DPAPI could not protect the value: {}", std::io::Error::last_os_error()));
            }
            Ok(take(out).to_vec())
        }

        fn unprotect(&self, name: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
            let (input, entropy) = (blob_of(blob), blob_of(name.as_bytes()));
            let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
            // SAFETY: as in `protect`; the description out-pointer is null, so Windows allocates none.
            let done = unsafe { CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), UI_FORBIDDEN, &mut out) };
            if done == 0 {
                return Err(format!("Windows DPAPI could not open the value: {}", std::io::Error::last_os_error()));
            }
            Ok(take(out))
        }
    }
}

#[cfg(not(windows))]
impl Dpapi for WindowsDpapi {
    fn protect(&self, _name: &str, _plain: &[u8], _scope: Scope) -> Result<Vec<u8>, String> {
        Err("Windows DPAPI is only on Windows".to_string())
    }

    fn unprotect(&self, _name: &str, _blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        Err("this entry is protected by Windows DPAPI and cannot be opened on this system".to_string())
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::{Dpapi, Scope};
    use zeroize::Zeroizing;

    /// A stand-in that "protects" by hex, bound to the name, so a wrong name fails as DPAPI's entropy does.
    pub struct Fake {
        pub user_works: bool,
        pub machine_works: bool,
        pub broken_round_trip: bool,
        pub fail_unprotect: bool,
    }

    impl Fake {
        pub fn working() -> Self {
            Fake { user_works: true, machine_works: true, broken_round_trip: false, fail_unprotect: false }
        }
    }

    impl Dpapi for Fake {
        fn protect(&self, name: &str, plain: &[u8], scope: Scope) -> Result<Vec<u8>, String> {
            if (scope == Scope::User && !self.user_works) || (scope == Scope::Machine && !self.machine_works) {
                return Err("no profile".to_string());
            }
            Ok(format!("{name}.{}", hex::encode(plain)).into_bytes())
        }

        fn unprotect(&self, name: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
            if self.fail_unprotect {
                return Err("no key".to_string());
            }
            let text = std::str::from_utf8(blob).map_err(|_| "damaged")?;
            let (bound, body) = text.split_once('.').ok_or("damaged")?;
            if bound != name {
                return Err("the value is for another name".to_string());
            }
            let mut plain = hex::decode(body).map_err(|e| e.to_string())?;
            if self.broken_round_trip {
                plain.push(b'x');
            }
            Ok(Zeroizing::new(plain))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Fake;
    use super::*;

    #[test]
    fn the_user_scope_is_taken_when_it_works() {
        assert_eq!(probe(&Fake::working()), Ok(Scope::User));
    }

    #[test]
    fn the_machine_scope_is_the_fallback_where_the_user_scope_does_not_work() {
        assert_eq!(probe(&Fake { user_works: false, ..Fake::working() }), Ok(Scope::Machine));
    }

    #[test]
    fn neither_scope_working_says_why() {
        let why = probe(&Fake { user_works: false, machine_works: false, ..Fake::working() }).unwrap_err();
        assert!(why.contains("no profile"), "{why}");
    }

    #[test]
    fn the_round_trip_is_the_gate() {
        assert!(probe(&Fake { broken_round_trip: true, ..Fake::working() }).is_err());
        assert!(probe(&Fake { fail_unprotect: true, ..Fake::working() }).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn off_windows_the_real_dpapi_says_it_is_windows_only() {
        assert!(probe(&WindowsDpapi).is_err());
    }

    /// The real thing, on a Windows runner: a value round-trips, is bound to its name, and the blob holds no plain text.
    #[cfg(windows)]
    #[test]
    fn windows_dpapi_round_trips_and_binds_the_value_to_its_name() {
        let blob = WindowsDpapi.protect("abc", b"sk-secret-value", Scope::User).unwrap();
        assert!(!blob.windows(15).any(|w| w == b"sk-secret-value"));
        assert_eq!(WindowsDpapi.unprotect("abc", &blob).unwrap().as_slice(), b"sk-secret-value");
        assert!(WindowsDpapi.unprotect("other", &blob).is_err());
        assert_eq!(probe(&WindowsDpapi), Ok(Scope::User));
    }
}
