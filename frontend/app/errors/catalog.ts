// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentMux error catalog — mirrors `agentmux-common::AgentMuxError`.
 *
 * The Rust enum is the source of truth for codes; this file maps each
 * stable code to a user-facing title, message renderer, and optional
 * recovery hint. Every entry MUST exist in both places.
 *
 * See `docs/specs/SPEC_ERROR_CATALOG_2026_05_17.md` for the full design.
 */

import { t } from "@/app/i18n/i18n";
import { keyForSystem } from "@/app/store/system-words";
import { getPlatform } from "@/util/platformutil";

interface ErrorEntry {
    /** Short headline rendered in the banner's bold first line. */
    title: string;
    /** Sentence-case description; receives the wire `details` object. */
    message: (details: Record<string, unknown>) => string;
    /** Italicized recovery hint under the message. Static string or a
     *  function of `details` for entries that need to surface
     *  payload-specific text (e.g. a system install command). */
    retry?: string | ((details: Record<string, unknown>) => string | undefined);
}

const noPath = (v: unknown): string => (typeof v === "string" && v ? v : t("errorCatalog.fallback.location"));
const str = (v: unknown, fallback = ""): string => (typeof v === "string" ? v : fallback);
const num = (v: unknown, fallback = 0): number => (typeof v === "number" ? v : fallback);

export const ERROR_CATALOG: Record<string, ErrorEntry> = {
    // ── Filesystem / I/O ────────────────────────────────────────────
    "AMX-IO-001": {
        get title() { return t("errorCatalog.io001.title"); },
        message: (d) => t("errorCatalog.io001.message", { path: noPath(d.path) }),
        get retry() { return t("errorCatalog.io001.retry"); },
    },
    "AMX-IO-002": {
        get title() { return t("errorCatalog.io002.title"); },
        message: (d) => t("errorCatalog.io002.message", { path: noPath(d.path) }),
        get retry() { return t("errorCatalog.io002.retry"); },
    },
    "AMX-IO-003": {
        get title() { return t("errorCatalog.io003.title"); },
        message: (d) => t("errorCatalog.io003.message", { path: noPath(d.path) }),
    },
    "AMX-IO-004": {
        get title() { return t("errorCatalog.io004.title"); },
        message: (d) => t("errorCatalog.io004.message", { path: noPath(d.path) }),
    },

    // ── Persistence ─────────────────────────────────────────────────
    "AMX-STORE-001": {
        get title() { return t("errorCatalog.store001.title"); },
        message: (d) => t("errorCatalog.store001.message", { from: String(num(d.from)), to: String(num(d.to)), reason: str(d.message, t("errorCatalog.unknownError")) }),
        get retry() { return t("errorCatalog.store001.retry"); },
    },
    "AMX-STORE-002": {
        get title() { return t("errorCatalog.store002.title"); },
        message: (d) => t("errorCatalog.store002.message", { item: str(d.oid, t("errorCatalog.fallback.thisItem")) }),
        get retry() { return t("errorCatalog.store002.retry"); },
    },

    // ── Provider CLI ────────────────────────────────────────────────
    "AMX-CLI-001": {
        get title() { return t("errorCatalog.cli001.title"); },
        message: (d) => t("errorCatalog.cli001.message", { provider: str(d.provider, t("errorCatalog.fallback.thisAgentStart")) }),
        get retry() { return t("errorCatalog.cli001.retry"); },
    },
    "AMX-CLI-002": {
        get title() { return t("errorCatalog.cli002.title"); },
        message: (d) => t("errorCatalog.cli002.message", { name: str(d.package, t("errorCatalog.fallback.thePackage")), reason: str(d.message, t("errorCatalog.unknownError")) }),
        get retry() { return t("errorCatalog.cli002.retry"); },
    },
    "AMX-CLI-003": {
        get title() { return t("errorCatalog.cli003.title"); },
        message: (d) =>
            t("errorCatalog.cli003.message", { provider: str(d.provider, t("errorCatalog.fallback.theCli")), path: str(d.expected_path, t("errorCatalog.fallback.installPath")) }),
        get retry() { return t("errorCatalog.cli003.retry"); },
    },
    "AMX-CLI-004": {
        get title() { return t("errorCatalog.cli004.title"); },
        message: (d) =>
            t("errorCatalog.cli004.message", { cli: str(d.cli, t("errorCatalog.fallback.theCli")), provider: str(d.provider, t("errorCatalog.fallback.thisAgent")) }),
        // Surface the platform-specific install command the provider
        // ships in its catalog entry (e.g. `pip install kimi-cli`)
        // so the user has a copy-pasteable next step.
        retry: (d) => {
            const hint = str(d.install_hint);
            return hint ? t("errorCatalog.cli004.retryHint", { hint }) : t("errorCatalog.cli004.retry");
        },
    },

    // ── Auth ────────────────────────────────────────────────────────
    "AMX-AUTH-001": {
        get title() { return t("errorCatalog.auth001.title"); },
        message: (d) => t("errorCatalog.auth001.message", { provider: str(d.provider, t("errorCatalog.fallback.thisProvider")) }),
        get retry() { return t("errorCatalog.auth001.retry"); },
    },
    "AMX-AUTH-002": {
        get title() { return t("errorCatalog.auth002.title"); },
        message: (d) => t("errorCatalog.auth002.message", { provider: str(d.provider, t("errorCatalog.fallback.login")), seconds: String(num(d.seconds, 300)) }),
        get retry() { return t("errorCatalog.auth002.retry"); },
    },

    // ── Network ─────────────────────────────────────────────────────
    "AMX-NET-001": {
        get title() { return t("errorCatalog.net001.title"); },
        message: (d) => {
            const status = typeof d.status === "number" ? ` (HTTP ${d.status})` : "";
            return t("errorCatalog.net001.message", { url: str(d.url, t("errorCatalog.fallback.theServer")), status, reason: str(d.message, t("errorCatalog.unknownError")) });
        },
        get retry() { return t("errorCatalog.net001.retry"); },
    },

    // ── Lifecycle ───────────────────────────────────────────────────
    "AMX-LIFECYCLE-001": {
        get title() { return t("errorCatalog.lifecycle001.title"); },
        message: (d) => t("errorCatalog.lifecycle001.message", { port: String(num(d.port)), reason: str(d.message, t("errorCatalog.unknownError")) }),
        get retry() { return t("errorCatalog.lifecycle001.retry"); },
    },
    "AMX-LIFECYCLE-002": {
        get title() { return t("errorCatalog.lifecycle002.title"); },
        message: (d) => t("errorCatalog.lifecycle002.message", { pid: String(num(d.pid)) }),
        get retry() { return t(keyForSystem(getPlatform(), "errorCatalog.lifecycle002.retry", { darwin: "errorCatalog.lifecycle002.retry.darwin" })); },
    },

    // ── Fallback ────────────────────────────────────────────────────
    "AMX-LEGACY": {
        get title() { return t("errorCatalog.legacy.title"); },
        message: (d) => str(d.message, t("errorCatalog.legacy.message")),
    },
};
