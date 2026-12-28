// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal, For, Show, type Accessor, type JSX, type Setter } from "solid-js";
import type {
    Account,
    AccountContext,
    AccountKind,
    AccountProvider,
    IdentityViewModel,
    SecretRef,
} from "./identity-model";
import { PROVIDER_LABELS, refreshAccountCache, saveTypedAddress } from "./identity-model";
import { keepsPastedKey } from "./pasted-key";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { OAuthConnectPanel } from "@/app/view/accounts/OAuthConnectPanel";
import { githubAppKindLabel, githubTokenKindLabel } from "@/app/view/accounts/github-account-copy";
import { supportsOAuth } from "@/app/view/accounts/oauth-catalog";
import { isBrokeredGithub, isServiceOAuthAccount, reconnectScopes } from "@/app/view/accounts/oauth-account-state";
import "./identity-view.scss";
import "@/app/view/accounts/oauth-connect.scss";
import { Button, CloseButton, Field, TextInput } from "@/app/element/ui";
import { isTypedAddress } from "@/app/view/agent/components/typed-address";
import { focusOnOpen } from "@/util/focusutil";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

// Per-provider validation endpoint, surfaced in the egress help note next to
// the Validate button so the user sees exactly where their key is sent before
// they click. Mirrors the backend probes in key_validator.rs. Providers absent
// here have no validator yet → the key can only be saved without validating.
// See docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §5.1/§6.
const KEY_VALIDATION_ENDPOINT: Partial<Record<AccountProvider, string>> = {
    github: "api.github.com/user",
    openai: "api.openai.com/v1/models",
    anthropic: "api.anthropic.com/v1/models",
};

// ── Add/Edit form ─────────────────────────────────────────────────────────────

// Default account kind for a provider — used to reset the Kind select on a
// provider switch so it never holds a value invalid for the new provider.
// Google/Slack are OAuth-only; GitHub/AWS default to their primary key kind.
function defaultKindFor(provider: AccountProvider): AccountKind {
    if (provider === "google" || provider === "slack") return "oauth";
    if (provider === "github") return "pat";
    if (provider === "aws") return "role";
    return "api_key"; // openai, anthropic, custom
}

// The provider choices, in the order the Provider select lists them; each shows its brand name.
const PROVIDER_CHOICES: AccountProvider[] = ["github", "google", "aws", "openai", "anthropic", "slack", "custom", "agentmux"];

type AddPreset = ReturnType<IdentityViewModel["addPresetAtom"]>;

// Non-rendered context keys: not editable in the form, so they must be
// carried across an edit rather than dropped. Everything else is rebuilt
// fresh from the form so cleared fields are removed and a provider switch
// doesn't leak stale provider-specific keys. (github_username/scopes are
// form fields, so they intentionally follow the form, not this list.)
const PRESERVED_CONTEXT_KEYS: (keyof AccountContext)[] = [
    "masked_tail",
    "openai_model_count",
    "anthropic_model_count",
    "slack_team",
    "slack_user",
];

/** The form's field signals, one accessor and setter per field. */
interface FormFields {
    name: Accessor<string>;
    setName: Setter<string>;
    provider: Accessor<AccountProvider>;
    setProvider: Setter<AccountProvider>;
    kind: Accessor<AccountKind>;
    setKind: Setter<AccountKind>;
    displayName: Accessor<string>;
    /** The address typed for the account, shown only while its provider reports none. */
    email: Accessor<string>;
    setEmail: (value: string) => void;
    /** The typed address the form opened with. */
    openedEmail: string;
    setDisplayName: Setter<string>;
    secretBackend: Accessor<SecretRef["backend"]>;
    setSecretBackend: Setter<SecretRef["backend"]>;
    secretEnvVar: Accessor<string>;
    setSecretEnvVar: Setter<string>;
    secretSmPath: Accessor<string>;
    setSecretSmPath: Setter<string>;
    secretSmJsonPath: Accessor<string>;
    setSecretSmJsonPath: Setter<string>;
    secretValue: Accessor<string>;
    setSecretValue: Setter<string>;
    ghUsername: Accessor<string>;
    setGhUsername: Setter<string>;
    ghScopes: Accessor<string>;
    setGhScopes: Setter<string>;
    awsProfile: Accessor<string>;
    setAwsProfile: Setter<string>;
    awsRoleArn: Accessor<string>;
    setAwsRoleArn: Setter<string>;
    awsRegion: Accessor<string>;
    setAwsRegion: Setter<string>;
    anthropicModel: Accessor<string>;
    setAnthropicModel: Setter<string>;
    description: Accessor<string>;
    setDescription: Setter<string>;
}

