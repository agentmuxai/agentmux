// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Audit pane's sections, as its manifest declares them (audit.tsx); the instance adds each one's component
// (audit-instance.tsx). No components here, so a model or a link can import it without loading the pane.

import type { PaneSections } from "@/app/store/pane-sections";
import { t } from "@/app/i18n/i18n";

export const AUDIT_VIEW = "audit";
export type AuditSection = "events" | "conversations" | "typed" | "storage";

export const AUDIT_SECTIONS: PaneSections<AuditSection> = {
    default: "events",
    items: [
        { id: "events", get label() { return t("deeplinks.places.audit.events"); }, icon: "list-check", get tooltip() { return t("auditSections.eventsTip"); } },
        { id: "conversations", get label() { return t("deeplinks.places.audit.conversations"); }, icon: "users", get tooltip() { return t("auditSections.conversationsTip"); } },
        { id: "typed", get label() { return t("deeplinks.places.audit.typed"); }, icon: "keyboard", get tooltip() { return t("auditSections.typedTip"); } },
        { id: "storage", get label() { return t("deeplinks.places.audit.storage"); }, icon: "hard-drive", get tooltip() { return t("auditSections.storageTip"); } },
    ],
};
