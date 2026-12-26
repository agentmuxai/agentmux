// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The skills AgentMux learned from finished tasks, in Memory → Skills
 * (docs/specs/SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10.md §8): a card each, and
 * in one's details where it stands, with Archive and Restore. Archiving asks first,
 * in place; nothing is deleted.
 */

import { createSignal, For, Show, type JSX } from "solid-js";
import type { LearnedSkillItem } from "@/types/rpc/LearnedSkillItem";
import type { LearnedSkillState } from "@/types/rpc/LearnedSkillState";
import type { SkillCatalogItem } from "@/types/rpc/SkillCatalogItem";
import { t } from "@/app/i18n/i18n";
import { Button, Card, CardGrid, ConfirmPanel, type PillTone, Pill } from "@/app/element/ui";
import { formatTimeAgo } from "@/util/format-time";
import type { SkillCatalogModel } from "./skill-model";
import { reachFacts, reachSentences } from "./skill-reach";

type Agent = { id: string; name: string; provider?: string };

function stateLabel(state: LearnedSkillState): string {
    switch (state) {
        case "stale":
            return t("skill.learned.stale");
        case "archived":
            return t("skill.learned.archived");
        case "pinned":
            return t("skill.learned.pinned");
        default:
            return t("skill.learned.active");
    }
}

const stateTone = (state: LearnedSkillState): PillTone => (state === "active" ? "ok" : state === "stale" ? "warn" : "neutral");

/**
 * Who has it, which agent it was learned from, how often and how lately it was used, and the tasks that taught it. Who has
 * it is the catalog's reach, which a person can change, worded by `reach`: short on a card, in sentences in the details.
 * Use is read only from what Claude writes, so for any other agent,
 * or more than one, no recorded use says nothing about whether it was used.
 */
export function learnedFacts(
    item: LearnedSkillItem,
    agents: Agent[],
    skill?: SkillCatalogItem,
    reach: (skill: SkillCatalogItem) => string[] = reachFacts,
): string[] {
    const learner = agents.find((a) => a.id === item.agent);
    const facts = [...(skill ? reach(skill) : []), t("skill.learned.from", { name: learner?.name ?? item.agent })];
    const oneAgent = !!skill && !skill.all_agents && !skill.new_agents && skill.bound_count === 1;
    if (item.last_used_ms !== null) {
        facts.push(t("skill.learned.used", { count: item.use_count, ago: formatTimeAgo(item.last_used_ms) }));
    } else {
        facts.push(oneAgent && learner?.provider === "claude" ? t("skill.learned.noUseSeen") : t("skill.learned.useNotMeasured"));
    }
    if (item.taught_by.length > 0) {
        facts.push(t("skill.learned.taughtBy", { tasks: item.taught_by.map((n) => `#${n}`).join(", ") }));
    }
    return facts;
}

/** The learned skills as cards. The caller leaves it out while there are none. */
export function SkillLearnedList(props: {
    items: LearnedSkillItem[];
    agents: Agent[];
    catalog: SkillCatalogItem[];
    onOpen: (id: string) => void;
}): JSX.Element {
    const inCatalog = (id: string) => props.catalog.find((skill) => skill.id === id);
    return (
        <>
            <span class="agent-primitive-modal-field-label">{t("skill.learned.title")}</span>
            <CardGrid
                ariaLabel={t("skill.learned.title")}
                items={props.items}
                keyOf={(item) => item.id}
                renderCard={(item) => (
                    <Card
                        class="skill-card"
                        icon={<i class="fa-solid fa-graduation-cap" />}
                        title={item.name}
                        subtitle={item.description || undefined}
                        meta={[
                            <Pill tone={stateTone(item.state)}>{stateLabel(item.state)}</Pill>,
                            ...learnedFacts(item, props.agents, inCatalog(item.id)).map((fact) => <span>{fact}</span>),
                        ]}
                        onSelect={() => props.onOpen(item.id)}
                    />
                )}
            />
        </>
    );
}

/** One learned skill's record, in its details. */
export function SkillLearnedDetail(props: { model: SkillCatalogModel; item: LearnedSkillItem }): JSX.Element {
    // The id asked about, not a flag: the details stay mounted while another skill is picked.
    const [asking, setAsking] = createSignal<string | null>(null);
    let asker: HTMLButtonElement | undefined;
    const archived = () => props.item.state === "archived";
    const inCatalog = () => props.model.skillsAtom().find((skill) => skill.id === props.item.id);
    return (
        <div class="skill-learned-record">
            <span class="agent-primitive-modal-field-label">{t("skill.learned.recordLabel")}</span>
            <p class="agent-primitive-modal-global-note">
                <Pill tone={stateTone(props.item.state)}>{stateLabel(props.item.state)}</Pill>{" "}
                {/* An archived skill is given to no one, whatever its switches say: the note below says so instead. */}
                <For each={learnedFacts(props.item, props.model.agentsAtom(), inCatalog(), archived() ? () => [] : reachSentences)}>
                    {(fact) => <span>{fact}. </span>}
                </For>
            </p>
            <Show when={archived()}>
                <p class="agent-primitive-modal-global-note">{t("skill.learned.archivedNote")}</p>
            </Show>
            <div class="agent-primitive-modal-actions">
                <Button
                    class="agent-primitive-modal-btn"
                    onClick={(e) => {
                        if (archived()) {
                            void props.model.setLearnedArchived(props.item.id, false);
                            return;
                        }
                        asker = e.currentTarget;
                        setAsking(props.item.id);
                    }}
                >
                    {archived() ? t("skill.learned.restore") : t("skill.learned.archive")}
                </Button>
            </div>
            <Show when={!archived() && asking() === props.item.id}>
                <ConfirmPanel
                    title={t("skill.learned.archiveTitle", { name: props.item.name })}
                    confirmLabel={t("skill.learned.archiveConfirm")}
                    cancelLabel={t("skill.manager.cancel")}
                    // Nothing is permitted here: the person confirms their own action.
                    promptClass="confirm"
                    onConfirm={async () => {
                        await props.model.setLearnedArchived(props.item.id, true);
                        setAsking(null);
                    }}
                    onCancel={() => {
                        setAsking(null);
                        asker?.focus();
                    }}
                >
                    {t("skill.learned.archiveBody")}
                </ConfirmPanel>
            </Show>
        </div>
    );
}
