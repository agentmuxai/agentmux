// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A system update (apt, dnf, pacman) that replaced the Linux package under the running app: the person is told, so they
//! restart before something that wasn't loaded yet fails.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agentmux_common::incidents::{self, Incident};
use agentmux_common::srv_binary;

use crate::backend::mps::Broker;
use crate::backend::mps_events::IncidentRecorded;

const INCIDENT_KIND: &str = "updated_by_system";
const EVERY: Duration = Duration::from_secs(60);

/// Watches a package install for another version taking its place, on a thread of its own, and says so once. Does
/// nothing on any other kind of install.
pub fn watch(broker: Arc<Broker>) {
    let bin = Path::new(srv_binary::PACKAGE_BIN);
    let own = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    let data = std::env::var_os("AGENTMUX_DATA_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
    let (true, Some(own), Some(data)) = (cfg!(target_os = "linux"), own, data) else { return };
    if own != bin {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(EVERY);
        let Some(version) = srv_binary::replaced_by(&own, bin) else { continue };
        if let Some(incident) = record(&data, &version) {
            broker.publish_event::<IncidentRecorded>(&(&incident).into(), vec![], 0);
        }
        return;
    });
}

/// Writes the notice into `data`, unless one the person hasn't closed is already there (a restarted server finds the
/// same update again).
fn record(data: &Path, version: &str) -> Option<Incident> {
    let path = data.join(incidents::FILE_NAME);
    if incidents::read(&path, 200).iter().any(|i| i.kind == INCIDENT_KIND && i.acknowledged_at_ms.is_none()) {
        return None;
    }
    let mut incident = Incident::new(INCIDENT_KIND, "Your system updated AgentMux: restart to finish", "srv");
    incident.cause = Some(format!(
        "Version {version} is installed while the older one is still running, so parts of AgentMux that weren't loaded yet may fail. Quit AgentMux and open it again to finish."
    ));
    if let Err(e) = incidents::append(&path, &incident) {
        tracing::warn!(error = %e, "system update: couldn't record the notice");
        return None;
    }
    Some(incident)
}