/** The secure-key lifecycle's signals (keychain backend). */
interface KeyFlow {
    keychainKey: Accessor<string>;
    setKeychainKey: Setter<string>;
    keyBusy: Accessor<boolean>;
    setKeyBusy: Setter<boolean>;
    keyError: Accessor<string | null>;
    setKeyError: Setter<string | null>;
    keyReplacing: Accessor<boolean>;
    setKeyReplacing: Setter<boolean>;
}

/** What every part of the form reads: the model, the edited account, the fields and the key flow. */
interface FormCtx {
    model: IdentityViewModel;
    editing: Accessor<Account | null>;
    isEdit: () => boolean;
    f: FormFields;
    key: KeyFlow;
}

function createFormFields(editing: Accessor<Account | null>, preset: AddPreset): FormFields {
    const [name, setName] = createSignal(editing()?.name ?? "");
    const [provider, setProvider] = createSignal<AccountProvider>(editing()?.provider ?? preset?.provider ?? "github");
    const [kind, setKind] = createSignal<AccountKind>(editing()?.kind ?? preset?.kind ?? "pat");
    const [displayName, setDisplayName] = createSignal(editing()?.display_name ?? "");
    const openedEmail = editing()?.context.typed_email?.address ?? "";
    const [email, setEmail] = createSignal(openedEmail);
    // A key kept in the Vault is shown and replaced like one in the keychain.
    const initialBackend = keepsPastedKey(editing() ?? {}) ? "keychain" : editing()?.secret_ref?.backend;
    const [secretBackend, setSecretBackend] = createSignal<SecretRef["backend"]>(initialBackend ?? "keychain");
    const [secretEnvVar, setSecretEnvVar] = createSignal(editing()?.secret_ref?.env_var ?? "");
    const [secretSmPath, setSecretSmPath] = createSignal(editing()?.secret_ref?.sm_path ?? "");
    const [secretSmJsonPath, setSecretSmJsonPath] = createSignal(editing()?.secret_ref?.sm_json_path ?? "");
    const [secretValue, setSecretValue] = createSignal(editing()?.secret_ref?.value ?? "");
    // Context
    const [ghUsername, setGhUsername] = createSignal(editing()?.context.github_username ?? "");
    const [ghScopes, setGhScopes] = createSignal(editing()?.context.github_scopes?.join(", ") ?? "");
    const [awsProfile, setAwsProfile] = createSignal(editing()?.context.aws_profile ?? "");
    const [awsRoleArn, setAwsRoleArn] = createSignal(editing()?.context.aws_role_arn ?? "");
    const [awsRegion, setAwsRegion] = createSignal(editing()?.context.aws_region ?? "");
    const [anthropicModel, setAnthropicModel] = createSignal(editing()?.context.anthropic_model ?? "");
    const [description, setDescription] = createSignal(editing()?.context.description ?? "");
    return {
        name, setName, provider, setProvider, kind, setKind, displayName, setDisplayName, email, setEmail, openedEmail,
        secretBackend, setSecretBackend, secretEnvVar, setSecretEnvVar, secretSmPath, setSecretSmPath,
        secretSmJsonPath, setSecretSmJsonPath, secretValue, setSecretValue,
        ghUsername, setGhUsername, ghScopes, setGhScopes, awsProfile, setAwsProfile,
        awsRoleArn, setAwsRoleArn, awsRegion, setAwsRegion, anthropicModel, setAnthropicModel,
        description, setDescription,
    };
}

