// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The parts of the agent picker (AgentPicker.tsx lays them out): the empty state, the My Agents tier, the New Agent
// templates tier, the launch notices, the template menu, and the loading cover shared by both branches.

import { retiredProviderReason } from "@/app/view/agent/providers/retired-providers";
import { PaneLoadingCover } from "@/app/element/PaneLoadingCover";
import { CardGrid } from "@/app/element/ui/CardGrid";
import { CopyErrorButton } from "@/app/errors/CopyErrorButton";
import { formatErrorReport } from "@/app/errors/error-report";
import { Menu } from "@/app/element/ui";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { MENU_ICON } from "@/app/util/menu-icons";
import { writeText as clipboardWriteText } from "@/util/clipboard";
import { For, onMount, Show, type JSX } from "solid-js";
import { srvOnWindows } from "@/app/store/srv-info";
import { museSandboxSetupNeeded, refreshMuseSandbox } from "../defaults/muse-sandbox-store";
import { isAgentInstalling } from "../install-sessions";
import { FirstStartLink } from "../../start/FirstStartLink";
import { AgentCard } from "./AgentCard";
import { AgentCardFilters } from "./AgentCardFilters";
import { AgentCreatePanel } from "./AgentCreatePanel";
import { AgentPickerFilterBar } from "./AgentPickerFilterBar";
import { SharedFolderPanel } from "./SharedFolderPanel";
import { HiddenTemplatesSection } from "./HiddenTemplatesSection";
import { RetiredAgentsSection } from "./RetiredAgentsSection";
import { MyAgentsList } from "./MyAgentsList";
import { omarchyTags, type OmarchyDefaultNote, type OmarchyEntry } from "./agent-picker-omarchy";
import { outsideLines } from "./agent-picker-outside";
import { createComputerChipName } from "./my-agents-computer-live";
import type { AgentPickerProps, AgentPickerState } from "./agent-picker-state";

/** The intro above the harness cards. The words are the operator-approved draft: short
 * paragraphs and lists, with the important words in bold. What AgentMux does outside its
 * folders is listed per system (agent-picker-outside.ts). */
const TemplatesIntro = (): JSX.Element => (
    <div class="agent-picker-templates-intro">
        <div data-testid="agent-templates-hint">
            <p>
                <Rich k="agentPicker.templates.intro.factory" />
            </p>
            <ul>
                <li>
                    <Rich k="agentPicker.templates.intro.harness" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.model" />
                </li>
            </ul>
        </div>
        <div data-testid="agent-templates-roles">
            <p>
                <Rich k="agentPicker.templates.intro.operator" />
            </p>
            <ul>
                <li>
                    <Rich k="agentPicker.templates.intro.foreman" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.leader" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.worker" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.specialist" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.tester" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.steward" />
                </li>
            </ul>
            <p>
                <Rich k="agentPicker.templates.intro.askForeman" />
            </p>
            <p>
                <Rich k="agentPicker.templates.intro.direct" />
            </p>
        </div>
        <div data-testid="agent-templates-managed-note">
            <p>
                <Rich k="agentPicker.templates.intro.ownCopy" />
            </p>
            <p>
                <Rich k="agentPicker.templates.intro.login" />
            </p>
            <p>
                <Rich k="agentPicker.templates.intro.files" />
                <Show when={outsideLines().length > 0}>
                    {" "}
                    <Rich k="agentPicker.templates.intro.filesOutside" />
                </Show>
            </p>
            <Show when={outsideLines().length > 0}>
                <ul data-testid="agent-templates-outside">
                    <For each={outsideLines()}>
                        {(k) => (
                            <li>
                                <Rich k={k} />
                            </li>
                        )}
                    </For>
                </ul>
            </Show>
            <p>
                <Rich k="agentPicker.templates.intro.agents" />
            </p>
            <ul>
                <li>
                    <Rich k="agentPicker.templates.intro.native" />
                </li>
                <li>
                    <Rich k="agentPicker.templates.intro.container" />
                </li>
            </ul>
        </div>
    </div>
);

/** Shared between both branches (fallback and real content) — see agent-picker-readiness.ts for why a single
 *  combined overlay replaced each branch's previous independent partial reflow. */
function PickerOverlay(part: { s: AgentPickerState }): JSX.Element {
    return <PaneLoadingCover phase={part.s.pickerReadiness.phase} />;
}

