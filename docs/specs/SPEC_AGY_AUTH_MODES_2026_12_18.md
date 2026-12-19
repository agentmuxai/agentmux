# Spec: agy authentication modes

**Status:** active — mode copy is shipped in PR #10565; connector and spend-gate work remains
**Task:** #50556  
**Scope:** Public product behavior and documentation only

## Summary

The agy provider has three different ways to obtain model access. They must not
be presented as interchangeable sign-ins:

| Mode | What the person supplies | Where usage is charged or limited | When it runs out |
| --- | --- | --- | --- |
| **Account sign-in** | A Google account used by agy | The account's provider quota or plan | The agent reports the provider limit and the person can wait for reset, change account, or choose another mode |
| **Vertex** | A Google Cloud project selected through AgentMux | That project's billing account and any trial credit | The agent reports that the project cannot serve the request; no request is sent until the project is usable again |
| **Gemini API key** | A Gemini API key from AI Studio | The AI Studio account's prepaid balance and limits | The agent reports the AI Studio limit and stops sending requests |

The UI and docs must explain that “free” or “trial” means a provider or
project allowance, not an unlimited AgentMux allowance. Before the first
request that may incur a charge, AgentMux must show the selected mode, the
owner that is billed, and the configured cap (if any).

## Entry points and language

### Sign-in panel

- **Login** opens the browser flow only.
- **Login via terminal** is the only action that opens a terminal sign-in.
- A failed browser launch must not silently open a terminal. It must explain
  that the person can choose **Sign in with terminal** explicitly.
- Vertex and Gemini API key are configuration actions, not login actions. They
  must have separate labels, descriptions, and success states.

### Agent creation and account pickers

The agy picker offers three explicit choices:

1. **Sign in with Google account** — browser sign-in; explains account quota.
2. **Use Vertex AI project** — choose or connect a Cloud project; explains
   project billing and trial credit.
3. **Use Gemini API key** — provide or select an AI Studio key; explains
   prepaid usage.

The picker must not call a project or key “login”, and it must not imply that
selecting Vertex requires a second CLI sign-in. A selected mode is visible in
the agent's account/route summary and in the unavailable panel when it fails.

## User note

The short note appears beside the mode selector and in the agy documentation:

> agy can use a Google account, a Vertex AI project, or a Gemini API key.
> A Google account uses that account's provider quota. Vertex uses the
> selected Cloud project's billing and trial credit. A Gemini API key uses the
> AI Studio account's prepaid balance. Choose the mode whose quota and billing
> owner you understand. When its allowance runs out, requests stop until you
> change the mode, add allowance, or wait for the provider reset.

The note must use the current product names and plain language. It should not
describe historical modes or internal credential files.

## End-to-end verification

Verification is performed on a fresh user and a fresh agy agent. Each row
requires setup, one successful agent turn, and an observation of the usage
owner. Never print a key, token, password, or one-time code.

| Mode | Setup | One-turn check | Usage observation | Status |
| --- | --- | --- | --- | --- |
| Account sign-in | Select **Sign in with Google account**, complete browser sign-in, and bind the account to a fresh agent | Ask for a short harmless response | Provider account quota/limit identifies the signed-in account | Pending fresh-user run |
| Vertex | Select **Use Vertex AI project**, choose a project with usable trial credit or billing, and bind it to a fresh agent | Ask for a short harmless response | Cloud project usage identifies the selected project | Pending connector implementation |
| Gemini API key | Select **Use Gemini API key**, choose or add a key, and bind it to a fresh agent | Ask for a short harmless response | AI Studio usage identifies the key's project/account | Pending fresh-user run |

The verification report records the build, provider mode, result, and the
usage surface observed. It records no secret material. If a row cannot run,
the report names the blocking account, consent, billing, or product gap rather
than claiming success.

## Vertex through Connectors

Selecting Vertex should not open a second agy login. The intended flow is:

1. The person opens **Connectors → Google** and signs in there.
2. AgentMux asks for the Cloud project needed for Vertex and shows the project
   and billing warning before enabling it.
3. The person selects an existing project (or creates one in Google's own
   flow), then returns to AgentMux.
4. AgentMux gives the agy request a short-lived, least-privilege credential
   without exposing a key to the person or the agent.

The connector must request only the Google scope required for the selected
Cloud operation. `cloud-platform` is sensitive: the consent copy must name
Vertex and project access, and the implementation must not use a broad
administrator token as a substitute for a scoped request. Whether the
unverified Google OAuth app can request this scope for people outside the
100-user testing cap must be confirmed before release. If Google blocks the
consent, the UI must say that Connector-based Vertex is unavailable and must
not fall back to a hidden account or API-key route.

A project with no billing or no remaining trial credit is a configuration
failure, not a login failure. The agent must show the project and the action
needed, and must not issue a billed request while the person is only viewing
the setup panel.

Credential construction, token lifetime, service-account details, and the
admin-token threat model belong in the private implementation/security note,
not in this public spec. The non-negotiable public behavior is that raw
credentials never enter agent context or user-visible logs.

## Spend control

Vertex must have a product-level spend cap before it can make billed calls.
The current planned cap is **$150 per month**; it is a safety limit, not a
promise that Google will charge exactly that amount. The cap owner and reset
date are visible in settings. A request that would exceed the cap is blocked
locally with an explanation.

Changing the cap, enabling a new billed project, or otherwise creating new
spend requires confirmation from the person who owns the account. The
confirmation is a panel inside the relevant settings area, not a window
modal. The person sees it before the first billed use, before a cap change, and
before a new billed project, including:

- mode: Vertex;
- project and billing owner;
- trial-credit versus paid usage;
- monthly cap and current configured value; and
- what happens when the cap or project allowance is exhausted.

Account sign-in and Gemini API-key modes show their provider limits and
billing owner even when AgentMux itself does not control the limit. They never
silently switch to a billed mode after their allowance is exhausted.

## Acceptance criteria

- Normal **Login** is browser-only; only **Login via terminal** opens a terminal.
- The three agy modes have separate entry points, copy, status, and failure
  messages in the app and in agentmux-docs.
- A fresh-user verification table exists for all three modes, with unknown or
  blocked rows explicitly marked.
- Vertex selection is connector-based and does not require a second agy CLI
  login.
- No raw credential is shown to an agent, in logs, or in the public docs.
- Vertex billed use is capped at the approved value and is explained before
  the first billed request.