// ── Account secure-key lifecycle (SPEC_TRUST_CENTER §5) ──
// Active when secretBackend === "keychain": the user pastes a key and
// clicks Validate (single user-initiated egress) or "Save without
// validating". The plaintext is sent once to the backend, which stores it
// in the OS keychain and returns only a masked tail + metadata — it is
// never read back into the UI. Existing keychain accounts render locked
// (masked) and require Replace to re-enter.
function createKeyFlow(editing: Accessor<Account | null>): KeyFlow {
    const editingIsKeychain = keepsPastedKey(editing() ?? {});
    const [keychainKey, setKeychainKey] = createSignal("");
    const [keyBusy, setKeyBusy] = createSignal(false);
    const [keyError, setKeyError] = createSignal<string | null>(null);
    // For an existing keychain account, start locked (masked) until Replace.
    const [keyReplacing, setKeyReplacing] = createSignal(!editingIsKeychain);
    return { keychainKey, setKeychainKey, keyBusy, setKeyBusy, keyError, setKeyError, keyReplacing, setKeyReplacing };
}

// Build the non-secret context fresh from the form fields, then re-apply
// only the non-rendered keys (masked_tail + validation metadata) so a
// metadata-only edit doesn't wipe them.
function buildContext({ f, editing }: FormCtx): AccountContext {
    const context: AccountContext = {};
    if (f.provider() === "github") {
        if (f.ghUsername()) context.github_username = f.ghUsername().trim();
        if (f.ghScopes()) context.github_scopes = f.ghScopes().split(",").map((s) => s.trim()).filter(Boolean);
    }
    if (f.provider() === "aws") {
        if (f.awsProfile()) context.aws_profile = f.awsProfile().trim();
        if (f.awsRoleArn()) context.aws_role_arn = f.awsRoleArn().trim();
        if (f.awsRegion()) context.aws_region = f.awsRegion().trim();
    }
    if (f.provider() === "anthropic") {
        if (f.anthropicModel()) context.anthropic_model = f.anthropicModel().trim();
    }
    if (f.description()) context.description = f.description().trim();
    const prior = editing()?.context;
    if (prior) {
        for (const k of PRESERVED_CONTEXT_KEYS) {
            if (prior[k] !== undefined) (context[k] as unknown) = prior[k];
        }
    }
    return context;
}

/** What a form with no name says: a key is asked for one in so many words. */
const nameMissing = (f: FormFields): string =>
    t(f.kind() === "api_key" ? "accountForm.keyNameRequired" : "accountForm.nameRequired");

function buildAccount(ctx: FormCtx): Omit<Account, "id" | "status" | "created_at" | "updated_at"> | null {
    const { model, editing, f } = ctx;
    const n = f.name().trim();
    if (!n) {
        model["setFormError"](nameMissing(f));
        return null;
    }

    const secretRef: SecretRef = { backend: f.secretBackend() };
    if (f.secretBackend() === "env") secretRef.env_var = f.secretEnvVar().trim();
    if (f.secretBackend() === "secrets_manager") {
        secretRef.sm_path = f.secretSmPath().trim();
        secretRef.sm_json_path = f.secretSmJsonPath().trim() || undefined;
    }
    if (f.secretBackend() === "plaintext_dev") secretRef.value = f.secretValue();
    if (f.secretBackend() === "keychain") {
        // Preserve the existing keychain pointer (service/account) so a
        // metadata-only Save on a locked account doesn't drop it. New
        // keychain accounts go through the key flow, not this path.
        secretRef.service = editing()?.secret_ref?.service;
        secretRef.account = editing()?.secret_ref?.account;
        // A key kept in the Vault keeps its entry the same way.
        if (editing()?.secret_ref?.backend === "vault") {
            secretRef.backend = "vault";
            secretRef.entry = editing()?.secret_ref?.entry;
        }
    }

    const context = buildContext(ctx);

    return {
        name: n,
        provider: f.provider(),
        kind: f.kind(),
        display_name: f.displayName().trim() || undefined,
        secret_ref: secretRef,
        context,
        // assigned_agents is deprecated and never read by the backend —
        // see identity-model.ts's Account.assigned_agents doc comment.
        // Real assignment happens via the agent-side reverse index.
        assigned_agents: [],
    };
}

/** A browser sign-in whose provider reports no address: it saves here, with the address typed for it. */
function takesAddress(ctx: FormCtx): boolean {
    return editsSignIn(ctx) && !ctx.editing()!.context.email?.includes("@");
}

