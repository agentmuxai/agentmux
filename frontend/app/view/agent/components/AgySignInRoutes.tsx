// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The create form's note for an Antigravity CLI agent: the three ways it can sign in, what each bills and where it is set.
 * AgentMux picks between agy's own sign-in and Google Cloud's credentials itself (`agy_signin` in srv), so the person sets no
 * variable for either; a Vault key is the one route the person names in the agent's environment.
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
