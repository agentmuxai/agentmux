// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows half of the LAN firewall helper: read the rules (no administrator needed), write them (needed),
//! and start this program again with administrator permission when a write is due.

use std::ffi::c_void;

use agentmux_common::lan_firewall_rules::{self as rules, Existing, Mode, Op, Settled, Spec};
use windows::core::{Interface, BSTR, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, VARIANT_BOOL};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, INetFwRule3, NetFwPolicy2, NetFwRule, NET_FW_ACTION_ALLOW, NET_FW_MODIFY_STATE_OK, NET_FW_RULE_DIR_IN,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, CLSCTX_INPROC_SERVER, COINIT, COINIT_APARTMENTTHREADED,
    COINIT_DISABLE_OLE1DDE, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use super::{ELEVATED_FLAG, EXIT_CANCELLED, EXIT_FAILED, EXIT_MANAGED, EXIT_OK, EXIT_UNVERIFIED};

/// How long the elevated copy may take. The prompt waits for a person, so this is generous; the work itself is
/// milliseconds.
const ELEVATED_WAIT_MS: u32 = 5 * 60 * 1000;

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the person said no to the prompt.
fn cancelled() -> HRESULT {
    HRESULT::from_win32(1223)
}

pub fn run(mode: Mode, server_ports: &[u16], already_elevated_copy: bool) -> i32 {
    match run_inner(mode, server_ports, already_elevated_copy) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("LAN firewall helper: {e}");
            EXIT_FAILED
        }
    }
}

fn run_inner(mode: Mode, server_ports: &[u16], already_elevated_copy: bool) -> Result<i32, String> {
    let state = State::read().map_err(|e| format!("reading the firewall: {e}"))?;
    if state.managed {
        return Ok(EXIT_MANAGED);
    }
    let ops = rules::plan_for(mode, &state.existing(), server_ports);
    if ops.is_empty() {
        if state.unreadable == 0 {
            println!("LAN firewall: nothing to change");
        }
        return finish(&ops, state.unreadable);
    }
    if !is_elevated()? {
        // A copy that was started to have permission and does not, has nowhere further to go.
        if already_elevated_copy {
            return Err("started with administrator permission but does not have it".into());
        }
        // Every firewall object is released and COM is torn down (in that order) before the elevated copy is started.
        drop(state);
        return relaunch_elevated(mode, server_ports);
    }
    state.apply(&ops).map_err(|e| format!("changing the firewall: {e}"))?;
    // Prove it: read again and plan again. A plan that still has work means the change did not take.
    let after = State::read().map_err(|e| format!("reading the firewall after the change: {e}"))?;
    finish(&rules::plan_for(mode, &after.existing(), server_ports), after.unreadable)
}

/// Where the rules stand, read without elevation. Nothing is changed.
pub fn status(server_ports: &[u16]) -> super::Status {
    use super::Status;
    let state = match State::read() {
        Ok(s) => s,
        Err(e) => return Status::Unknown(e),
    };
    if state.managed {
        return Status::Managed;
    }
    if !rules::plan_for(Mode::Configure, &state.existing(), server_ports).is_empty() {
        return Status::NeedsSetup;
    }
    // A rule that could not be read might be the block that overrides ours: not "open", as the helper's own exit says
    // (`finish`, `EXIT_UNVERIFIED`).
    if state.unreadable != 0 {
        return Status::Unknown(format!("{} firewall rule(s) could not be read, so it cannot be said that none of them blocks AgentMux", state.unreadable));
    }
    Status::Open
}

