// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The agy mode picker copy. These are distinct access modes, not interchangeable sign-ins. */

import type { JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";

const MODES = ["google", "cloud", "key"] as const;

export function AgySignInRoutes(): JSX.Element {
    return (
        <div class="agent-create-form-field" role="group" aria-labelledby="create-agy-routes-label" data-testid="create-agy-routes">
            <span class="agent-create-form-label" id="create-agy-routes-label">{t("agentCreate.agyRoutes.label")}</span>
            <p class="agent-create-form-note">{t("agentCreate.agyRoutes.note")}</p>
            <ul class="agent-create-form-note">
                {MODES.map((mode) => (
                    <li data-testid={`create-agy-route-${mode}`}>
                        <strong>{t(`agentCreate.agyRoutes.${mode}.name`)}</strong>: {t(`agentCreate.agyRoutes.${mode}.text`)}
                    </li>
                ))}
            </ul>
        </div>
    );
}