/** The typed address, and the names where they changed. Nothing else: the sign-in owns the rest of the account. */
async function saveSignIn({ model, editing, f }: FormCtx): Promise<void> {
    const account = editing()!;
    const [name, displayName, typed] = [f.name(), f.displayName(), f.email()].map((v) => v.trim());
    const refusal = !name ? nameMissing(f) : typed && !isTypedAddress(typed) ? t("composerStrip.addressInvalid") : null;
    if (refusal) {
        model["setFormError"](refusal);
        return;
    }
    try {
        // Only a changed address: a save records who added it, and an agent may have added one meanwhile.
        if (typed !== f.openedEmail) {
            await saveTypedAddress(account.id, typed);
            await refreshAccountCache();
        }
    } catch (err) {
        model["setFormError"]((err as Error)?.message ?? String(err));
        return;
    }
    if (name === account.name && displayName === (account.display_name ?? "")) model.cancelForm();
    else await model.updateAccount(account.id, { name, display_name: displayName || undefined });
}

function handleSubmit(ctx: FormCtx): void {
    const { model, editing, isEdit } = ctx;
    const data = buildAccount(ctx);
    if (!data) return;
    // Only the names: where the sign-in is kept and what it may do stay as they are.
    if (editsSignIn(ctx)) {
        model.updateAccount(editing()!.id, { name: data.name, display_name: data.display_name });
        return;
    }
    if (isEdit()) {
        model.updateAccount(editing()!.id, data);
    } else {
        model.createAccount(data);
    }
}

// Secure-key submit. `validate` true → the backend runs one live probe
// against the service (user-initiated egress) before storing; false →
// store with status "unknown" (the air-gapped escape hatch). On success
// the key lives only in the OS keychain; we refresh the cache and close.
async function submitKey(ctx: FormCtx, validate: boolean): Promise<void> {
    const { model, editing, isEdit, f, key } = ctx;
    const n = f.name().trim();
    if (!n) {
        key.setKeyError(nameMissing(f));
        return;
    }
    if (!key.keychainKey().trim()) {
        key.setKeyError(t("accountForm.keyRequired"));
        return;
    }
    key.setKeyBusy(true);
    key.setKeyError(null);
    try {
        const res = await RpcApi.AccountKeyVerifyCommand(TabRpcClient, {
            provider: f.provider(),
            name: n,
            displayName: f.displayName().trim() || undefined,
            kind: f.kind(),
            apiKey: key.keychainKey(),
            validate,
            accountId: isEdit() ? editing()!.id : undefined,
            // Carry the user-entered context so the backend merges (not
            // drops) github_username/scopes/notes on a key change.
            context: buildContext(ctx) as unknown as Record<string, unknown>,
        });
        // Drop the plaintext from the form immediately.
        key.setKeychainKey("");
        if (!res.valid && validate) {
            key.setKeyError(res.error ?? t("accountForm.validationFailed"));
            return;
        }
        await refreshAccountCache();
        model.cancelForm();
    } catch (err) {
        key.setKeyError((err as Error)?.message ?? String(err));
    } finally {
        key.setKeyBusy(false);
    }
}

/** `inline`: the form fills the section it is in (Connectors' add section), where the pane's own
 *  overlay would be a second dialog over the pane, and the section's heading and close button are the form's. */
