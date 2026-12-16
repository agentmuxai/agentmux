// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";

/** The service's name as a person says it: "OpenAI", "Anthropic". */
export function keyServiceLabel(service: string): string {
    const known = t(`login.keyService.${service}`);
    return known.startsWith("login.keyService.") ? service : known;
}
