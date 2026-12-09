// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AgentDefinition } from "@/app/store/rpc-api";
import { isContainerAgentType } from "@/util/runtime-kind";
import type { CreatedAgent } from "./AgentCreateForm";

/**
 * The new agent as the first launch reads it: the template, with what the form chose and the backend
 * persisted on the new row. The launch builds its environment from this record, so a field missing here
 * is missing from the first run. It must not carry the template's `slug` or `working_directory`: the
 * backend leaves them empty on the new row so per-agent values are derived server-side (#1011). The slug
 * is the one the backend gave the new row, not one derived from the name (#3573).
 */
export function createdAgentStub(template: AgentDefinition, created: CreatedAgent): AgentDefinition {
    return {
        ...template,
        id: created.definitionId,
        name: created.name,
        is_seeded: 0,
        parent_id: template.id,
        slug: created.slug,
        working_directory: "",
        // The runtime the user picked; the template is runtime-agnostic.
        agent_type: created.agentType,
        environment: isContainerAgentType(created.agentType) ? "docker" : "local",
        // The model server typed or picked in the form (a local model, a proxy); empty for none.
        model_vendor_base_url: created.modelVendorBaseUrl,
        // As the backend saves it: a server's model is the agent's own flag.
        provider_flags:
            created.modelVendorBaseUrl && created.model
                ? `${template.provider_flags ?? ""} --model ${created.model}`.trim()
                : template.provider_flags,
    };
}
