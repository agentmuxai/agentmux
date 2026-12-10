// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent types that can run a model at no charge through a model route, and which models. The facts are in
 * `free-route-models.json`, which a test in the gateway's catalog (`model_gateway/catalog.rs`) holds equal to the
 * catalog: a route, harness or free model that is added or dropped there fails that test until the file says so.
 * A sign-in's own free tier is not here; it is in `provider-access.ts`.
 */

import freeRoutes from "./free-route-models.json";
import type { AccessClaim } from "./provider-access";

export interface FreeRouteAccess {
    lead: string;
    models: AccessClaim;
    how: string;
    privacy: AccessClaim;
}

const MODELS_SOURCE = "https://openrouter.ai/api/v1/models";

/** What a free model through a route offers `provider`; null when its harness has none. */
export function freeRouteFor(provider: string): FreeRouteAccess | null {
    if (!freeRoutes.harnesses.includes((provider || "").toLowerCase()) || freeRoutes.models.length === 0) return null;
    return {
        lead: `Free models through ${freeRoutes.route}`,
        models: { text: `${freeRoutes.models.join(", ")}.`, source: MODELS_SOURCE, verifiedOn: freeRoutes.checkedOn },
        how: `Add an ${freeRoutes.keyLabel} to the Vault, then pick one in the pane's model menu. Requests are limited.`,
        privacy: {
            text: "Not private: a free model's provider may keep or train on what you send. A local model keeps it on your computer.",
            source: "https://openrouter.ai/docs/guides/privacy/logging",
            verifiedOn: "2026-12-10",
        },
    };
}