/** No agent definitions: the empty state once they have loaded, and the cover. */
export function EmptyPicker(part: { s: AgentPickerState }): JSX.Element {
    const { s } = part;
    const { zoomFactor, definitionsLoading } = s;
    return (
        <div class="agent-view" style={{ zoom: zoomFactor() }}>
            <Show when={!definitionsLoading()}>
                <div class="agent-picker-empty">
                    <div class="agent-picker-empty-icon">{"\u2726"}</div>
                    <div class="agent-picker-empty-title">{t("agentPicker.empty.title")}</div>
                    <div class="agent-picker-empty-desc">
                        {t("agentPicker.empty.desc")}
                    </div>
                </div>
            </Show>
            <PickerOverlay s={s} />
        </div>
    );
}

/** The user's own agents: the filter bar and the list. */
function MyAgentsTier(part: { s: AgentPickerState; props: AgentPickerProps }): JSX.Element {
    const { s, props } = part;
    const { launch, filterQuery, setFilterQuery, sortBy, setSortBy, openDefinitions, openLocations, resolveOpenDefinitions, readiness } = s;
    const computerName = createComputerChipName();
    return (
        <>
            {/* Two-tier picker — Phase 1 (SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md).
                Top: user-owned agents from
                `ListRecentSessionsCommand` with their
                current Option E session state.
                Bottom: seeded templates, click = open its
                panel below the card's row. */}
            <AgentPickerFilterBar
                value={filterQuery}
                onInput={setFilterQuery}
                onClear={() => setFilterQuery("")}
                sortBy={sortBy}
                onSortChange={setSortBy}
            />
            <MyAgentsList
                nameFilter={filterQuery}
                paneBlockId={props.model.blockId}
                sortBy={sortBy}
                onReattach={launch.handleReattach}
                runtimeOf={launch.runtimeOf}
                computerName={computerName}
                onAttach={launch.handleAttach}
                openDefinitions={openDefinitions}
                openLocations={openLocations}
                resolveOpenDefinitions={resolveOpenDefinitions}
                onFork={launch.handleFork}
                onSwitchToExisting={launch.handleSwitchToExisting}
                onFirstLoad={() => readiness.setMyAgentsLoaded(true)}
                onViewHistory={launch.handleViewHistory}
            />
        </>
    );
}

/** The New Agent tier: the harness cards, with a card's panel opening below its row. */
function TemplatesTier(part: { s: AgentPickerState; props: AgentPickerProps }): JSX.Element {
    const { s, props } = part;
    const { templates } = s;
    return (
        <>
            <div class="agent-picker-templates-header" data-testid="agent-templates-header">
                <span>{t("agentPicker.templates.header")}</span>
            </div>
            <TemplatesIntro />
            <AgentCardFilters
                cards={templates.filterableCards()}
                selected={templates.cardFilters()}
                onChange={templates.setCardFilters}
                shown={templates.shownTemplates().length}
                installedKnown={templates.installedKnown()}
                disabled={!!templates.openTemplate()}
            />
            <div data-testid="agent-templates-list">
                <TemplateGrid s={s} props={props} items={templates.shownTemplates()} />
            </div>
        </>
    );
}

/** The panel that opens below a harness card, whichever list the card is in. */
function createPanelFor(s: AgentPickerState, agent: AgentDefinition, cliSource?: "system"): JSX.Element {
    const { templates, launch, install, prereqs } = s;
    return (
        <AgentCreatePanel
            template={agent}
            draft={templates.draftFor(agent, cliSource === "system" ? "omarchy" : null)}
            // The Omarchy group's agent runs the copy already on this computer, found on PATH: there is nothing to install.
            installed={cliSource === "system" ? true : install.installState()[agent.id]}
            cliSource={cliSource}
            probePrereqs={(fresh) => prereqs.prereqsFor(agent, fresh)}
            recheckInstalled={() => install.recheckInstalled(agent)}
            onCreated={(created) => launch.launchCreated(agent, created)}
            onClose={templates.closePanel}
            onBusyChange={templates.setPanelBusy}
        />
    );
}