/// The exit code for a run that has looked at the firewall: success only when nothing is left to change and every rule
/// could be read. A rule that could not be read might be the block that overrides ours, or one of ours that was to go.
fn finish(left: &[Op], unreadable: u32) -> Result<i32, String> {
    match rules::settled(left, unreadable) {
        Settled::Done => Ok(EXIT_OK),
        Settled::Differs => Err(format!("the firewall still differs after the change: {left:?}")),
        Settled::Unverifiable { unreadable } => {
            eprintln!(
                "LAN firewall helper: {unreadable} firewall rule(s) could not be read, so it cannot be confirmed that none of them blocks AgentMux or is one of its own rules. The rules AgentMux needs are as asked."
            );
            Ok(EXIT_UNVERIFIED)
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many COM scopes this thread holds, so a test can see whether COM is still up when something is released.
    static COM_SCOPES: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// COM on this thread, torn down when it goes.
struct ComScope;

impl ComScope {
    fn enter(apartment: COINIT) -> Result<Self, String> {
        // SAFETY: balanced by `CoUninitialize` in `Drop`, on the same thread.
        unsafe { CoInitializeEx(None, apartment) }.ok().map_err(|e| format!("COM init failed: {e}"))?;
        #[cfg(test)]
        COM_SCOPES.with(|n| n.set(n.get() + 1));
        Ok(ComScope)
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        #[cfg(test)]
        COM_SCOPES.with(|n| n.set(n.get() - 1));
        // SAFETY: matches the successful `CoInitializeEx` in `enter`.
        unsafe { CoUninitialize() };
    }
}

/// A value made of COM objects, with the COM scope it needs. The value is the first field, so it is dropped (its
/// interface pointers released) while COM is still up, and the scope after it: a release never follows the teardown.
/// Releasing a COM object after `CoUninitialize` is undefined (the object's DLL may be gone).
struct InCom<T> {
    value: T,
    _scope: ComScope,
}

impl<T> InCom<T> {
    /// Enter COM with `apartment`, then make the value inside it.
    fn enter(apartment: COINIT, make: impl FnOnce() -> Result<T, String>) -> Result<Self, String> {
        let scope = ComScope::enter(apartment)?;
        let value = make()?;
        Ok(InCom { value, _scope: scope })
    }
}

impl<T> std::ops::Deref for InCom<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

/// The firewall's rules as the plan sees them, with the objects they came from so a change reaches the right one.
struct State {
    policy: INetFwPolicy2,
    objects: Vec<INetFwRule>,
    rows: Vec<Existing>,
    /// A policy decides the rules, so a local change is ignored.
    managed: bool,
    /// Rules that could not be read: not changed on a guess, and never read as success (see [`finish`]).
    unreadable: u32,
}

impl State {
    /// The rules, read inside a COM scope of their own that outlives every object read.
    fn read() -> Result<InCom<State>, String> {
        InCom::enter(COINIT_MULTITHREADED, || State::read_now().map_err(|e| e.to_string()))
    }

    fn read_now() -> windows::core::Result<State> {
        // SAFETY: COM is initialised on this thread by `read`.
        let policy: INetFwPolicy2 = unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)? };
        let managed = unsafe { policy.LocalPolicyModifyState()? } != NET_FW_MODIFY_STATE_OK;
        let enumerator: IEnumVARIANT = unsafe { policy.Rules()?._NewEnum()? }.cast()?;
        let (mut objects, mut rows) = (Vec::new(), Vec::new());
        let mut unreadable = 0u32;
        loop {
            let mut item = [VARIANT::default()];
            let mut fetched = 0u32;
            // SAFETY: `item` and `fetched` outlive the call.
            let hr = unsafe { enumerator.Next(&mut item, &mut fetched) };
            if hr.is_err() {
                // A partial list could miss the block that matters: the caller treats this as a failure.
                return Err(windows::core::Error::from(hr));
            }
            if fetched == 0 {
                break;
            }
            // A rule that cannot be read is left alone (nothing is changed on a guess) and counted, so the run does not
            // end in success it cannot vouch for.
            match rule_of(&item[0]) {
                Ok((object, row)) => {
                    objects.push(object);
                    rows.push(row);
                }
                Err(_) => unreadable += 1,
            }
        }
        Ok(State { policy, objects, rows, managed, unreadable })
    }

    fn existing(&self) -> Vec<Existing> {
        self.rows.clone()
    }

    fn apply(&self, ops: &[Op]) -> windows::core::Result<()> {
        // SAFETY: plain calls on live COM objects.
        let collection = unsafe { self.policy.Rules()? };
        for op in ops {
            match op {
                Op::RemoveNamed(name) => {
                    // `Remove` takes one rule of a name: as many times as there are.
                    for _ in self.rows.iter().filter(|r| r.name == *name) {
                        unsafe { collection.Remove(&BSTR::from(*name))? };
                    }
                }
                Op::Delete(i) => {
                    let name = &self.rows[*i].name;
                    if self.rows.iter().filter(|r| &r.name == name).count() == 1 {
                        unsafe { collection.Remove(&BSTR::from(name.as_str()))? };
                    } else {
                        // Rules that share a name cannot be told apart by it: switch this one off.
                        unsafe { self.objects[*i].SetEnabled(VARIANT_BOOL::from(false))? };
                    }
                }
                Op::Add(spec) => unsafe { collection.Add(&new_rule(spec)?)? },
            }
        }
        Ok(())
    }
}

fn rule_of(v: &VARIANT) -> windows::core::Result<(INetFwRule, Existing)> {
    let object: INetFwRule = IDispatch::try_from(v)?.cast()?;
    // SAFETY: plain property reads on a live COM object.
    let row = unsafe {
        let program = object.ApplicationName()?.to_string();
        let names_a_program = !program.trim().is_empty();
        Existing {
            name: object.Name()?.to_string(),
            enabled: object.Enabled()?.as_bool(),
            inbound: object.Direction()? == NET_FW_RULE_DIR_IN,
            allow: object.Action()? == NET_FW_ACTION_ALLOW,
            profiles: object.Profiles()?,
            protocol: object.Protocol()?,
            local_ports: object.LocalPorts()?.to_string(),
            remote: object.RemoteAddresses()?.to_string(),
            local_addresses: object.LocalAddresses()?.to_string(),
            interfaces_named: !object.Interfaces()?.is_empty(),
            interface_types: object.InterfaceTypes()?.to_string(),
            bound: is_bound(&object, names_a_program),
            // A path with an environment variable cannot be judged: it counts as present.
            program_exists: program.trim().is_empty() || program.contains('%') || std::path::Path::new(program.trim()).exists(),
            program,
        }
    };
    Ok((object, row))
}

/// Is this rule bound to something other than a program path: a service, a Store app, particular users or machines, or
/// secure traffic only? The same reading as the server's firewall check (`lan/firewall_windows.rs`), and the cautious one:
/// a restriction that cannot be read counts as a restriction.
fn is_bound(rule: &INetFwRule, names_a_program: bool) -> bool {
    let non_empty = |r: windows::core::Result<BSTR>| r.map(|b| !b.to_string().trim().is_empty()).unwrap_or(true);
    // SAFETY: plain property reads on a live COM object.
    unsafe {
        if non_empty(rule.ServiceName()) {
            return true;
        }
        let Ok(r3) = rule.cast::<INetFwRule3>() else { return false };
        // On a rule that names a program the owner is only the person who clicked Allow on a prompt; on one that names
        // none it marks a per-user rule (the Store apps').
        (!names_a_program && non_empty(r3.LocalUserOwner()))
            || non_empty(r3.LocalAppPackageId())
            || non_empty(r3.LocalUserAuthorizedList())
            || non_empty(r3.RemoteUserAuthorizedList())
            || non_empty(r3.RemoteMachineAuthorizedList())
            || r3.SecureFlags().map(|f| f != 0).unwrap_or(true)
    }
}

fn new_rule(spec: &Spec) -> windows::core::Result<INetFwRule> {
    // SAFETY: COM is initialised on this thread; plain property writes on a live COM object.
    unsafe {
        let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
        rule.SetName(&BSTR::from(spec.name))?;
        rule.SetDescription(&BSTR::from("Lets other computers on your private network reach AgentMux"))?;
        rule.SetGrouping(&BSTR::from("AgentMux"))?;
        rule.SetDirection(NET_FW_RULE_DIR_IN)?;
        rule.SetAction(NET_FW_ACTION_ALLOW)?;
        rule.SetProtocol(spec.protocol)?;
        rule.SetLocalPorts(&BSTR::from(&*spec.local_ports))?;
        rule.SetRemoteAddresses(&BSTR::from(rules::REMOTE_LOCAL_SUBNET))?;
        rule.SetProfiles(rules::PROFILES_PRIVATE_DOMAIN)?;
        rule.SetEdgeTraversal(VARIANT_BOOL::from(false))?;
        rule.SetEnabled(VARIANT_BOOL::from(true))?;
        Ok(rule)
    }
}

fn is_elevated() -> Result<bool, String> {
    // SAFETY: the token handle is closed on every path; the out-buffer is the struct the call fills.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(|e| format!("reading this process's token: {e}"))?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0u32;
        let got = GetTokenInformation(token, TokenElevation, Some(&mut elevation as *mut TOKEN_ELEVATION as *mut c_void), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut returned);
        let _ = CloseHandle(token);
        got.map_err(|e| format!("reading whether this process is elevated: {e}"))?;
        Ok(elevation.TokenIsElevated != 0)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Start this program again with Windows' own administrator prompt, wait for it, and answer with its exit code.
fn relaunch_elevated(mode: Mode, server_ports: &[u16]) -> Result<i32, String> {
    // The shell starts the program through COM objects of its own, some of which need a single-threaded apartment; this
    // thread has none (the firewall's scope is gone), so it takes one for the call and the wait.
    let _apartment = ComScope::enter(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)?;
    let exe = std::env::current_exe().map_err(|e| format!("finding this program: {e}"))?;
    let mode_flag = if mode == Mode::Configure { super::CONFIGURE_FLAG } else { super::REMOVE_FLAG };
    let file = wide(&exe.to_string_lossy());
    // The ports go along: the copy may run as another account, which cannot find them for itself.
    let ports = server_ports.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    let ports = if ports.is_empty() { ports } else { format!(" {} {ports}", super::TCP_PORTS_FLAG) };
    let params = wide(&format!("{mode_flag} {ELEVATED_FLAG}{ports}"));
    let verb = wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: `info` and the strings it points to outlive the calls; the process handle is closed once.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code() == cancelled() { Ok(EXIT_CANCELLED) } else { Err(format!("asking Windows for permission: {e}")) };
        }
        let process = info.hProcess;
        WaitForSingleObject(process, ELEVATED_WAIT_MS);
        let mut code = 0u32;
        let got = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        got.map_err(|e| format!("reading the elevated copy's result: {e}"))?;
        // Still running after the wait (`STILL_ACTIVE`, 259) is not a result.
        if code == 259 {
            return Err("the elevated copy did not finish".into());
        }
        Ok(code as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Stands for a COM object: says whether COM was still up when it was released.
    struct Probe(Rc<Cell<Option<i32>>>);

    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.set(Some(COM_SCOPES.with(|n| n.get())));
        }
    }

    #[test]
    fn what_is_read_is_released_while_com_is_still_up() {
        let seen = Rc::new(Cell::new(None));
        let held = InCom::enter(COINIT_MULTITHREADED, || Ok(Probe(Rc::clone(&seen)))).unwrap();
        assert_eq!(COM_SCOPES.with(|n| n.get()), 1);
        drop(held);
        assert_eq!(seen.get(), Some(1), "released after the teardown: a COM object freed with COM down is a crash");
        assert_eq!(COM_SCOPES.with(|n| n.get()), 0, "and the scope ended with it");
    }

    #[test]
    fn a_read_that_fails_leaves_no_scope_behind() {
        let r: Result<InCom<Probe>, String> = InCom::enter(COINIT_MULTITHREADED, || Err("no rules".into()));
        assert!(r.is_err());
        assert_eq!(COM_SCOPES.with(|n| n.get()), 0);
    }

    #[test]
    fn the_prompt_is_asked_from_an_apartment_the_shell_can_use_once_the_firewall_scope_is_gone() {
        // After the firewall's scope has ended, the thread can take the single-threaded apartment the shell wants.
        let held = InCom::enter(COINIT_MULTITHREADED, || Ok(())).unwrap();
        drop(held);
        let apartment = ComScope::enter(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        assert!(apartment.is_ok(), "{:?}", apartment.err());
        drop(apartment);
        assert_eq!(COM_SCOPES.with(|n| n.get()), 0);
        // While the multithreaded scope is still up the same thread cannot: this is why it is dropped first.
        let held = InCom::enter(COINIT_MULTITHREADED, || Ok(())).unwrap();
        assert!(ComScope::enter(COINIT_APARTMENTTHREADED).is_err());
        drop(held);
    }
}
