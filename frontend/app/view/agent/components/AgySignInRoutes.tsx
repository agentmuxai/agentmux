// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The create form's note for an Antigravity CLI agent: the three ways it can sign in, what each bills and where it is set.
 * AgentMux writes none of them for the person (a Vault key is named in the agent's environment, and the Google Cloud route
 * reads the credentials `gcloud` keeps on this computer), so the form says what to set rather than offering a half-made choice.
 */

import type { JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";

const ROUTES = ["google", "key", "cloud"] as const;

export function AgySignInRoutes(): JSX.Element {
    return (
        <div class="agent-create-form-field" role="group" aria-labelledby="create-agy-routes-label" data-testid="create-agy-routes">
            <span class="agent-create-form-label" id="create-agy-routes-label">
                {t("agentCreate.agyRoutes.label")}
            </span>
            <ul class="agent-create-form-note">
                {ROUTES.map((route) => (
                    <li data-testid={`create-agy-route-${route}`}>
                        <strong>{t(`agentCreate.agyRoutes.${route}.name`)}</strong>: {t(`agentCreate.agyRoutes.${route}.text`)}
                    </li>
                ))}
            </ul>
        </div>
    );
}
