// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The form for a template's parameters, made from its params schema: a string, a number, a boolean,
// a choice, a list of strings (one per line) and a credential, which names a Vault entry. A value is
// never typed here for a credential: only the entry's id is kept (§7, "Secrets through Vault only").

import { For, Show, type JSX } from "solid-js";

import { Field, Select, Switch, TextArea, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { JobTemplateManifest } from "@/types/rpc/JobTemplateManifest";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

import { paramKind, paramNames, type ParamValue } from "./job-draft";

export function JobParamsForm(props: {
    manifest: JobTemplateManifest;
    values: Record<string, ParamValue>;
    errors: Record<string, string>;
    onChange: (name: string, value: ParamValue) => void;
    /** The Vault's entries, when the Vault can be read here; `null` otherwise. */
    vault: readonly VaultEntryInfo[] | null;
}): JSX.Element {
    const text = (name: string) => (typeof props.values[name] === "string" ? (props.values[name] as string) : "");
    return (
        <For each={paramNames(props.manifest)}>
            {(name) => {
                const p = props.manifest.params.properties[name];
                const kind = paramKind(p);
                const required = props.manifest.params.required.includes(name);
                const label = `${p.title ?? name}${required ? "" : ` ${t("jobs.params.optional")}`}`;
                return (
                    <Field
                        label={label}
                        description={p.description ?? undefined}
                        hint={
                            kind === "credential" && !props.vault
                                ? t("jobs.params.vaultUnreadable")
                                : undefined
                        }
                        layout="compact"
                        error={props.errors[name]}
                    >
                        <Show when={kind === "boolean"}>
                            <Switch checked={props.values[name] === true} onChange={(on) => props.onChange(name, on)} />
                        </Show>
                        <Show when={kind === "enum"}>
                            <Select
                                value={text(name)}
                                onChange={(v) => props.onChange(name, v)}
                                options={[
                                    ...(required ? [] : [{ value: "", label: "—" }]),
                                    ...(p.enum ?? []).map((v) => ({ value: v, label: v })),
                                ]}
                            />
                        </Show>
                        <Show when={kind === "list"}>
                            <TextArea
                                variant="plain"
                                class="ui-input warden-jobs-textarea"
                                rows={3}
                                aria-label={label}
                                placeholder={t("jobs.params.onePerLine")}
                                value={text(name)}
                                onInput={(e) => props.onChange(name, e.currentTarget.value)}
                            />
                        </Show>
                        <Show when={kind === "credential"}>
                            <Show
                                when={props.vault}
                                fallback={
                                    <TextInput
                                        value={text(name)}
                                        placeholder={t("jobs.params.entryId")}
                                        onInput={(e) => props.onChange(name, e.currentTarget.value)}
                                    />
                                }
                            >
                                {(entries) => (
                                    <Select
                                        class="job-vault-entry"
                                        value={text(name)}
                                        onChange={(v) => props.onChange(name, v)}
                                        options={[
                                            {
                                                value: "",
                                                label:
                                                    entries().length > 0
                                                        ? t("jobs.params.chooseEntry")
                                                        : t("jobs.params.noEntries"),
                                            },
                                            ...entries().map((e) => ({ value: e.id, label: e.label })),
                                            ...(text(name) && !entries().some((e) => e.id === text(name))
                                                ? [{ value: text(name), label: t("jobs.params.notInVault", { id: text(name) }) }]
                                                : []),
                                        ]}
                                    />
                                )}
                            </Show>
                        </Show>
                        <Show when={kind === "string" || kind === "number"}>
                            <TextInput
                                type={kind === "number" ? "number" : "text"}
                                value={text(name)}
                                onInput={(e) => props.onChange(name, e.currentTarget.value)}
                            />
                        </Show>
                    </Field>
                );
            }}
        </For>
    );
}