/** The cards of a list, a card's panel opening below its row (Pattern P1, SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md §5.7). */
function TemplateGrid(part: {
    s: AgentPickerState;
    props: AgentPickerProps;
    items: AgentDefinition[];
}): JSX.Element {
    const { s, props } = part;
    const { templates, launch, install } = s;
    const museSetupNeeded = (agent: AgentDefinition) =>
        agent.provider === "muse" && install.installState()[agent.id] === true && museSandboxSetupNeeded();
    onMount(() => {
        if (srvOnWindows() && part.items.some((agent) => agent.provider === "muse")) void refreshMuseSandbox();
    });
    return (
        <CardGrid
            class="agent-picker-list"
            ariaLabel={t("agentPicker.templates.gridLabel")}
            items={part.items}
            keyOf={(agent) => agent.id}
            minCardWidth={240}
            selectedKey={templates.openGroup() === null ? templates.openTemplate() : null}
            onClose={templates.closePanel}
            renderCard={(agent) => (
                <AgentCard
                    agent={agent}
                    // On Omarchy, a harness the group also lists says which copy this card is: AgentMux's own.
                    titleSuffix={s.omarchy.providers().has(agent.provider) ? t("agentPicker.omarchy.agentmuxSuffix") : undefined}
                    launching={launch.launching() === agent.id}
                    disabled={launch.busy() || !!retiredProviderReason(agent.provider)}
                    unavailable={retiredProviderReason(agent.provider)}
                    installed={retiredProviderReason(agent.provider) ? undefined : install.installState()[agent.id]}
                    installing={
                        install.installState()[agent.id] === false &&
                        isAgentInstalling(install.providerOfAgent.get(agent.id) ?? "")
                    }
                    expanded={templates.openGroup() === null && templates.openTemplate() === agent.id}
                    drift={install.driftState()[agent.id]}
                    setupNeeded={museSetupNeeded(agent) || undefined}
                    onLaunch={templates.handleTemplateSelect}
                    // Right-click → Hide template. Only
                    // template cards; my-agent rows live in
                    // MyAgentsList.
                    onContextMenu={templates.handleTemplateContextMenu}
                    // Templates have no session zone: no
                    // "+ New" pill.
                    hasCurrentSession={false}
                    // The first card is the picker's default choice, unless the person's Omarchy default has a card above.
                    defaultFocus={part.items[0]?.id === agent.id && !s.omarchy.defaultEntry()}
                    blockId={props.model.blockId}
                />
            )}
            renderDetail={(agent) => createPanelFor(s, agent)}
        />
    );
}

/** One Omarchy agent: a card for the harness, which runs the copy already on this computer. */
function OmarchyCard(part: { s: AgentPickerState; props: AgentPickerProps; entry: OmarchyEntry }): JSX.Element {
    const { s, props, entry } = part;
    const { templates, launch } = s;
    const agent = entry.template;
    // Omarchy has it, but AgentMux's own command for the harness is not on PATH, so there is no copy it could run.
    const cannotRun = () => (entry.omarchy.runsFromPath ? undefined : t("agentPicker.omarchy.cantRunCopy"));
    return (
        <AgentCard
            agent={agent}
            titleSuffix={t("agentPicker.omarchy.suffix")}
            extraTags={omarchyTags(entry.omarchy)}
            launching={launch.launching() === agent.id}
            disabled={launch.busy() || !!retiredProviderReason(agent.provider) || !entry.omarchy.runsFromPath}
            unavailable={retiredProviderReason(agent.provider) ?? cannotRun()}
            // Found on PATH, so no install ribbon: the card never offers AgentMux's own copy.
            installed={undefined}
            expanded={templates.openGroup() === "omarchy" && templates.openTemplate() === agent.id}
            onLaunch={(a, evt) => templates.handleTemplateSelect(a, evt, "omarchy")}
            hasCurrentSession={false}
            // The person's Omarchy default takes the keyboard, so Enter starts it.
            defaultFocus={s.omarchy.defaultEntry()?.omarchy.id === entry.omarchy.id}
            blockId={props.model.blockId}
        />
    );
}

/** What the Omarchy group says when the person's default agent is not one of its cards. */
function defaultNoteText(note: OmarchyDefaultNote): string {
    return note.kind === "none" ? t("agentPicker.omarchy.noDefault") : t("agentPicker.omarchy.unsupportedDefault", { name: note.name });
}

/** The Omarchy group: the agents Omarchy installed that AgentMux can run. Absent unless Omarchy is here. */
function OmarchyTier(part: { s: AgentPickerState; props: AgentPickerProps }): JSX.Element {
    const { s, props } = part;
    const { templates, omarchy } = s;
    const openKey = () =>
        templates.openGroup() === "omarchy"
            ? (omarchy.entries().find((e) => e.template.id === templates.openTemplate())?.omarchy.id ?? null)
            : null;
    return (
        <Show when={omarchy.entries().length > 0}>
            <div class="agent-picker-templates-header" data-testid="agent-omarchy-header">
                <span>
                    {omarchy.version()
                        ? t("agentPicker.omarchy.headerVersion", { version: omarchy.version() as string })
                        : t("agentPicker.omarchy.header")}
                </span>
            </div>
            <p class="agent-picker-templates-hint" data-testid="agent-omarchy-hint">
                {t("agentPicker.omarchy.hint")}
            </p>
            <Show when={omarchy.defaultNote()}>
                {(note) => (
                    <p class="agent-picker-templates-hint" data-testid="agent-omarchy-default-note">
                        {defaultNoteText(note())}
                    </p>
                )}
            </Show>
            <div data-testid="agent-omarchy-list">
                <CardGrid
                    class="agent-picker-list"
                    ariaLabel={t("agentPicker.omarchy.gridLabel")}
                    items={omarchy.entries()}
                    keyOf={(entry) => entry.omarchy.id}
                    minCardWidth={240}
                    selectedKey={openKey()}
                    onClose={templates.closePanel}
                    renderCard={(entry) => <OmarchyCard s={s} props={props} entry={entry} />}
                    renderDetail={(entry) => createPanelFor(s, entry.template, "system")}
                />
            </div>
        </Show>
    );
}

