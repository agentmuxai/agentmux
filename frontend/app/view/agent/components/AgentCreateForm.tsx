// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentCreateForm — the Create step of the new-agent panel below a harness
 * card (SPEC_AGENT_PICKER_INLINE_CREATE_2026_10_18.md §2.3). It was the
 * "Create new agent from {template}" modal: same fields, same rules, now
 * inline. Collects a name, the runtime, the model, a custom endpoint where the
 * harness takes one, and the bundles (the account is the provider's first),
 * then clones the seeded template into a new user-owned definition with
 * `agentdefcreatefromtemplate` and hands it to the picker to launch.
 *
 * What the user typed lives in a `CreateDraft` the picker keeps per harness,
 * so moving to another card and back doesn't lose it.
 */

import { createEffect, createMemo, createResource, createSignal, For, onCleanup, onMount, Show, untrack, type Accessor, type JSX, type Setter } from "solid-js";

import { Button, Select, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { BundleListEditor } from "./BundleListEditor";
import type { LocalModel } from "@/types/rpc/LocalModel";
import { LocalModelsField, useLocalModels } from "./agent-create-local-models";
import { useRuntimeChoice, type RuntimeChoice } from "./use-runtime-choice";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getCliCatalogEntry } from "../defaults/cli-catalog";
import {
    containerImageForChoice,
    containerImageNote,
    developerImageNote,
    DEVELOPER_CONTAINER_IMAGE,
    type ContainerImageChoice,
    type ContainerImageState,
} from "../defaults/container-default";
import { PROVIDERS } from "../providers/catalog";
import { familyKey, getProvider } from "../providers";
import { resolveEffectiveLaunchProvider } from "../agent-launch-env";
import { providerSupportsModelFlag } from "../buildRuntimeArgs";
import { isHarnessProvider, refreshHarnessModels } from "../harness-options";
import { refreshAccountCache, type Account } from "@/app/view/identity/identity-model";
import type { AgentDefinition, Bundle } from "@/app/store/rpc-api";
// The field layout the bundle modal and this form share.
import "./AgentCreateForm.scss";
import { isContainerRuntime } from "@/util/runtime-kind";

/** What the user has entered for one harness, kept while the picker lives. */
export interface CreateDraft {
    name: Accessor<string>;
    setName: Setter<string>;
    bundleIds: Accessor<string[]>;
    setBundleIds: Setter<string[]>;
    runtime: Accessor<"host" | "container">;
    setRuntime: Setter<"host" | "container">;
    /** The user chose the runtime: stop defaulting it. */
    runtimeTouched: boolean;
    /** Which container image a container agent runs in (not used by a native agent). */
    containerImage: Accessor<ContainerImageChoice>;
    setContainerImage: Setter<ContainerImageChoice>;
    model: Accessor<string>;
    setModel: Setter<string>;
    /** The user chose the model: stop defaulting it. */
    modelTouched: boolean;
    modelVendorBaseUrl: Accessor<string>;
    setModelVendorBaseUrl: Setter<string>;
}

/** A fresh draft for `template`. The name starts empty: the field never
 *  suggests the template's name (SPEC_CREATE_AGENT_NAME_NO_PREFILL_2026_10_06.md). */
export function createCreateDraft(template: AgentDefinition): CreateDraft {
    const [name, setName] = createSignal("");
    const [bundleIds, setBundleIds] = createSignal<string[]>([]);
    const [runtime, setRuntime] = createSignal<"host" | "container">("host");
    const [containerImage, setContainerImage] = createSignal<ContainerImageChoice>("standard");
    const [model, setModel] = createSignal("");
    const [modelVendorBaseUrl, setModelVendorBaseUrl] = createSignal(template.model_vendor_base_url ?? "");
    return {
        name,
        setName,
        bundleIds,
        setBundleIds,
        runtime,
        setRuntime,
        runtimeTouched: false,
        containerImage,
        setContainerImage,
        model,
        setModel,
        modelTouched: false,
        modelVendorBaseUrl,
        setModelVendorBaseUrl,
    };
}

/** What `agentdefcreatefromtemplate` returned, plus what the launch needs. */
export interface CreatedAgent {
    definitionId: string;
    identityId: string;
    memoryId: string;
    name: string;
    agentType: "host" | "container";
    model: string;
    slug: string;
    /** The model server the agent was created with, empty for the provider's own. */
    modelVendorBaseUrl: string;
}

interface AgentCreateFormProps {
    /** Seeded template the user clicked. */
    template: AgentDefinition;
    draft: CreateDraft;
    /** The runtime the panel already decided; the form works it out itself when used alone. */
    runtime?: RuntimeChoice;
    /** `"system"`: the new agent runs the copy of its CLI on this computer (the Omarchy group). */
    cliSource?: "system";
    /** Launches the new agent. The form stays busy until it resolves. */
    onCreated: (agent: CreatedAgent) => Promise<void>;
    onCancel: () => void;
    /** Creating: the panel can't be closed meanwhile. */
    onBusyChange?: (busy: boolean) => void;
}

/**
 * The submit error as the form shows it. The server's duplicate-name refusal
 * reaches us prefixed with its RPC name (`agentdefcreatefromtemplate: an agent
 * named "X" already exists`); say it in words instead, with the name as typed.
 * Every other error passes through unchanged.
 */
export function friendlySubmitError(message: string, typedName: string): string {
    if (/an agent named .* already exists/.test(message)) {
        return t("agentCreate.duplicateName", { name: typedName });
    }
    return message;
}


/** What the form's pieces read from the form: the template, the draft, and whether it is creating. */
interface FieldProps {
    draft: CreateDraft;
    submitting: Accessor<boolean>;
}

/**
 * The models the form offers for a harness: its own list, then `local`, the one chosen from those served on this
 * computer. An ACP harness lists what it last reported, after a first choice that leaves the model to the harness;
 * a model it reported from an earlier local server is left out, as that server's config is the other agent's.
 */
function modelChoices(id: string, local: string | undefined): { value: string; label: string; default?: boolean }[] {
    const chosen = local ? [{ value: local, label: local, default: false }] : [];
    if (!isHarnessProvider(id)) {
        const own = providerSupportsModelFlag(id) ? getProvider(id)?.models ?? [] : [];
        return own.length > 0 ? [...own, ...chosen] : own;
    }
    const reported = (getProvider(id)?.models ?? []).filter((m) => !m.value.startsWith("agentmux-local/"));
    if (reported.length === 0 && !local) return [];
    return [{ value: "", label: "Harness default", default: true }, ...reported.map((m) => ({ ...m, default: false })), ...chosen];
}

/** The provider the template resolves to, and what depends on it: the custom endpoint and the model. */
function useProviderChoice(props: AgentCreateFormProps, draft: CreateDraft) {
    // Through the same resolver `agentdefcreatefromtemplate` uses for the
    // clone's provider server-side (template.rs), so this form offers
    // accounts, models and endpoint support for the provider that actually
    // gets cloned: the template's own, or its bundle's when it has none
    // (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1). Falls back to
    // `props.template.provider` while loading or on failure. The provider
    // picks the account the agent is created with, and the form has no
    // account field to correct it, so Create waits for this (`canSubmit`).
    const [resolvedTemplateProviderId] = createResource(() => props.template, resolveEffectiveLaunchProvider);
    const effectiveProviderId = () => resolvedTemplateProviderId() ?? props.template.provider;

    // Only providers that declare `baseUrlEnvVar` (claude, pi, opencode) can be
    // redirected to a custom endpoint; the backend rejects an override for any
    // other (agent_define::validate_vendor_base_url). An address typed by hand
    // is Claude Code's alone: Pi and OpenCode need a model the server has, so
    // theirs comes from the list.
    const supportsCustomEndpoint = createMemo(() => !!PROVIDERS[effectiveProviderId()]?.baseUrlEnvVar);
    const takesTypedEndpoint = createMemo(() => PROVIDERS[effectiveProviderId()]?.baseUrlEnvVar === "ANTHROPIC_BASE_URL");

    // ── Model (which model this harness runs) ────────────────────────
    // The card picked the HARNESS (the CLI); this picks WHICH MODEL it runs,
    // from its own list. Read through getProvider() so it sees the live,
    // API-sourced labels (PR #2618), and gated on providerSupportsModelFlag
    // so a harness with no `--model` wiring doesn't offer a choice the launch
    // would drop. Hidden when neither applies.
    // An ACP harness lists the models it reported itself (`harness-options.ts`), after a first choice that leaves the
    // model to the harness: its own default, which a person may have set in its settings. Hidden until it has reported.
    // A model chosen from the ones served on this computer is offered beside the harness's own.
    const [localChoice, setLocalChoice] = createSignal<LocalModel | null>(null);
    const modelOptions = createMemo(() => modelChoices(effectiveProviderId(), supportsCustomEndpoint() ? localChoice()?.id : undefined));
    // The list of an ACP harness is what it last reported: fetched again when the form is for it.
    createEffect(() => refreshHarnessModels(effectiveProviderId()));
    // Re-pick the default whenever modelOptions() changes (it starts from the
    // fallback provider before the resolution lands, #2596), until the user
    // chooses. After that, follow a concrete option value that the live
    // catalog replaced under them (#2990).
    createEffect(() => {
        const opts = modelOptions();
        if (!draft.modelTouched) {
            draft.setModel(opts.find((m) => m.default)?.value ?? opts[0]?.value ?? "");
            return;
        }
        const current = untrack(draft.model);
        if (!current || opts.some((m) => m.value === current)) return;
        const replacement = opts.find((m) => familyKey(m.value) === familyKey(current));
        if (replacement) draft.setModel(replacement.value);
    });
    const pickModel = (v: string) => {
        draft.modelTouched = true;
        draft.setModel(v);
        // A harness takes a server only for the model chosen from it: another choice leaves the server.
        const local = localChoice();
        if (local && isHarnessProvider(effectiveProviderId())) draft.setModelVendorBaseUrl(v === local.id ? local.baseUrl : "");
    };
    // A model on this computer: its program's address becomes the endpoint, and the model is the one run.
    const useLocalModel = (model: LocalModel) => {
        setLocalChoice(model);
        pickModel(model.id);
        draft.setModelVendorBaseUrl(model.baseUrl);
    };
    return { resolvedTemplateProviderId, effectiveProviderId, supportsCustomEndpoint, takesTypedEndpoint, modelOptions, pickModel, useLocalModel };
}

/** The developer image is checked the same way, once it is chosen: a refusal or a missing image is told
 *  before Create, not by a container that never starts. */
function useDeveloperImageAccess(draft: CreateDraft, canPickContainer: Accessor<boolean>): Accessor<ContainerImageState> {
    const [developerAccess, setDeveloperAccess] = createSignal<ContainerImageState>(undefined);
    let developerCheckStarted = false;
    createEffect(() => {
        if (developerCheckStarted || draft.containerImage() !== "developer" || !canPickContainer()) return;
        developerCheckStarted = true;
        void (async () => {
            try {
                const r = await RpcApi.ContainerImageCheckCommand(TabRpcClient, { image: DEVELOPER_CONTAINER_IMAGE }, { timeout: 10000 });
                setDeveloperAccess(r?.status ?? "unknown");
            } catch {
                setDeveloperAccess("unknown");
            }
        })();
    });
    return developerAccess;
}

/** The account and bundle lists, and the account the agent is created with. */
function useAccountsAndBundles(effectiveProviderId: Accessor<string>) {
    const [accountId, setAccountId] = createSignal("");
    const [allAccounts, setAllAccounts] = createSignal<Account[]>([]);
    // The account list has been fetched (or failed to): Create waits for it,
    // since the first account is used without a field to show it.
    const [accountsReady, setAccountsReady] = createSignal(false);
    const [bundles, setBundles] = createSignal<Bundle[]>([]);

    // Derived, not filtered once at fetch time, so it reacts whichever of the
    // account fetch and the provider resolution lands first (#2596).
    const accounts = createMemo(() => allAccounts().filter((a) => a.provider === effectiveProviderId()));

    // Accounts and bundles. An empty account ("No auth") is allowed: the agent
    // can be created before any account exists, and the launch gate asks for
    // one before an oauth-class agent runs.
    onMount(() => {
        void (async () => {
            try {
                setAllAccounts(await refreshAccountCache());
            } catch {
                /* non-fatal; the agent can still be created without one */
            }
            setAccountsReady(true);
            try {
                setBundles((await RpcApi.ListBundlesCommand(TabRpcClient, {})) ?? []);
            } catch {
                /* non-fatal */
            }
        })();
    });

    // The provider's first account, re-picked whenever `accounts()` changes
    // (it depends on the async provider resolution, #2596). No account field:
    // it's changed later in Connectors → Accounts (SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06.md
    // §3.6). System bundles are workspace policy, not a per-agent choice
    // (#2782).
    const realBundles = createMemo(() => bundles().filter((m) => !m.is_blank && !m.is_system));
    createEffect(() => {
        setAccountId(accounts()[0]?.id ?? "");
    });
    return { accountId, accountsReady, realBundles };
}

interface SubmitState {
    props: AgentCreateFormProps;
    draft: CreateDraft;
    submitting: Accessor<boolean>;
    setSubmitting: Setter<boolean>;
    setError: Setter<string | null>;
    resolvedTemplateProviderId: { loading: boolean };
    accountId: Accessor<string>;
    accountsReady: Accessor<boolean>;
    modelOptions: Accessor<{ value: string }[]>;
    supportsCustomEndpoint: Accessor<boolean>;
}

/** Create: when it is allowed, what it sends and hands on, and Enter in a single-line field. */
function useSubmit(s: SubmitState) {
    const { props, draft } = s;
    const canSubmit = () =>
        draft.name().trim().length > 0
        && draft.name().trim().length <= 200
        && s.accountsReady()
        && !s.resolvedTemplateProviderId.loading
        && !s.submitting();

    const submit = async () => {
        if (!canSubmit()) return;
        const name = draft.name().trim();
        // The copy of the CLI on this computer is a host program: whatever the runtime field reads, the agent is native.
        const agentType = props.cliSource === "system" ? "host" : draft.runtime();
        const bundleIds = draft.bundleIds();
        const model = s.modelOptions().length > 0 ? draft.model() : "";
        s.setSubmitting(true);
        s.setError(null);
        // Sent to be saved on the new definition, and handed on so the first launch uses it too.
        const modelVendorBaseUrl = s.supportsCustomEndpoint() ? draft.modelVendorBaseUrl().trim() : "";
        try {
            const resp = await RpcApi.AgentDefCreateFromTemplateCommand(TabRpcClient, {
                template_id: props.template.id,
                name,
                identity_id: s.accountId(),
                // Only echoed back, for the launch's record of a bundle (first
                // pick); the agent still gets a fresh bundle of its own.
                memory_id: bundleIds[0] ?? "",
                bundle_ids: bundleIds,
                // Persisted on the new definition so later launches use it.
                agent_type: agentType,
                // Always sent: the form always has a concrete value.
                model_vendor_base_url: modelVendorBaseUrl,
                // A server's own model is in no harness list, so it is saved on the agent for later launches.
                model: modelVendorBaseUrl && model ? model : undefined,
                // Only the developer image is asked for; otherwise the agent keeps its template's image.
                container_image: containerImageForChoice(agentType, draft.containerImage()),
                // Absent: AgentMux's own copy of the CLI, as every agent made before had.
                cli_source: props.cliSource,
            });
            await props.onCreated({
                definitionId: resp.definition_id,
                identityId: resp.identity_id,
                memoryId: resp.memory_id,
                name,
                agentType,
                model,
                slug: resp.slug,
                modelVendorBaseUrl,
            });
        } catch (e) {
            s.setError(friendlySubmitError((e as Error)?.message ?? String(e), name));
        } finally {
            s.setSubmitting(false);
        }
    };

    // Enter in a single-line field submits once the form is valid.
    const onKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
            e.preventDefault();
            void submit();
        }
    };
    return { canSubmit, submit, onKeyDown };
}