export function AccountForm({ model, inline }: { model: IdentityViewModel; inline?: boolean }): JSX.Element {
    const editing = () => model.editingAccountAtom();
    const isEdit = () => editing() !== null;

    // Preset from a brand tile (Accounts gallery → openAddFormFor). Only used
    // for a fresh Add (editing wins). Read once at setup; the form remounts on
    // each open so this is always current.
    const preset = model.addPresetAtom();

    // Form field signals
    const f = createFormFields(editing, preset);
    // Settled when the form opens: choosing another provider in it does not take its own select away.
    const chosen = alreadyChosen(preset, editing(), f);
    const key = createKeyFlow(editing);
    const ctx: FormCtx = { model, editing, isEdit, f, key };

    const form = (
        <div class={inline ? "identity-form identity-form--inline" : "identity-form"}>
            <Show when={!inline}>
                <div class="identity-form-header">
                    <span>{isEdit() ? t("accountForm.editAccount") : t("accountForm.addAccount")}</span>
                    <CloseButton tooltip={false} onClick={() => model.cancelForm()} />
                </div>
            </Show>

            <div class="identity-form-body">
                <Show when={model.formErrorAtom()}>
                    <div class="identity-form-error">{model.formErrorAtom()}</div>
                </Show>

                <NameField f={f} />
                <Show when={!chosen}>
                    <ProviderField f={f} />
                    <KindField f={f} />
                </Show>

                <FormField label={t("accountForm.label.displayName")}>
                    <TextInput
                        class="identity-input"
                        type="text"
                        value={f.displayName()}
                        onInput={(e) => f.setDisplayName(e.currentTarget.value)}
                        placeholder={displayNamePlaceholder(f.provider())}
                    />
                </FormField>

                <Show when={takesAddress(ctx)}>
                    <Field label={t("composerStrip.addressLabel")} description={t("composerStrip.addressHelp")} layout="compact">
                        <TextInput type="text" inputMode="email" maxLength={254} value={f.email()} onInput={(e) => f.setEmail(e.currentTarget.value)} />
                    </Field>
                </Show>

                <OAuthSection ctx={ctx} />
                <SecretAndContextSections ctx={ctx} />
            </div>

            <FormFooter ctx={ctx} />
        </div>
    );
    if (inline) return form;
    return (
        <div class="identity-form-overlay" onClick={(e) => e.target === e.currentTarget && model.cancelForm()}>
            {form}
        </div>
    );
}

/** The providers with one way to connect with a key (an API key): choosing it leaves nothing to pick. */
const SOLE_KEY_PROVIDERS: AccountProvider[] = ["anthropic", "openai", "agentmux"];

/**
 * Whether the person has already chosen the provider and the kind before the form opens, so it does not ask again: from
 * the connector's own card (a preset) or the account being edited, with a provider that has one key kind, an API key. A
 * custom account, or a provider with more kinds (GitHub, AWS), still asks for what is left to choose.
 */
function alreadyChosen(preset: AddPreset, editing: Account | null, f: FormFields): boolean {
    if (signsInElsewhere(editing)) return true;
    return (editing !== null || preset !== null) && SOLE_KEY_PROVIDERS.includes(f.provider()) && f.kind() === "api_key";
}

/** A sign-in this form does not run (a CLI's, or one made inside an agent): what it is for is settled there. */
function signsInElsewhere(editing: Account | null): boolean {
    return editing?.kind === "oauth" && !supportsOAuth(editing.provider);
}

/** An edit of a sign-in as it is, not one turned into a key: its names are saved without signing in again. */
function editsSignIn({ editing, f }: FormCtx): boolean {
    return editing()?.kind === "oauth" && f.kind() === "oauth" && f.provider() === editing()!.provider;
}

/** What the Name field suggests: the provider's own name, which follows the Provider select. */
export function namePlaceholder(provider: AccountProvider): string {
    return provider === "custom" ? t("accountForm.placeholder.nameCustom") : PROVIDER_LABELS[provider];
}

/** What the Display name field suggests: a GitHub login for GitHub, otherwise how the account is shown. */
export function displayNamePlaceholder(provider: AccountProvider): string {
    return provider === "github" ? t("accountForm.placeholder.githubLogin") : t("accountForm.placeholder.optional");
}

function NameField({ f }: { f: FormFields }): JSX.Element {
    return (
        <FormField label={t("accountForm.label.name")}>
            <TextInput
                class="identity-input"
                type="text"
                value={f.name()}
                onInput={(e) => f.setName(e.currentTarget.value)}
                placeholder={namePlaceholder(f.provider())}
                ref={(el) => focusOnOpen(el, { select: true })}
            />
        </FormField>
    );
}

