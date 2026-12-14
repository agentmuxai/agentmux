// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The business route of an Antigravity (agy) agent: it runs on a Google Cloud project, billed to that project, instead of the
 * Google account's own plan (a Workspace account's plan is only a starter quota). agy takes it from four variables of its
 * environment: `AGY_ADC_AUTH` makes AgentMux ask agy to use Google Cloud's Application Default Credentials (`acp_auth` in srv),
 * and the project and its location say where the usage is billed. They are the same four srv gives an agent that finds its own
 * credentials and project (`agy_signin::cloud_env`), here written into the agent's own environment because the person chose it.
 */

/** The names this route sets, which an earlier line of the same name gives way to. */
const CLOUD_NAMES = ["AGY_ADC_AUTH", "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_QUOTA_PROJECT", "GOOGLE_CLOUD_LOCATION"] as const;

/** Where the usage runs; agy's `agent-platform` method is given this location. */
const LOCATION = "global";

/** Google's rule for a project ID: 6 to 30 characters, lowercase letters, digits and hyphens, a letter first, no hyphen last. */
const PROJECT_ID = /^[a-z][a-z0-9-]{4,28}[a-z0-9]$/;

export function isCloudProjectId(value: string): boolean {
    return PROJECT_ID.test(value.trim());
}

/**
 * The environment text of an agent with the Google Cloud route set for `project`: any earlier line for these names is dropped
 * (the last one would win anyway, and a stale project left behind would mislead whoever reads the box), every other line and
 * comment is kept as it is, and the route's lines come last.
 */
export function withCloudProject(envText: string | undefined | null, project: string): string {
    const kept = (envText ?? "")
        .split("\n")
        .filter((line) => {
            const trimmed = line.trim();
            if (!trimmed || trimmed.startsWith("#")) return true;
            const key = trimmed.slice(0, Math.max(trimmed.indexOf("="), 0)).trim();
            return !(CLOUD_NAMES as readonly string[]).includes(key);
        });
    while (kept.length > 0 && kept[kept.length - 1].trim() === "") kept.pop();
    const id = project.trim();
    return [...kept, `AGY_ADC_AUTH=true`, `GOOGLE_CLOUD_PROJECT=${id}`, `GOOGLE_CLOUD_QUOTA_PROJECT=${id}`, `GOOGLE_CLOUD_LOCATION=${LOCATION}`, ""].join("\n");
}
