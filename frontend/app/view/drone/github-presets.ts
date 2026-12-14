// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";

/**
 * The API block's GitHub presets (docs/specs/SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md §3.5): not a new kind of
 * block, an API node with its method, URL, headers and body filled in for a common GitHub read or write. The
 * person picks a preset and a repository, and the node is an ordinary API node they can still edit.
 *
 * Every URL names `api.github.com` in full, which is what the Vault credential is bound to: the key is sent to
 * that one site and the first call asks the person. A write preset (`writes`) says so on its row, because it
 * changes something outside AgentMux.
 *
 * The ids in a URL are `{{…}}` references the person points at their trigger's fields; a preset never fills in
 * a value of its own. A comment's text goes through `jsonstr`, so text from outside (a log, a pull request body)
 * cannot close the JSON string and add fields of its own.
 */

export interface GithubPreset {
    id: string;
    label: string;
    method: "GET" | "POST" | "PUT";
    /** The path after `/repos/<owner>/<name>`. */
    path: string;
    /** A JSON body template, for a write that has one. */
    body?: string;
    /** Changes something on GitHub, not only reads it. */
    writes: boolean;
    /** One line on what it returns or does. */
    hint: string;
}

export const GITHUB_API = "https://api.github.com";

/** The headers every GitHub preset sends. GitHub refuses a request with no User-Agent. */
export const GITHUB_HEADERS: Record<string, string> = {
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": "2022-11-28",
    "User-Agent": "AgentMux-Drone",
};

export const GITHUB_PRESETS: readonly GithubPreset[] = [
    {
        id: "runs",
        get label() { return t("githubPresets.runs.label"); },
        path: "/actions/runs?per_page=20",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.runs.hint");
        },
    },
    {
        id: "run",
        get label() { return t("githubPresets.run.label"); },
        path: "/actions/runs/{{trigger.run_id}}",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.run.hint");
        },
    },
    {
        id: "run-jobs",
        get label() { return t("githubPresets.run-jobs.label"); },
        path: "/actions/runs/{{trigger.run_id}}/jobs",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.run-jobs.hint");
        },
    },
    {
        id: "job-log-link",
        get label() { return t("githubPresets.job-log-link.label"); },
        path: "/actions/jobs/{{trigger.job_id}}/logs",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.job-log-link.hint");
        },
    },
    {
        id: "rerun-failed",
        get label() { return t("githubPresets.rerun-failed.label"); },
        path: "/actions/runs/{{trigger.run_id}}/rerun-failed-jobs",
        method: "POST",
        writes: true,
        get hint() {
            return t("githubPresets.rerun-failed.hint");
        },
    },
    {
        id: "pull",
        get label() { return t("githubPresets.pull.label"); },
        path: "/pulls/{{trigger.number}}",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.pull.hint");
        },
    },
    {
        id: "pulls-closed",
        get label() { return t("githubPresets.pulls-closed.label"); },
        path: "/pulls?state=closed&sort=updated&direction=desc&per_page=30",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.pulls-closed.hint");
        },
    },
    {
        id: "releases",
        get label() { return t("githubPresets.releases.label"); },
        path: "/releases?per_page=10",
        method: "GET",
        writes: false,
        get hint() {
            return t("githubPresets.releases.hint");
        },
    },
    {
        id: "comment",
        get label() { return t("githubPresets.comment.label"); },
        path: "/issues/{{trigger.number}}/comments",
        method: "POST",
        body: '{"body": "{{text | jsonstr}}"}',
        writes: true,
        get hint() {
            return t("githubPresets.comment.hint");
        },
    },
    {
        id: "merge",
        get label() { return t("githubPresets.merge.label"); },
        path: "/pulls/{{trigger.number}}/merge",
        method: "PUT",
        body: '{"merge_method": "squash"}',
        writes: true,
        get hint() {
            return t("githubPresets.merge.hint");
        },
    },
];

/** `owner/name`, as GitHub spells a repository; nothing else is let into a URL. */
const REPO = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

export function isGithubRepo(repo: string): boolean {
    const r = repo.trim();
    return REPO.test(r) && r !== "./." && !r.split("/").some((part) => part === "." || part === "..");
}

export function githubPresetById(id: string): GithubPreset | undefined {
    return GITHUB_PRESETS.find((p) => p.id === id);
}

/**
 * The node-data patch that fills an API node with a preset for `repo`. `null` for a repository that is not
 * `owner/name`. It leaves `auth` as the node has it: the credential is the person's to choose.
 */
export function githubPresetPatch(preset: GithubPreset, repo: string): Record<string, unknown> | null {
    if (!isGithubRepo(repo)) return null;
    return {
        method: preset.method,
        url: `${GITHUB_API}/repos/${repo.trim()}${preset.path}`,
        headers: { ...GITHUB_HEADERS, ...(preset.body ? { "Content-Type": "application/json" } : {}) },
        body: preset.body ?? "",
    };
}

/** The repository a node's URL already names, so the picker can start from it. */
export function githubRepoOf(url: string): string {
    const m = /^https:\/\/api\.github\.com\/repos\/([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)(?:[/?]|$)/.exec(url.trim());
    return m ? m[1] : "";
}

/** The words of the preset picker. Getters, so they follow the language. */
export const PRESET_TEXT = {
    get repoLabel() { return t("githubPresets.repoLabel"); },
    repoPlaceholder: "owner/name",
    get presetLabel() { return t("githubPresets.presetLabel"); },
    get fill() { return t("githubPresets.fill"); },
    get needRepo() { return t("githubPresets.needRepo"); },
    get writesNote() { return t("githubPresets.writesNote"); },
};

/** A preset's name in the list; a preset that changes something on GitHub says so. */
export function presetOptionLabel(g: Pick<GithubPreset, "label" | "writes">): string {
    return g.writes ? t("githubPresets.writesOption", { label: g.label }) : g.label;
}
