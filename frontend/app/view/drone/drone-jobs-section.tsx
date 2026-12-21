// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Drone pane's Runs section (until the Runs UI replaces the old manager): today's Jobs manager, in the Drone
// pane's zoom scope (`term:zoom`, base 13 px) and its own named inline-size container so the editor's `@container warden` rules still answer.

import type { JSX } from "solid-js";

import { WardenJobsManager } from "@/app/view/warden-jobs/warden-jobs-manager";
import type { DroneViewModel } from "./drone-model";

export function DroneJobsSection(props: { model: DroneViewModel }): JSX.Element {
    const m = props.model;
    return (
        <div class="drone-jobs-container">
            <div class="drone-jobs-view" style={{ zoom: m.zoom() }}>
                <WardenJobsManager
                    visible={m.shown() && m.sectionAtom() === "runs"}
                    onFailingCount={m.setJobsFailing}
                    jobRequest={m.jobRequest()}
                    onJobRequestShown={m.clearJobRequest}
                />
            </div>
        </div>
    );
}

DroneJobsSection.displayName = "DroneJobsSection";
