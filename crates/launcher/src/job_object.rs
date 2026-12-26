// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/// Owns a Windows Job Object handle. CloseHandle on drop. The job's
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` flag means closing the last handle
/// terminates every assigned process — which is what we want as a backstop
/// if this launcher dies abruptly.
#[cfg(target_os = "windows")]
pub(crate) struct JobHandle(pub(crate) windows_sys::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
unsafe impl Send for JobHandle {}

#[cfg(target_os = "windows")]
impl Drop for JobHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// Create a Job Object J0 with `KILL_ON_JOB_CLOSE`. Caller assigns
/// processes to it via `srv_spawner::assign_pid_to_job(pid, job)`.
#[cfg(target_os = "windows")]
pub(crate) fn create_job_object() -> Result<windows_sys::Win32::Foundation::HANDLE, String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::*;

    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err("CreateJobObjectW returned null".into());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            CloseHandle(job);
            return Err("SetInformationJobObject failed".into());
        }
        Ok(job)
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;

    /// A fault unwinds through whatever holds the job, which closes it and ends what is in it before the box.
    #[test]
    fn a_fault_closes_the_job_before_the_box_is_up() {
        use agentmux_common::win32::NoWindow;
        let mut ping = std::process::Command::new("ping");
        ping.args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).no_window();
        let mut child = ping.spawn().expect("spawn ping");
        let job = create_job_object().expect("a job");
        // SAFETY: both handles are live and ours.
        let added = unsafe { windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(job, child.as_raw_handle() as _) };
        assert_ne!(added, 0, "the child is in the job");
        let mut gone = false;
        let faulted = crate::last_words::faulted(
            || {
                tokio::runtime::Runtime::new().unwrap().block_on(async {
                    let _job = JobHandle(job);
                    tokio::task::yield_now().await;
                    panic!("test fault");
                })
            },
            || {},
            |_, _| {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while !gone && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    gone = child.try_wait().expect("try_wait").is_some();
                }
            },
        );
        assert!(faulted);
        assert!(gone, "the child is still running while the box is up");
    }
}
