// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// How busy AgentMux's own processes are, beside the machine's CPU: this server (`srv`) and the
// desktop host that started it (the CEF process). A stall the page sees is the page's, the host's
// or a wait between them; with the machine's CPU alone a busy browser or build elsewhere reads the
// same as a busy host. The page's flight recorder puts these on the same timeline as its frames.
//
// It runs in the machine sampler's own tick and adds no thread and no wake-up: two targeted process
// reads (never the whole process table) per tick. Numbers only; the keys name the process kind, never
// a path or a command line.

use std::collections::HashMap;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// The key for this server's CPU, in percent of the whole machine (the scale of the machine's own `cpu`).
pub const SRV_CPU_SERIES: &str = "proc:srv:cpu";
/// The key for the desktop host's CPU, in the same scale.
pub const CEF_CPU_SERIES: &str = "proc:cef:cpu";

/// The parent of this server is the desktop host only when it is one of ours: a server started from a shell
/// (a dev run, a test) has a shell for a parent, which is not reported as the host.
pub fn is_host_name(name: &str) -> bool {
    name.to_ascii_lowercase().contains("agentmux")
}

/// A process's CPU as sysinfo reports it (percent of one core, and over 100 for several) as a percent of
/// the machine, so it reads on the machine's own scale.
pub fn machine_percent(process_cpu: f32, cpus: usize) -> f64 {
    if cpus == 0 {
        return 0.0;
    }
    (f64::from(process_cpu) / cpus as f64).clamp(0.0, 100.0)
}

/// The two processes and the reader for them.
pub struct OwnProcesses {
    sys: System,
    srv: Pid,
    /// The desktop host's pid, once found; `None` when this server's parent is not one of ours.
    host: Option<Pid>,
    host_known: bool,
}

impl OwnProcesses {
    pub fn new() -> Self {
        Self { sys: System::new(), srv: Pid::from_u32(std::process::id()), host: None, host_known: false }
    }

    /// Adds this server's and the host's CPU to `values`; `cpus` is the machine's logical CPU count.
    /// The first call has nothing to compare with and reports nothing.
    pub fn sample(&mut self, cpus: usize, values: &mut HashMap<String, f64>) {
        let kind = ProcessRefreshKind::nothing().with_cpu();
        if !self.host_known {
            // The parent link is always filled in: look for the host once.
            self.sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[self.srv]), true, ProcessRefreshKind::nothing());
            self.host_known = true;
            if let Some(parent) = self.sys.process(self.srv).and_then(|p| p.parent()) {
                self.sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[parent]), true, ProcessRefreshKind::nothing());
                if self.sys.process(parent).is_some_and(|p| is_host_name(&p.name().to_string_lossy())) {
                    self.host = Some(parent);
                }
            }
        }
        let mut pids = vec![self.srv];
        pids.extend(self.host);
        self.sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, kind);
        if let Some(p) = self.sys.process(self.srv) {
            values.insert(SRV_CPU_SERIES.to_string(), machine_percent(p.cpu_usage(), cpus));
        }
        if let Some(p) = self.host.and_then(|h| self.sys.process(h)) {
            values.insert(CEF_CPU_SERIES.to_string(), machine_percent(p.cpu_usage(), cpus));
        }
    }
}

thread_local! {
    /// The machine sampler runs on one thread of its own (`sampler::thread`), so its reader lives there.
    static OWN: std::cell::RefCell<OwnProcesses> = std::cell::RefCell::new(OwnProcesses::new());
}

/// `OwnProcesses::sample` on the sampler thread's own reader.
pub fn sample_into(cpus: usize, values: &mut HashMap<String, f64>) {
    OWN.with(|own| own.borrow_mut().sample(cpus, values));
}

impl Default for OwnProcesses {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_process_of_ours_is_the_host() {
        assert!(is_host_name("agentmux-cef.exe"));
        assert!(is_host_name("AgentMux"));
        assert!(!is_host_name("bash"));
        assert!(!is_host_name("WindowsTerminal.exe"));
    }

    #[test]
    fn a_process_is_a_share_of_the_whole_machine_and_never_over_a_hundred() {
        assert!((machine_percent(100.0, 8) - 12.5).abs() < 1e-9);
        assert_eq!(machine_percent(900.0, 8), 100.0);
        assert_eq!(machine_percent(-1.0, 8), 0.0);
        assert_eq!(machine_percent(50.0, 0), 0.0);
    }

    #[test]
    fn this_process_is_reported_as_the_server_after_two_samples_and_the_values_are_on_the_machine_scale() {
        let mut own = OwnProcesses::new();
        let mut first = HashMap::new();
        own.sample(4, &mut first);
        // Burn a little CPU so the second reading has a delta to report.
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_millis(250) {
            std::hint::black_box(started.elapsed().as_nanos());
        }
        let mut second = HashMap::new();
        own.sample(4, &mut second);
        let srv = second.get(SRV_CPU_SERIES).copied().expect("the server's own CPU is reported");
        assert!((0.0..=100.0).contains(&srv), "{srv}");
        for key in second.keys() {
            assert!(key.starts_with("proc:"), "{key}");
        }
    }
}