function ProviderField({ f }: { f: FormFields }): JSX.Element {
    return (
        <FormField label={t("accountForm.label.provider")}>
            <select
                class="identity-select"
                value={f.provider()}
                onChange={(e) => {
                    const p = e.currentTarget.value as AccountProvider;
                    f.setProvider(p);
                    // Kinds are provider-specific; reset to a valid
                    // default for the new provider so the Kind select
                    // never shows a stale/invalid value.
                    f.setKind(defaultKindFor(p));
                }}
            >
                <For each={PROVIDER_CHOICES}>{(p) => <option value={p}>{PROVIDER_LABELS[p]}</option>}</For>
            </select>
        </FormField>
    );
}

function KindField({ f }: { f: FormFields }): JSX.Element {
    return (
        <FormField label={t("accountForm.label.kind")}>
            <select
                class="identity-select"
                value={f.provider() === "github" && f.kind() === "api_key" ? "pat" : f.kind()}
                onChange={(e) => f.setKind(e.currentTarget.value as AccountKind)}
            >
                {/* Browser-login path for OAuth-capable providers. */}
                <Show when={supportsOAuth(f.provider())}>
                    <option value="oauth">
                        {f.provider() === "github" ? githubAppKindLabel() : t("accountForm.kind.oauth")}
                    </option>
                </Show>
                {/* GitHub has no API key apart from a token: an account saved as one shows as the token. */}
                <Show when={f.provider() === "github"}>
                    <option value="pat">{githubTokenKindLabel()}</option>
                </Show>
                <Show when={f.provider() === "aws"}>
                    <option value="role">{t("accountForm.kind.iamRole")}</option>
                    <option value="env_ref">{t("accountForm.kind.envReference")}</option>
                </Show>
                <Show when={f.provider() === "openai"}>
                    <option value="api_key">{t("accountForm.kind.apiKey")}</option>
                </Show>
                <Show when={f.provider() === "anthropic"}>
                    <option value="api_key">{t("accountForm.kind.apiKey")}</option>
                </Show>
                <Show when={f.provider() === "custom"}>
                    <option value="api_key">{t("accountForm.kind.apiKey")}</option>
                    <option value="env_ref">{t("accountForm.kind.envReference")}</option>
                    <option value="pat">{t("accountForm.kind.token")}</option>
                </Show>
                <Show when={f.provider() === "agentmux"}>
                    <option value="api_key">{t("accountForm.kind.apiKey")}</option>
                </Show>
            </select>
        </FormField>
    );
}

function OAuthSection({ ctx }: { ctx: FormCtx }): JSX.Element {
    const { model, editing, f } = ctx;
    // The account being edited, when it was connected with service OAuth
    // here: its OAuth path re-authorizes it.
    const reauthTarget = (): Account | null => {
        const e = editing();
        return e && e.provider === f.provider() && isServiceOAuthAccount(e) ? e : null;
    };
    return (
        // OAuth (browser login) replaces the secret/key sections —
        // on success the backend creates the keychain-backed account
        // itself, so this form's secret-ref + Save path is skipped.
        // Editing an account connected that way authorizes it
        // again rather than making a second one.
        <Show when={f.kind() === "oauth" && !signsInElsewhere(editing())}>
            <OAuthConnectPanel
                provider={f.provider()}
                name={f.name}
                accountId={reauthTarget()?.id}
                scopes={reauthTarget() ? reconnectScopes(reauthTarget()!) : undefined}
                clientIdHint={reauthTarget()?.context.oauth_client?.client_id}
                // "Use AgentMux's GitHub App" connects the App (a new account, or one the App made), whatever
                // client the person saved; an account made with their own client reconnects with it.
                useBuiltinClient={f.provider() === "github" && (!reauthTarget() || isBrokeredGithub(reauthTarget()!))}
                onConnected={() => model.cancelForm()}
            />
        </Show>
    );
}