const NameField = (props: FieldProps & { onKeyDown: (e: KeyboardEvent) => void }): JSX.Element => (
    <label class="agent-create-form-field">
        <span class="agent-create-form-label">{t("agentCreate.name.label")}</span>
        <TextInput
            class="agent-create-form-input"
            autofocus
            placeholder={t("agentCreate.name.placeholder")}
            value={props.draft.name()}
            onInput={(e) => props.draft.setName(e.currentTarget.value)}
            onKeyDown={props.onKeyDown}
            maxlength={200}
            disabled={props.submitting()}
            data-testid="create-from-template-name-input"
        />
        <span class="agent-create-form-note">
            {t("agentCreate.name.note")}
        </span>
    </label>
);

const RuntimeField = (props: FieldProps & { template: AgentDefinition; runtime: RuntimeChoice }): JSX.Element => {
    const { containerSupported, canPickContainer, imageAccess, pickRuntime } = props.runtime;
    return (
        <label class="agent-create-form-field">
            <span class="agent-create-form-label">{t("agentCreate.runtime.label")}</span>
            <Select
                class="agent-create-form-input"
                value={props.draft.runtime()}
                onChange={(v) => pickRuntime(v as "host" | "container")}
                disabled={props.submitting()}
                data-testid="create-from-template-runtime-select"
            >
                <option value="host">{t("agentCreate.runtime.native")}</option>
                <option value="container" disabled={!canPickContainer()}>
                    {canPickContainer() ? t("agentCreate.runtime.container") : t("agentCreate.runtime.containerNoDocker")}
                </option>
            </Select>
            <span class="agent-create-form-note" data-testid="create-from-template-runtime-note">
                {t("agentCreate.runtime.note")}
            </span>
            <Show when={containerSupported() && containerImageNote(imageAccess())}>
                {(note) => (
                    <span class="agent-create-form-note" data-testid="create-from-template-image-note">
                        {note()}
                    </span>
                )}
            </Show>
            <Show when={!containerSupported()}>
                <span class="agent-create-form-note">{t("agentCreate.runtime.nativeOnly", { name: props.template.name })}</span>
            </Show>
        </label>
    );
};