/** A launch that aborted, a launch held for the person, and the Node.js notice. */
function LaunchNotices(part: { s: AgentPickerState }): JSX.Element {
    const { launch } = part.s;
    return (
        <>
            <Show when={launch.sharedFolder()}>
                {(ask) => (
                    <SharedFolderPanel
                        hostName={ask().hostName}
                        overlaps={ask().overlaps}
                        busy={launch.busy()}
                        onGoAhead={() => void launch.goAheadWithSharedFolderAsk()}
                        onKeepApart={() => launch.keepSharedFolderApart()}
                    />
                )}
            </Show>
            <Show when={launch.launchError()}>
                <div class="agent-nodejs-notice">
                    <div class="nodejs-notice-icon">
                        <i class="fa-solid fa-circle-exclamation" />
                    </div>
                    <div class="nodejs-notice-content">
                        <div class="nodejs-notice-title">{t("agentPicker.notices.launchAborted")}</div>
                        <div class="nodejs-notice-text">{launch.launchError()}</div>
                    </div>
                    {/* SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md surface 6 — no existing action row here, so an inline icon. */}
                    <CopyErrorButton
                        variant="icon"
                        className="agent-nodejs-notice-copy"
                        report={() =>
                            formatErrorReport({ title: t("agentPicker.notices.launchAborted"), message: launch.launchError() ?? "" })
                        }
                    />
                </div>
            </Show>
            <Show when={launch.nodejsError()}>
                <div class="agent-nodejs-notice">
                    <div class="nodejs-notice-icon">
                        <i class="fa-solid fa-circle-exclamation" />
                    </div>
                    <div class="nodejs-notice-content">
                        <div class="nodejs-notice-title">{t("agentPicker.notices.nodeRequired")}</div>
                        <div class="nodejs-notice-text">{launch.nodejsError()}</div>
                        <div class="nodejs-notice-hint">
                            {t("agentPicker.notices.nodeHint")}
                        </div>
                    </div>
                </div>
            </Show>
        </>
    );
}

/** Right-click on a template card: Hide template. */
function TemplateMenu(part: { s: AgentPickerState }): JSX.Element {
    const { templates } = part.s;
    return (
        <Show when={templates.templateMenu()} keyed>
            {(m) => (
                <Menu
                    anchor={{ x: m.x, y: m.y }}
                    aria-label={t("agentPicker.menu.label")}
                    items={[
                        ...(m.selected.trim()
                            ? [{ label: t("blockFrame.copy"), icon: MENU_ICON.copy, onSelect: () => void clipboardWriteText(m.selected) }]
                            : []),
                        {
                            label: t("agentPicker.menu.hide", { name: m.agent.name || m.agent.slug || m.agent.id }),
                            icon: MENU_ICON.hide,
                            onSelect: () => templates.hideTemplate(m.agent),
                        },
                    ]}
                    onClose={() => templates.setTemplateMenu(null)}
                />
            )}
        </Show>
    );
}

/** The picker with agents: the two tiers, the hidden templates, the notices, the cover and the menu. */
export function PickerContent(part: { s: AgentPickerState; props: AgentPickerProps }): JSX.Element {
    const { s } = part;
    return (
        <div class="agent-view" style={{ zoom: s.zoomFactor() }}>
            <div class="agent-picker">
                <FirstStartLink blockId={part.props.model.blockId} agents={s.agents()} />
                <MyAgentsTier s={s} props={part.props} />
                {/* Lost agents sit right under My Agents: a countdown asks for a look, so it is not left below the template cards. */}
                <RetiredAgentsSection />
                <OmarchyTier s={s} props={part.props} />
                <TemplatesTier s={s} props={part.props} />
                {/* Phase 2 (Q2 Decision Y): collapsible
                    "Hidden templates" section, lazy-loaded so
                    it doesn't add work when no templates are
                    hidden. Sits under the templates tier so
                    hide + unhide live in the same surface
                    (CLAUDE.md notes that the AgentMux logo menu's
                    Settings entry just opens settings.json,
                    so there's no separate settings panel to
                    host this in). */}
                <HiddenTemplatesSection />

                <LaunchNotices s={s} />
            </div>
            <PickerOverlay s={s} />
            <TemplateMenu s={s} />
        </div>
    );
}
