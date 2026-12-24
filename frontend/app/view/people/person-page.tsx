// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A person's page: who they are and how they reach you, what you share with them (each row revoked with one click and an
// Undo), the agents of yours they may message, and Rename, Merge and Remove. Remove and Merge ask in a panel inside the
// page, never over the window.

import { createEffect, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";
import { Button, ConfirmPanel, EmptyState, Select, TextInput } from "@/app/element/ui";
import { UiIcon } from "@/app/element/ui/shared";
import { t } from "@/app/i18n/i18n";
import { agentDisplayName, followAgentNames } from "@/app/store/agent-names";
import { chatConversations } from "../chat/chat-store";
import { personName, type Person, type Share, type ShareKind, type ShareMode } from "./people-model";
import { Face, TrustChips } from "./people-section";
import { registeredPersonShareAction, type PeopleSectionHost } from "./people-sections";
import {
    clearNotice,
    detailFailedFor,
    detailOf,
    loadDetail,
    lastMerge,
    mergePeople,
    peopleList,
    peopleNotice,
    peopleStatus,
    personById,
    removePerson,
    renamePerson,
    retainPeople,
    revokeShare,
    shareRows,
    undoMerge,
    undoRevoke,
} from "./people-store";

const KIND_ICON: Record<ShareKind, string> = {
    kanban_board: "table-columns",
    audit_agents: "list-check",
    editor_path: "pen-to-square",
    atlas: "diagram-project",
    agent_message: "comments",
};

function kindLabel(kind: ShareKind): string {
    switch (kind) {
        case "kanban_board":
            return t("people.kind.kanbanBoard");
        case "audit_agents":
            return t("people.kind.auditAgents");
        case "editor_path":
            return t("people.kind.editorPath");
        case "atlas":
            return t("people.kind.atlas");
        case "agent_message":
            return t("people.kind.agentMessage");
    }
}

function modeLabel(mode: ShareMode): string {
    switch (mode) {
        case "read":
            return t("people.mode.read");
        case "write":
            return t("people.mode.write");
        case "co-edit":
            return t("people.mode.coedit");
        case "message":
            return t("people.mode.message");
    }
}

/** What a share names: the agent for an agent share, the path for a file, everything for the whole Atlas, else the reference. */
export function shareTarget(share: Pick<Share, "kind" | "ref">): string {
    if (share.kind === "atlas" && share.ref === "*") return t("people.share.everything");
    if (share.kind === "agent_message") return agentDisplayName(share.ref);
    if (share.kind === "audit_agents") return share.ref.split(",").map((r) => agentDisplayName(r.trim())).join(", ");
    return share.ref;
}

function ShareRow(props: { personId: string; host: PeopleSectionHost; share: Share; revoked: boolean }): JSX.Element {
    const revoke = async () => {
        if ((await revokeShare(props.personId, props.share)) === "stale") props.host.clearPerson();
    };
    return (
        <li class="person-share" classList={{ "person-share--revoked": props.revoked }}>
            <Show
                when={!props.revoked}
                fallback={
                    <>
                        <span class="person-share-text">{t("people.share.revoked", { what: shareTarget(props.share) })}</span>
                        <Button density="compact" icon="rotate-left" onClick={() => undoRevoke(props.personId, props.share)}>
                            {t("people.share.undo")}
                        </Button>
                    </>
                }
            >
                <UiIcon name={KIND_ICON[props.share.kind]} />
                <span class="person-share-text">
                    <span class="person-share-kind">{kindLabel(props.share.kind)}</span> {shareTarget(props.share)}
                </span>
                <span class="person-share-mode">{modeLabel(props.share.mode)}</span>
                <Button density="compact" tone="quiet" onClick={() => void revoke()}>
                    {t("people.share.revoke")}
                </Button>
            </Show>
        </li>
    );
}

function SharesBlock(props: { personId: string; host: PeopleSectionHost }): JSX.Element {
    const rows = () => shareRows(props.personId);
    return (
        <section class="person-block" aria-labelledby="person-shares-h">
            <header class="person-block-head">
                <h3 id="person-shares-h">{t("people.page.youShare", { name: personName(personById(props.personId) ?? { name: "", nickname: "" }) })}</h3>
                <Show when={registeredPersonShareAction()}>{(action) => action()(props.personId)}</Show>
            </header>
            <Show when={rows().length > 0} fallback={<p class="person-none">{t("people.page.nothingShared")}</p>}>
                <ul class="person-shares">
                    <For each={rows()}>{(row) => <ShareRow personId={props.personId} host={props.host} share={row.share} revoked={row.revoked} />}</For>
                </ul>
            </Show>
        </section>
    );
}

function AgentsBlock(props: { agents: string[] }): JSX.Element {
    return (
        <section class="person-block" aria-labelledby="person-agents-h">
            <header class="person-block-head">
                <h3 id="person-agents-h">{t("people.page.agents")}</h3>
            </header>
            <Show when={props.agents.length > 0} fallback={<p class="person-none">{t("people.page.noAgents")}</p>}>
                <p class="person-agents">{props.agents.map((uid) => agentDisplayName(uid)).join(" · ")}</p>
            </Show>
        </section>
    );
}

/** Your own name for them, edited in place. */
function RenameField(props: { person: Person; host: PeopleSectionHost; onDone: () => void }): JSX.Element {
    const [text, setText] = createSignal(props.person.nickname);
    const save = async () => {
        const outcome = await renamePerson(props.person.person_id, text());
        if (outcome === "done") props.onDone();
        if (outcome === "stale") props.host.clearPerson();
    };
    return (
        <form
            class="person-rename"
            onSubmit={(e) => {
                e.preventDefault();
                void save();
            }}
            onKeyDown={(e) => {
                if (e.key === "Escape") {
                    e.stopPropagation();
                    props.onDone();
                }
            }}
        >
            <TextInput
                density="compact"
                autofocus
                aria-label={t("people.rename.label")}
                placeholder={props.person.name}
                value={text()}
                onInput={(e) => setText(e.currentTarget.value)}
            />
            <Button type="submit" tone="accent" density="compact">
                {t("people.rename.save")}
            </Button>
            <Button density="compact" onClick={props.onDone}>
                {t("people.cancel")}
            </Button>
        </form>
    );
}

type Panel = "rename" | "merge" | "remove" | null;

/** Merge asks which entry to fold this one into, then confirms; the page of the entry it joins takes its place. */
function MergePanel(props: { person: Person; host: PeopleSectionHost; onClose: () => void }): JSX.Element {
    const [into, setInto] = createSignal("");
    const others = () => peopleList().filter((p) => p.person_id !== props.person.person_id);
    const target = () => personById(into() || null);
    return (
        <div class="person-panel">
            <div class="person-pick">
                <span class="person-pick-title">{t("people.merge.pick")}</span>
                <Select
                    ariaLabel={t("people.merge.pick")}
                    value={into()}
                    onChange={setInto}
                    options={[{ value: "", label: t("people.merge.choose") }, ...others().map((p) => ({ value: p.person_id, label: personName(p) }))]}
                />
                <Show when={!target()}>
                    <div class="person-pick-actions">
                        <Button density="compact" onClick={props.onClose}>
                            {t("people.cancel")}
                        </Button>
                    </div>
                </Show>
            </div>
            <Show when={target()}>
                {(chosen) => (
                    <ConfirmPanel
                        title={t("people.merge.title", { from: personName(props.person), into: personName(chosen()) })}
                        confirmLabel={t("people.merge.confirm")}
                        cancelLabel={t("people.cancel")}
                        onCancel={props.onClose}
                        onConfirm={async () => {
                            const into = chosen().person_id;
                            const outcome = await mergePeople(props.person.person_id, into);
                            if (outcome === "done") props.host.selectPerson(into);
                            if (outcome === "stale") props.host.clearPerson();
                        }}
                    >
                        {t("people.merge.body", { from: personName(props.person), into: personName(chosen()) })}
                    </ConfirmPanel>
                )}
            </Show>
        </div>
    );
}

function RemovePanel(props: { person: Person; host: PeopleSectionHost; onClose: () => void }): JSX.Element {
    return (
        <ConfirmPanel
            destructive
            title={t("people.remove.title", { name: personName(props.person) })}
            confirmLabel={t("people.remove.confirm")}
            cancelLabel={t("people.cancel")}
            onCancel={props.onClose}
            onConfirm={async () => {
                if ((await removePerson(props.person.person_id)) !== "failed") props.host.clearPerson();
            }}
        >
            {t("people.remove.body")}
        </ConfirmPanel>
    );
}

function Notices(props: { personId: string }): JSX.Element {
    return (
        <>
            <Show when={lastMerge()?.into === props.personId ? lastMerge() : null}>
                {(m) => (
                    <p class="person-notice" role="status">
                        {t("people.merge.done", { name: m().name })}
                        <Button density="compact" icon="rotate-left" onClick={() => undoMerge()}>
                            {t("people.share.undo")}
                        </Button>
                    </p>
                )}
            </Show>
            <Show when={peopleNotice()}>
                {(text) => (
                    <p class="person-notice person-notice--error" role="alert">
                        {text()}
                        <Button density="compact" tone="quiet" onClick={clearNotice}>
                            {t("people.dismiss")}
                        </Button>
                    </p>
                )}
            </Show>
        </>
    );
}

function PageHeader(props: { person: Person; host: PeopleSectionHost; renaming: boolean; onDoneRenaming: () => void }): JSX.Element {
    // A direct message with them, when there is one: starting one is Chat's.
    const dm = () => chatConversations().find((c) => c.kind === "dm" && c.members.some((m) => m.principal.kind === "person" && m.principal.id === props.person.person_id));
    return (
        <header class="person-head">
            <Face person={props.person} />
            <div class="person-head-text">
                <Show when={!props.renaming} fallback={<RenameField person={props.person} host={props.host} onDone={props.onDoneRenaming} />}>
                    <h2 class="person-name">{personName(props.person)}</h2>
                    <Show when={props.person.nickname.trim() && props.person.name !== props.person.nickname}>
                        <span class="person-claimed">{t("people.page.claimed", { name: props.person.name })}</span>
                    </Show>
                </Show>
                <span class="person-chips">
                    <TrustChips person={props.person} />
                </span>
            </div>
            <Show when={dm()}>
                {(c) => (
                    <Button tone="accent" icon="comment" onClick={() => props.host.selectConversation(c().id)}>
                        {t("people.page.message")}
                    </Button>
                )}
            </Show>
        </header>
    );
}

function Manage(props: { person: Person; host: PeopleSectionHost; panel: Panel; setPanel: (p: Panel) => void }): JSX.Element {
    const close = () => props.setPanel(null);
    return (
        <footer class="person-manage">
            <div class="person-manage-buttons">
                <Button variant="link" onClick={() => props.setPanel("rename")}>{t("people.page.rename")}</Button>
                <Button variant="link" onClick={() => props.setPanel("merge")}>{t("people.page.merge")}</Button>
                <Button variant="link" onClick={() => props.setPanel("remove")}>{t("people.page.remove")}</Button>
            </div>
            <Show when={props.panel === "merge"}>
                <MergePanel person={props.person} host={props.host} onClose={close} />
            </Show>
            <Show when={props.panel === "remove"}>
                <RemovePanel person={props.person} host={props.host} onClose={close} />
            </Show>
        </footer>
    );
}

/** The page of one person. It reads what they share on opening and again when the store says it changed. */
export function PersonPageView(props: { person: string; host: PeopleSectionHost }): JSX.Element {
    followAgentNames();
    // The page holds the store itself: in a narrow pane the rail (and its section) is not on screen while a page is.
    onCleanup(retainPeople());
    const [panel, setPanel] = createSignal<Panel>(null);
    createEffect(on(() => props.person, (id) => void loadDetail(id)));
    const person = () => detailOf(props.person)?.person ?? personById(props.person);
    return (
        <div class="person-page">
            <Show
                when={person()}
                fallback={
                    <EmptyState variant="fill" icon={detailFailedFor(props.person) || peopleStatus() === "ready" ? "user-slash" : undefined} loading={!detailFailedFor(props.person) && peopleStatus() !== "ready"}>
                        {detailFailedFor(props.person) || peopleStatus() === "ready" ? t("people.page.gone") : t("people.loading")}
                    </EmptyState>
                }
            >
                {(p) => (
                    <>
                        <PageHeader person={p()} host={props.host} renaming={panel() === "rename"} onDoneRenaming={() => setPanel(null)} />
                        <Notices personId={props.person} />
                        <SharesBlock personId={props.person} host={props.host} />
                        <AgentsBlock agents={detailOf(props.person)?.agents ?? []} />
                        <Manage person={p()} host={props.host} panel={panel()} setPanel={setPanel} />
                    </>
                )}
            </Show>
        </div>
    );
}