const ContainerImageField = (props: FieldProps & { developerAccess: Accessor<ContainerImageState> }): JSX.Element => (
    <label class="agent-create-form-field">
        <span class="agent-create-form-label">{t("agentCreate.image.label")}</span>
        <Select
            class="agent-create-form-input"
            value={props.draft.containerImage()}
            onChange={(v) => props.draft.setContainerImage(v as ContainerImageChoice)}
            disabled={props.submitting()}
            data-testid="create-from-template-image-select"
        >
            <option value="standard">{t("agentCreate.image.standard")}</option>
            <option value="developer">{t("agentCreate.image.developer")}</option>
        </Select>
        <span class="agent-create-form-note" data-testid="create-from-template-image-choice-note">
            {props.draft.containerImage() === "developer"
                ? t("agentCreate.image.developerNote")
                : t("agentCreate.image.standardNote")}
        </span>
        <Show when={props.draft.containerImage() === "developer" && developerImageNote(props.developerAccess())}>
            {(note) => (
                <span class="agent-create-form-note" data-testid="create-from-template-developer-image-note">
                    {note()}
                </span>
            )}
        </Show>
    </label>
);

const ModelField = (
    props: FieldProps & { template: AgentDefinition; modelOptions: Accessor<{ value: string; label: string }[]>; pickModel: (v: string) => void },
): JSX.Element => (
    <label class="agent-create-form-field">
        <span class="agent-create-form-label">{t("agentCreate.model.label")}</span>
        <Select
            class="agent-create-form-input"
            value={props.draft.model()}
            onChange={(v) => props.pickModel(v)}
            disabled={props.submitting()}
            data-testid="create-from-template-model-select"
        >
            <For each={props.modelOptions()}>{(m) => <option value={m.value}>{m.label}</option>}</For>
        </Select>
        <span class="agent-create-form-note">
            {t("agentCreate.model.note", { name: props.template.name })}
        </span>
    </label>
);

