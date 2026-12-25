// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Toolchain pane's "AgentMux Packs" section: what is installed, what each pack brought and may do, and install,
// update, go back and remove. Everything that changes what is installed is the person's answer to a panel here.

import { createSignal, For, Show, type Accessor, type JSX } from "solid-js";

import { Button, Card, CardGrid, EmptyState, Notice, SectionHeader } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { matchesEveryWord } from "@/app/util/fuzzysearch";
import { getApi } from "@/store/global";
import { hostLacks } from "@/util/host-caps";
import { PackQuestions } from "./PackAskPanel";
import { PackDetail } from "./PackDetail";
import { PackRemovePanel } from "./PackRemovePanel";
import { packsApi, type PackAsk, type PackRow } from "./packs-api";
import { addPackAsk, packs, packsLoaded, packsLoadError, packsNotice, packsWaiting, refreshPacks } from "./packs-store";
import "./packs.scss";

interface PacksSectionProps {
    filter: Accessor<string>;
    /** The pane's one open card, shared with the groups above. */
    openKey: Accessor<string | null>;
    setOpenKey: (key: string | null) => void;
}

/** The packs the pane's filter lets through. */
export function packsMatching(filter: string): PackRow[] {
    return packs().filter((p) => matchesEveryWord(filter, p.name, p.id, p.version));
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function cardStatus(pack: PackRow) {
    if (pack.state === "broken") return { tone: "error" as const, label: t("toolchain.packs.status.broken") };
    if (pack.newer) return { tone: "warn" as const, label: t("toolchain.packs.status.newer") };
    return { tone: "ok" as const, label: t("toolchain.packs.status.ok") };
}

function packCard(pack: PackRow, props: PacksSectionProps): JSX.Element {
    const key = `pack:${pack.id}`;
    return (
        <Card
            class="toolchain-card"
            data-pack={pack.id}
            aria-label={`${pack.name}, ${cardStatus(pack).label}`}
            icon={<i class={`fa-solid fa-${pack.icon ?? "box"}`} />}
            title={pack.name}
            tooltip={pack.name}
            subtitle={
                pack.newer
                    ? t("toolchain.packs.available", { version: pack.version, newer: pack.newer })
                    : pack.version
            }
            status={cardStatus(pack)}
            attention={pack.state === "broken"}
            selected={props.openKey() === key}
            onSelect={() => props.setOpenKey(props.openKey() === key ? null : key)}
        />
    );
}

export function PacksSection(props: PacksSectionProps): JSX.Element {
    // A browser has no folder chooser for the computer srv runs on, and no host to carry the person's answer.
    const inApp = !hostLacks("nativeDialogs");
    const [error, setError] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [removing, setRemoving] = createSignal<string | null>(null);
    const shown = () => packsMatching(props.filter());
    // The grid builds an open card's details and its question once, so they look the row up in the list as it is now.
    const current = (row: PackRow) => packs().find((p) => p.id === row.id) ?? row;

    const stage = async (read: () => Promise<{ ask: PackAsk } | null>) => {
        setBusy(true);
        setError(null);
        try {
            const r = await read();
            if (r) addPackAsk(r.ask);
        } catch (e) {
            setError(message(e));
        } finally {
            setBusy(false);
        }
    };
    const install = () =>
        stage(async () => {
            const folder = await getApi().showOpenFolderDialog(t("toolchain.packs.chooseFolder"));
            return folder ? packsApi.stage(folder) : null;
        });
    const remove = async (pack: PackRow, alsoDelete: boolean) => {
        await getApi().approvals.removePack(pack.id, alsoDelete);
        setRemoving(null);
        props.setOpenKey(null);
        await refreshPacks();
    };

    return (
        <Show when={props.filter() === "" || shown().length > 0 || packsWaiting().length > 0 || packsNotice()}>
            <section class="toolchain-section toolchain-packs">
                <div class="toolchain-packs-head">
                    <SectionHeader variant="group" level={4} title={t("toolchain.group.packs")} />
                    <Show when={inApp}>
                        <Button density="compact" icon="folder-open" busy={busy()} onClick={install}>
                            {t("toolchain.packs.install")}
                        </Button>
                    </Show>
                </div>
                <Show when={!inApp}>
                    <p class="pack-muted">{t("toolchain.packs.needsApp")}</p>
                </Show>
                <Show when={error() ?? packsLoadError()}>
                    {(why) => (
                        <p class="pack-warning" role="alert">
                            {why()}
                        </p>
                    )}
                </Show>
                <Show when={packsNotice()}>{(said) => <Notice tone="warning">{said()}</Notice>}</Show>
                <Show when={inApp}>
                    <PackQuestions />
                </Show>
                <Show when={packsLoaded() && !packsLoadError() && packs().length === 0 && packsWaiting().length === 0}>
                    <EmptyState>{t("toolchain.packs.empty")}</EmptyState>
                </Show>
                <Show when={shown().length > 0}>
                    <CardGrid
                        ariaLabel={t("toolchain.group.packs")}
                        items={shown()}
                        keyOf={(p) => `pack:${p.id}`}
                        renderCard={(pack) => packCard(pack, props)}
                        selectedKey={props.openKey()}
                        renderDetail={(pack) => (
                            <PackDetail
                                pack={current(pack)}
                                inApp={inApp}
                                busy={busy()}
                                onStage={stage}
                                onRemove={() => setRemoving(pack.id)}
                            />
                        )}
                        askKey={removing() ? `pack:${removing()}` : null}
                        renderAsk={(pack) => (
                            <PackRemovePanel
                                pack={current(pack)}
                                onRemove={(alsoDelete) => remove(pack, alsoDelete)}
                                onCancel={() => setRemoving(null)}
                            />
                        )}
                        onClose={() => props.setOpenKey(null)}
                    />
                </Show>
            </section>
        </Show>
    );
}