function SecretAndContextSections({ ctx }: { ctx: FormCtx }): JSX.Element {
    const { f } = ctx;
    return (
        <Show when={f.kind() !== "oauth"}>
            {/* Secret storage */}
            <FormField label={t("accountForm.label.secretBackend")}>
                <select class="identity-select" value={f.secretBackend()} onChange={(e) => f.setSecretBackend(e.currentTarget.value as SecretRef["backend"])}>
                    <option value="keychain">{t("accountForm.backend.keychain")}</option>
                    <option value="env">{t("accountForm.backend.env")}</option>
                    <option value="secrets_manager">{t("accountForm.backend.secretsManager")}</option>
                    <option value="plaintext_dev">{t("accountForm.backend.plaintext")}</option>
                </select>
            </FormField>

            {/* ── Secure key lifecycle (keychain backend) ── */}
            <Show when={f.secretBackend() === "keychain"}>
                <KeychainKeySection ctx={ctx} />
            </Show>

            <SecretBackendFields f={f} />
            <ProviderContextFields f={f} />

            <FormField label={t("accountForm.label.notes")}>
                <TextInput class="identity-input" type="text" value={f.description()} onInput={(e) => f.setDescription(e.currentTarget.value)} placeholder={t("accountForm.placeholder.notes")} />
            </FormField>
        </Show>
    );
}

function KeychainKeySection({ ctx }: { ctx: FormCtx }): JSX.Element {
    const { editing, key } = ctx;
    return (
        <Show
            when={key.keyReplacing()}
            fallback={
                <div class="identity-key-locked">
                    <span class="identity-key-masked">
                        {editing()?.context.masked_tail ?? "••••••••"}
                    </span>
                    <span class="identity-key-locked-note">
                        {t("accountForm.keyLockedNote")}
                    </span>
                    <Button
                        class="identity-btn identity-btn-secondary"
                        onClick={() => key.setKeyReplacing(true)}
                    >
                        {t("accountForm.replaceKey")}
                    </Button>
                </div>
            }
        >
            <KeyEntry ctx={ctx} />
        </Show>
    );
}

function KeyEntry({ ctx }: { ctx: FormCtx }): JSX.Element {
    const { f, key } = ctx;
    const validationEndpoint = (): string | undefined => KEY_VALIDATION_ENDPOINT[f.provider()];
    return (
        <>
            <FormField label={t("accountForm.label.keyToken")}>
                <TextInput
                    class="identity-input"
                    type="password"
                    autocomplete="off"
                    spellcheck={false}
                    value={key.keychainKey()}
                    onInput={(e) => key.setKeychainKey(e.currentTarget.value)}
                    placeholder={t("accountForm.placeholder.key")}
                />
            </FormField>
            {/* §5.1 egress transparency — placed at the point of action */}
            <Show
                when={validationEndpoint()}
                fallback={
                    <div class="identity-key-egress-note">
                        {t("accountForm.egress.noValidator", {
                            provider: PROVIDER_LABELS[f.provider()],
                            button: t("accountForm.saveWithoutValidating"),
                        })}
                    </div>
                }
            >
                <div class="identity-key-egress-note">
                    <Rich
                        k="accountForm.egress.validator"
                        params={{ button: t("accountForm.validateSave"), endpoint: validationEndpoint() ?? "" }}
                    />
                </div>
            </Show>
            <Show when={key.keyError()}>
                <div class="identity-form-error">{key.keyError()}</div>
            </Show>
            <div class="identity-key-actions">
                <Show when={validationEndpoint()}>
                    <Button
                        tone="accent"
                        class="identity-btn identity-btn-primary"
                        disabled={key.keyBusy()}
                        onClick={() => submitKey(ctx, true)}
                    >
                        {key.keyBusy() ? t("accountForm.validating") : t("accountForm.validateSave")}
                    </Button>
                </Show>
                <Button
                    class="identity-btn identity-btn-secondary"
                    disabled={key.keyBusy()}
                    onClick={() => submitKey(ctx, false)}
                    title={t("accountForm.saveWithoutValidatingTitle")}
                >
                    {t("accountForm.saveWithoutValidating")}
                </Button>
            </div>
        </>
    );
}