const VendorField = (props: FieldProps & { providerId: Accessor<string>; onKeyDown: (e: KeyboardEvent) => void }): JSX.Element => (
    <label class="agent-create-form-field">
        <span class="agent-create-form-label">{t("agentCreate.vendor.label")}</span>
        <TextInput
            class="agent-create-form-input"
            placeholder={t("agentCreate.vendor.placeholder", { name: PROVIDERS[props.providerId()]?.baseUrlEnvVar ?? "" })}
            value={props.draft.modelVendorBaseUrl()}
            onInput={(e) => props.draft.setModelVendorBaseUrl(e.currentTarget.value)}
            onKeyDown={props.onKeyDown}
            disabled={props.submitting()}
            data-testid="create-from-template-vendor-base-url-input"
        />
        <span class="agent-create-form-note">
            {t("agentCreate.vendor.note")}
        </span>
    </label>
);

const BundlesField = (props: FieldProps & { bundles: Accessor<Bundle[]> }): JSX.Element => (
    // Several controls, so a group, not a <label>. Starts empty: the
    // agent gets Global Memory and its own bundle.
    <div class="agent-create-form-field" role="group" aria-labelledby="create-from-template-bundles-label">
        <span class="agent-create-form-label" id="create-from-template-bundles-label">
            {t("agentCreate.bundles.label")}
        </span>
        <BundleListEditor
            bundles={props.bundles()}
            value={props.draft.bundleIds()}
            onChange={props.draft.setBundleIds}
            disabled={props.submitting()}
            testId="create-from-template-bundles"
        />
        <span class="agent-create-form-note">
            {t("agentCreate.bundles.note")}
        </span>
    </div>
);

