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

/** The variables that name a sign-in route by hand (srv's `agy_signin::chosen_by_hand`): a Gemini API key, Google Cloud credentials, a project. */
const ROUTE_NAMES = ["GEMINI_API_KEY", "AGY_ADC_AUTH", "GOOGLE_CLOUD_PROJECT", "AGY_VERTEX_CREDENTIALS_ENTRY"];

/**
 * Whether the agent's launch environment (the pane's `cmd:env`: an object of strings, or a JSON string of one) names a route by
 * hand. Such an agent's quota is the key's or the project's, never its Google account's starter quota.
 */
export function routeChosenByHand(cmdEnv: unknown): boolean {
    let env: unknown = cmdEnv;
    if (typeof env === "string") {
        try {
            env = JSON.parse(env);
        } catch {
            return false;
        }
    }
    if (typeof env !== "object" || env === null) return false;
    const vars = env as Record<string, unknown>;
    return ROUTE_NAMES.some((name) => typeof vars[name] === "string" && (vars[name] as string).trim() !== "");
}

/** What the agent's hand-chosen route is, for the chip menu's one line: Google Cloud ("vertex", from `AGY_ADC_AUTH` or a saved
 *  credential) or a Gemini API key ("key"); undefined for the Google account's own sign-in. Names only: no value is read out. */
export function agyRoute(cmdEnv: unknown): "vertex" | "key" | undefined {
    let env: unknown = cmdEnv;
    if (typeof env === "string") {
        try {
            env = JSON.parse(env);
        } catch {
            return undefined;
        }
    }
    if (typeof env !== "object" || env === null) return undefined;
    const vars = env as Record<string, unknown>;
    const set = (name: string) => typeof vars[name] === "string" && (vars[name] as string).trim() !== "";
    const adc = typeof vars.AGY_ADC_AUTH === "string" && ["1", "true", "yes", "on"].includes(vars.AGY_ADC_AUTH.trim().toLowerCase());
    if (adc || set("AGY_VERTEX_CREDENTIALS_ENTRY")) return "vertex";
    return set("GEMINI_API_KEY") ? "key" : undefined;
}

/** Where the usage runs; agy's `agent-platform` method is given this location. */
const LOCATION = "global";

/** Google's rule for a project ID: 6 to 30 characters, lowercase letters, digits and hyphens, a letter first, no hyphen last. */
const PROJECT_ID = /^[a-z][a-z0-9-]{4,28}[a-z0-9]$/;

export function isCloudProjectId(value: string): boolean {
    return PROJECT_ID.test(value.trim());
}

/** The four variables of the route for `project`. */
export function cloudProjectEnv(project: string): Record<string, string> {
    const id = project.trim();
    return { AGY_ADC_AUTH: "true", GOOGLE_CLOUD_PROJECT: id, GOOGLE_CLOUD_QUOTA_PROJECT: id, GOOGLE_CLOUD_LOCATION: LOCATION };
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
    const lines = Object.entries(cloudProjectEnv(project)).map(([name, value]) => `${name}=${value}`);
    return [...kept, ...lines, ""].join("\n");
}
