// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Move in pane's map of the person's work: one row per domain, with its evidence and its edits. */

import { t } from "@/app/i18n/i18n";
import { Button, Tag, TextInput } from "@/app/element/ui";
import { createSignal, For, Show, type JSX } from "solid-js";

export type DomainSession = {
    tool: string;
    sessionId: string;
    path: string;
    cwd: string | null;
    startedMs: number | null;
    endedMs: number | null;
    messages: number;
};

/** One group of the person's work, with the evidence that decided it (§8). */
export type Domain = {
    id: string;
    name: string;
    key: string;
    folders: string[];
    sessions: DomainSession[];
    firstMs: number | null;
    lastMs: number | null;
    confidence: "clear" | "mixed" | "weak";
    private: boolean;
    skipped: boolean;
};

export type DomainState = { version: number; planId: string; updatedMs: number; domains: Domain[] };

/** An edit the person makes to the map. */
export type DomainEdit =
    | { op: "rename"; id: string; name: string }
    | { op: "private"; id: string; value: boolean }
    | { op: "skip"; id: string; value: boolean }
    | { op: "merge"; from: string; into: string }
    | { op: "move"; tool: string; session_id: string; to: string }
    | { op: "split"; id: string; name: string; sessions: DomainSession[] }
    | { op: "add"; name: string };

/** A stamp as the date only: the inventory's ranges are day precision. */
export function formatDay(ms: number | null): string {
    if (ms == null || !Number.isFinite(ms)) return "—";
    return new Date(ms).toISOString().slice(0, 10);
}

/** The tag colour for how sure a grouping is. */
function confidenceTone(confidence: string): "ok" | "warn" | "neutral" {
    if (confidence === "clear") return "ok";
    if (confidence === "mixed") return "warn";
    return "neutral";
}

/** The private folder holding one of an open domain's folders, if any: new sessions there are held. */
function privateAbove(domain: Domain, all: Domain[]): string | null {
    if (domain.private || domain.skipped) return null;
    const inside = (folder: string, above: string) =>
        folder === above || folder.startsWith(above.endsWith("/") ? above : `${above}/`);
    const closed = all.filter((d) => d.private).flatMap((d) => d.folders);
    return closed.find((above) => domain.folders.some((folder) => inside(folder, above))) ?? null;
}

/** The map: one row per domain, with the evidence, and the edits that need no second pick. */
export function DomainsPanel(props: {
    domains: {
        state: () => DomainState | null;
        busy: () => boolean;
        error: () => string | null;
        build: () => void | Promise<void>;
        edit: (edit: DomainEdit) => Promise<boolean>;
    };
    onEdited: () => void;
}): JSX.Element {
    // A change to the map makes the team proposal describe the old grouping: clear it so the person can
    // propose again from the map they just changed (the server rebuilds and keeps their choices).
    const edit = async (change: DomainEdit): Promise<boolean> => {
        const ok = await props.domains.edit(change);
        if (ok) props.onEdited();
        return ok;
    };
    // Grouping successfully also fixes the cause of a team error left by pressing Propose before any domains
    // existed, so it clears the stale team (and its error) the same way an edit does.
    const build = async () => {
        await props.domains.build();
        if (props.domains.state()) props.onEdited();
    };
    return (
        <div class="move-in-domains" data-testid="move-in-domains">
            <h2>{t("moveIn.domains.title")}</h2>
            <Show when={props.domains.error()}>
                <p class="move-in-error" role="alert">
                    {t("moveIn.error", { error: props.domains.error() ?? "" })}
                </p>
            </Show>
            <Show
                when={props.domains.state()}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.domains.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.domains.busy()} onClick={build} data-testid="move-in-group">
                                {props.domains.busy() ? t("moveIn.domains.reading") : t("moveIn.domains.run")}
                            </Button>
                        </div>
                    </>
                }
            >
                {(state) => (
                    <For each={state().domains}>
                        {(domain) => <DomainRow domain={domain} heldBy={privateAbove(domain, state().domains)} onEdit={edit} />}
                    </For>
                )}
            </Show>
        </div>
    );
}

/** One domain: its name (editable), the evidence, and whether it is included or private. */
function DomainRow(props: {
    domain: Domain;
    heldBy: string | null;
    onEdit: (edit: DomainEdit) => Promise<boolean>;
}): JSX.Element {
    const [name, setName] = createSignal(props.domain.name);
    const save = async () => {
        const next = name().trim();
        if (!next || next === props.domain.name) {
            setName(props.domain.name);
            return;
        }
        // The row survives its own save now (the map reconciles by id), so show the saved (trimmed) name here;
        // a rejected rename puts the saved name back, so the input never shows a name the map does not have.
        if (await props.onEdit({ op: "rename", id: props.domain.id, name: next })) setName(next);
        else setName(props.domain.name);
    };
    return (
        <div
            classList={{ "move-in-domain": true, "move-in-domain-skipped": props.domain.skipped }}
            data-testid="move-in-domain-row"
            data-domain-id={props.domain.id}
            data-domain-name={props.domain.name}
            data-domain-private={props.domain.private ? "true" : "false"}
            data-domain-skipped={props.domain.skipped ? "true" : "false"}
            data-domain-folders={props.domain.folders.join("\n")}
        >
            <TextInput
                class="move-in-domain-name"
                value={name()}
                title={name()}
                aria-label={t("moveIn.domains.rename")}
                data-testid="move-in-domain-name"
                onInput={(e) => setName(e.currentTarget.value)}
                onBlur={() => void save()}
                onKeyDown={(e) => {
                    if (e.key === "Enter") void save();
                }}
            />
            <Tag tone={confidenceTone(props.domain.confidence)}>{t("moveIn.domains.confidence." + props.domain.confidence)}</Tag>
            <span class="move-in-muted">
                {t("moveIn.domains.evidenceSessions", { count: props.domain.sessions.length })} ·{" "}
                {t("moveIn.domains.evidenceFolders", { count: props.domain.folders.length })} ·{" "}
                {t("moveIn.domains.evidenceRange", {
                    from: formatDay(props.domain.firstMs),
                    to: formatDay(props.domain.lastMs),
                })}
            </span>
            <span class="move-in-domain-flags">
                <label class="move-in-domain-flag">
                    <input
                        type="checkbox"
                        checked={!props.domain.skipped}
                        data-testid="move-in-domain-include"
                        onChange={(e) => {
                            const input = e.currentTarget;
                            void props.onEdit({ op: "skip", id: props.domain.id, value: !input.checked }).then((ok) => {
                                if (!ok) input.checked = !props.domain.skipped;
                            });
                        }}
                    />
                    {t("moveIn.domains.include")}
                </label>
                <label class="move-in-domain-flag">
                    <input
                        type="checkbox"
                        checked={props.domain.private}
                        data-testid="move-in-domain-private-toggle"
                        onChange={(e) => {
                            const input = e.currentTarget;
                            void props.onEdit({ op: "private", id: props.domain.id, value: input.checked }).then((ok) => {
                                if (!ok) input.checked = props.domain.private;
                            });
                        }}
                    />
                    {t("moveIn.domains.private")}
                </label>
            </span>
            <Show when={props.domain.folders.length > 0}>
                <span class="move-in-path">{props.domain.folders.join(" · ")}</span>
            </Show>
            <Show when={props.heldBy}>
                {(folder) => (
                    <span class="move-in-muted move-in-domain-held" data-testid="move-in-domain-held">
                        {t("moveIn.domains.heldByPrivate", { folder: folder() })}
                    </span>
                )}
            </Show>
        </div>
    );
}