const FormActions = (props: {
    submitting: Accessor<boolean>;
    canSubmit: () => boolean;
    error: Accessor<string | null>;
    onCancel: () => void;
    onSubmit: () => void;
}): JSX.Element => (
    <>
        <Show when={props.error()}>
            <div class="agent-create-form-error" role="alert" data-testid="create-from-template-error">
                {props.error()}
            </div>
        </Show>
        <div class="agent-create-actions">
            <Button tone="neutral" onClick={() => props.onCancel()} disabled={props.submitting()}>
                {t("agentCreate.cancel")}
            </Button>
            <Button
                tone="accent"
                busy={props.submitting()}
                onClick={() => props.onSubmit()}
                disabled={!props.canSubmit()}
                data-testid="create-from-template-submit"
            >
                {props.submitting() ? t("agentCreate.creating") : t("agentCreate.createAndStart")}
            </Button>
        </div>
    </>
);

export const AgentCreateForm = (props: AgentCreateFormProps): JSX.Element => {
    const draft = props.draft;
    const [submitting, setSubmitting] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    createEffect(() => props.onBusyChange?.(submitting()));
    onCleanup(() => props.onBusyChange?.(false));

    const provider = useProviderChoice(props, draft);
    const localModels = useLocalModels(provider.supportsCustomEndpoint);
    // ── Runtime (host vs container) ────────────────────────────────
    // Decided here, when instantiating the template (a template is
    // runtime-agnostic). The container is offered only when the CLI can run
    // in one and Docker is reachable. The panel decides it before this form
    // (its Tools and Install steps are host steps) and hands the answer in.
    const runtime = props.runtime ?? useRuntimeChoice(props.template, draft, provider.effectiveProviderId, props.cliSource === "system");
    const developerAccess = useDeveloperImageAccess(draft, runtime.canPickContainer);
    const lists = useAccountsAndBundles(provider.effectiveProviderId);
    const { canSubmit, submit, onKeyDown } = useSubmit({
        props,
        draft,
        submitting,
        setSubmitting,
        setError,
        resolvedTemplateProviderId: provider.resolvedTemplateProviderId,
        accountId: lists.accountId,
        accountsReady: lists.accountsReady,
        modelOptions: provider.modelOptions,
        supportsCustomEndpoint: provider.supportsCustomEndpoint,
    });

    return (
        <div class="agent-create-form" data-testid="agent-create-form">
            <Show when={provider.modelOptions().length > 0}>
                <p class="agent-create-form-hint">
                    <Rich k="agentCreate.hint" params={{ name: props.template.name }} />
                </p>
            </Show>
            <NameField draft={draft} submitting={submitting} onKeyDown={onKeyDown} />
            <RuntimeField draft={draft} submitting={submitting} template={props.template} runtime={runtime} />
            <Show when={isContainerRuntime(draft.runtime()) && runtime.containerSupported()}>
                <ContainerImageField draft={draft} submitting={submitting} developerAccess={developerAccess} />
            </Show>
            <Show when={provider.modelOptions().length > 0}>
                <ModelField
                    draft={draft}
                    submitting={submitting}
                    template={props.template}
                    modelOptions={provider.modelOptions}
                    pickModel={provider.pickModel}
                />
            </Show>
            <Show when={provider.supportsCustomEndpoint()}>
                <LocalModelsField models={localModels} disabled={submitting} onUse={provider.useLocalModel} />
            </Show>
            <Show when={provider.takesTypedEndpoint()}>
                <VendorField draft={draft} submitting={submitting} providerId={provider.effectiveProviderId} onKeyDown={onKeyDown} />
            </Show>
            <BundlesField draft={draft} submitting={submitting} bundles={lists.realBundles} />
            <FormActions
                submitting={submitting}
                canSubmit={canSubmit}
                error={error}
                onCancel={() => props.onCancel()}
                onSubmit={() => void submit()}
            />
        </div>
    );
};

AgentCreateForm.displayName = "AgentCreateForm";