function SecretBackendFields({ f }: { f: FormFields }): JSX.Element {
    return (
        <>
            <Show when={f.secretBackend() === "env"}>
                <FormField label={t("accountForm.label.envVar")}>
                    <TextInput
                        class="identity-input"
                        type="text"
                        value={f.secretEnvVar()}
                        onInput={(e) => f.setSecretEnvVar(e.currentTarget.value)}
                        placeholder="GH_TOKEN"
                    />
                </FormField>
            </Show>

            <Show when={f.secretBackend() === "secrets_manager"}>
                <FormField label={t("accountForm.label.secretPath")}>
                    <TextInput
                        class="identity-input"
                        type="text"
                        value={f.secretSmPath()}
                        onInput={(e) => f.setSecretSmPath(e.currentTarget.value)}
                        placeholder="my-app/credentials"
                    />
                </FormField>
                <FormField label={t("accountForm.label.jsonPath")}>
                    <TextInput
                        class="identity-input"
                        type="text"
                        value={f.secretSmJsonPath()}
                        onInput={(e) => f.setSecretSmJsonPath(e.currentTarget.value)}
                        placeholder=".gh-token"
                    />
                </FormField>
            </Show>

            <Show when={f.secretBackend() === "plaintext_dev"}>
                <div class="identity-form-warning">{t("accountForm.plaintextWarning")}</div>
                <FormField label={t("accountForm.label.value")}>
                    <TextInput
                        class="identity-input"
                        type="password"
                        value={f.secretValue()}
                        onInput={(e) => f.setSecretValue(e.currentTarget.value)}
                        placeholder={t("accountForm.placeholder.secretValue")}
                    />
                </FormField>
            </Show>
        </>
    );
}

/** Provider-specific context fields. */
function ProviderContextFields({ f }: { f: FormFields }): JSX.Element {
    return (
        <>
            <Show when={f.provider() === "github"}>
                <FormField label={t("accountForm.label.githubUsername")}>
                    <TextInput class="identity-input" type="text" value={f.ghUsername()} onInput={(e) => f.setGhUsername(e.currentTarget.value)} placeholder={t("accountForm.placeholder.githubLogin")} />
                </FormField>
                <FormField label={t("accountForm.label.scopes")}>
                    <TextInput class="identity-input" type="text" value={f.ghScopes()} onInput={(e) => f.setGhScopes(e.currentTarget.value)} placeholder="repo, workflow, read:org" />
                </FormField>
            </Show>

            <Show when={f.provider() === "aws"}>
                <FormField label={t("accountForm.label.awsProfile")}>
                    <TextInput class="identity-input" type="text" value={f.awsProfile()} onInput={(e) => f.setAwsProfile(e.currentTarget.value)} placeholder="dev" />
                </FormField>
                <FormField label={t("accountForm.label.roleArn")}>
                    <TextInput class="identity-input" type="text" value={f.awsRoleArn()} onInput={(e) => f.setAwsRoleArn(e.currentTarget.value)} placeholder="arn:aws:iam::123:role/dev-role" />
                </FormField>
                <FormField label={t("accountForm.label.region")}>
                    <TextInput class="identity-input" type="text" value={f.awsRegion()} onInput={(e) => f.setAwsRegion(e.currentTarget.value)} placeholder="us-east-1" />
                </FormField>
            </Show>

        </>
    );
}

function FormFooter({ ctx }: { ctx: FormCtx }): JSX.Element {
    const { model, isEdit, f, key } = ctx;
    return (
        <div class="identity-form-footer">
            <Button class="identity-btn identity-btn-secondary" onClick={() => model.cancelForm()}>
                {t("accountForm.cancel")}
            </Button>
            {/* OAuth connects via its own panel; the keychain *entry* path
                has its own Validate/Save buttons — hide the generic upsert
                in both. A locked keychain account (editing, not replacing
                the key) still uses this button for metadata-only saves;
                buildAccount preserves the keychain pointer + context. */}
            <Show when={editsSignIn(ctx) || (f.kind() !== "oauth" && (f.secretBackend() !== "keychain" || (isEdit() && !key.keyReplacing())))}>
                <Button tone="accent" class="identity-btn identity-btn-primary" onClick={() => (takesAddress(ctx) ? saveSignIn(ctx) : handleSubmit(ctx))}>
                    {isEdit() ? t("accountForm.save") : t("accountForm.addAccount")}
                </Button>
            </Show>
        </div>
    );
}

// The props stay together (not destructured): a destructured `label` would be read once, so a translated label
// would keep its language when the app's language changes while the form is open.
function FormField(props: { label: string; children: JSX.Element }): JSX.Element {
    return (
        <div class="identity-form-field">
            <label class="identity-form-label">{props.label}</label>
            {props.children}
        </div>
    );
}
