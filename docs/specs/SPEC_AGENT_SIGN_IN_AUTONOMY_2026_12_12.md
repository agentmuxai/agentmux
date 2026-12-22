# Spec: agent sign-in autonomy: a built-in authenticator, leases for real accounts, and tests that sign in only through the AgentMux browser

**Status:** active — approved; sections 3 and 5 (leases) are superseded by `SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md` (a use goes ahead on the agent's reason; no lease is made, and the lease code is deleted); built in slices (task #49939; the Vault part is #49972): the lease record, the `lease` action, and a lease's effect on `Browser signin` are the first PR that commits this file. Owner: AgentX. Revised the same day: the operator settled that the agent never holds the secrets and that autonomy is a **lease** (sections 3 and 5 now make the lease the one mechanism); research findings are in section 13.

## 1. Goal and non-goals

**Goal.** An agent can run a sign-in end to end inside an AgentMux Browser pane, including the second factor, with nobody at the desk, so that automated testing no longer needs a person for sign-ins. The person's control is a manual, time-limited, audited switch, not a per-use click. Every login a test triggers (the harness CLIs and the sites under test) opens in the AgentMux browser, not in an external Chrome.

**What changes for the person:** an account is switched on once, knowingly, for one agent and a time. After that the agent signs in without asking.

**Non-goals.**
- No cloud is needed for any of it. A cloud (the managed Vault) is only an optional backup and sync of the keys across a person's own machines.
- The person-driven screen-mode browser (`SPEC_SIGN_IN_BROWSER_PERSON_DRIVEN_SCREEN_MODE_2026_11_22.md`, R1 to R4) stays exactly as it is: no agent attach, no agent credentials. This spec is about the **agent-driven Browser pane** only. The two never share a profile, a Vault grant or a code path.
- No hiding of automation from a site (no spoofing of the browser's identity, no stealth patches). If a site refuses the AgentMux browser, that is a recorded result (section 9), not something to defeat.
- Master accounts (a cloud provider's root sign-in, an identity provider's super-admin, the sign-in that owns the person's mailbox recovery) are never leasable.
- Passkeys already held by the person's phone or password manager cannot be exported and are not imported (section 4.3).

## 2. What exists today (read from current main)

- **Vault:** a `login` entry has parts `password` and `totp`; seeds are stored and imported (Bitwarden, KeePass, 1Password). **Nothing computes a code.** No passkey kind (importers skip passkeys), no backup-code kind.
- **Sign-in injection:** `Browser signin` with a Vault entry makes srv ask the person (Allow once, Always for this agent on this site, Deny); srv then tells the window to type the user name and password into a same-origin form. The agent sees only the entry's name and site. It stops, typing nothing, when the page asks for a passkey, a code or a captcha. Grants are `agent:<uid>|fill|<site>` and `signin:<uid>|...`.
- **Audit:** hash-chained activity rows with no values. No screenshot per use.
- **Browser pane:** an in-process DevTools client in the CEF host (Runtime, Page, Input, DOM, Accessibility, Fetch, Emulation, Target). The WebAuthn domain is never called. Whether this CEF build exposes it is **unproven** (section 9).
- **Harness logins:** `cli_login.rs` runs `<cli> auth login`, extracts the URL and opens it with `open_url_in_default_browser`: always the system browser. No login runner honours `BROWSER`.
- **Earlier plan:** `SPEC_VAULT_AGENTS_ENTER_CREDENTIALS_WHEREVER_ASKED_2026_11_16.md` D3 plans a TOTP part for `signin`, asked every time. This spec builds D3 and adds the "no ask" tier for test accounts and leases.

## 3. Account tiers

| Tier | Who | Agent use |
|---|---|---|
| **Test** | An entry tagged `test-account` by the person (a throwaway or a dedicated test account) | The agent **takes out a lease at once, with no ask** (short default limits), and signs in, uses codes and passkeys within it. Audited. |
| **Leased** | A real account | The agent **asks for a lease** (a card in its pane); the person approves the limits once; then autonomous inside them (section 5). Sensitive steps need a fresh yes. |
| **Master** | Flagged `master` in the entry | Never leasable. Always the person's step. |
| **Other** | Everything else | As today: asked on each use. |

**One mechanism: the lease.** Every autonomous sign-in happens under a lease record (agent, entry, sites, expiry, daily cap). For a Test entry the Vault issues the lease itself on the agent's request, under the tag's default limits (24 hours, 50 sign-ins a day, the entry's own site); for a Leased account the person approves the card. The agent never holds the password, passkey, seed or code in either case: it holds a lease, and the browser performs the sign-in. Tagging an entry `test-account`, flagging one `master` and approving a real account's lease are the person's clicks in the Vault pane (an agent may propose a tag); this is not a new gate on agents, it is the same switch the person already holds for sharing an entry.

## 4. The built-in authenticator (no cloud)

### 4.1 One-time codes (TOTP): first

- srv computes the code from the entry's `totp` seed (RFC 6238; SHA-1, SHA-256 and SHA-512; 6 or 8 digits; 30 or 60 second step; `otpauth://` parameters kept). The seed never leaves srv and is never returned to any agent.
- `Browser signin` takes `part: "totp"`. srv hands the window the current code, once; the window types it into a code field **on the entry's exact origin** and nowhere else. The agent gets `typed` or a refusal, never the digits.
- A code is made at the moment of use (it is not cached), and a second use in the same step is refused so a page cannot make the agent replay it.
- Test tier and a valid lease: no ask. Other tier: asked each time, no "Always" (as D3).
- **The person brings the seed in** with "Add one-time code" in the Vault pane, never through an agent: a QR code pasted from the clipboard or dropped as an image is read in the pane (the image stays in memory and is never saved or sent on), or a link or key is pasted as text. It reads `otpauth://totp/` links, an authenticator's `otpauth-migration://offline` export (several accounts in one link, several links in a row), and a bare base32 key. srv keeps the keys for 15 minutes under a token and answers with the issuer and account name of each account, never a key; the person ticks the accounts and picks the login of each, and each key is attached as that login's `totp` part. A login flagged `master` takes no key (its password and code on one computer are one factor). Each addition is a history line with no key in it. A login that holds no password cannot be made here: the login comes first. Scanning with the camera is a later addition.

### 4.2 Other second factors, in order of preference

1. **Move the account to a code or a passkey.** Most services that offer SMS also offer one of the two. For test accounts this is the rule: a test account is only created on, or moved to, a service factor we can automate.
2. **Email codes.** A `signin` part `email-code`: srv reads the newest mail from the Gmail connector that matches the entry's allowed sender and subject, extracts the code and types it. The agent never sees the mail body or the code; only mail that arrived after the sign-in began and matches the allowed sender counts.
3. **Backup codes.** A new Vault kind `backup-codes` (a list of single-use codes). `signin` part `backup-code` types the next unused one and marks it used. Used codes are shown to the person as spent.
4. **SMS.** In order: (a) move off SMS, (b) a dedicated receiving number: a spare Android phone running AgentMux Mobile that forwards matching texts to the Vault's `sms-code` part (internal and test use only; store policy for apps that read texts rules it out as a product feature), or a virtual number with a small receiver; (c) otherwise a person's step, named in the task. SIM swap is a known attack on SMS, so SMS is never the only factor on a leased real account.

### 4.3 Passkeys

- **How:** the Browser pane runs a **virtual authenticator** (Chromium's WebAuthn DevTools domain: `WebAuthn.addVirtualAuthenticator` with an internal transport, resident keys and user verification on, automatic presence simulation on). To the site it is a platform authenticator. Nothing is injected into the page and nothing about the browser is hidden.
- **Storage:** a new Vault kind `passkey` holds the credential (relying-party id, credential id, user handle, private key, sign count). When a site creates a passkey in a pane, the window reports the credential to srv, which stores it; when a pane starts for an entry's site, srv gives the window its credentials to load into the authenticator. The private key travels only between srv and the window process, never to an agent.
- **Registration:** a passkey the person made on another device cannot be moved here (they are not exportable). The account gets a **new** passkey registered with the AgentMux authenticator: for a test account, the agent does it (part of account setup); for a real account, it is one step of switching the lease on (section 5), done by the person or by the agent under a fresh yes.
- **Sync:** the keys sit in the Vault, so they follow the Vault. The managed Vault may back them up and sync them across the person's machines; without it they live on one machine and a lost machine loses them (the account keeps its other factors).
- **The authenticator is per pane and per attached session** (section 13.5): the host keeps one DevTools session attached to each pane that has passkey use on, creates the authenticator when the pane starts, loads the leased entry's credentials, and writes a new credential to the Vault from the `credentialAdded` event.
- **If the WebAuthn domain turns out unavailable in a release build or through the in-process client** (section 9), passkeys wait, and password plus TOTP carries the first slice. No page script that fakes `navigator.credentials` is built: it is detectable, breaks attestation and is a form of hiding.

## 5. Leases for real accounts

A **lease** is a record for one entry and one agent. The agent asks for it (a Vault action, `lease`, with the entry, the sites and a reason; the answer is the lease's id and limits, or `pending` while the person decides, or `declined`); the person approves, shortens or declines it on a card in the Vault pane, and can create one themselves. A Test entry's lease is issued by the Vault without a card (section 3).

- **Agent** (one), **sites** (exact origins; the entry's own site by default), **expiry** (default 8 hours, at most 7 days), **daily cap** on sign-ins (default 10), and an optional **allowed hours** window.
- It extends the existing grant (`agent:<uid>|fill|<site>`) rather than adding a second system: the grant gains `tier`, `expires_at`, `cap_per_day`.
- **The agent never holds the password, passkey, seed or code.** The browser performs the sign-in. The outcome for the agent is the same as having them; the difference is that nothing can be copied out, logged or pasted somewhere else.
- **The leased session lives in a lease profile.** The pane uses a profile made for the lease; when the lease ends or is turned off the profile is deleted, so the signed-in session ends with it. (Test-tier entries keep the agent's normal named profile, so a sign-in survives a restart.)
- **Sensitive steps need a fresh yes even inside a lease:** changing or adding a sign-in method (password, passkey, phone, recovery), security settings, billing and payment, deleting the account or its data, sending mail or posting as the person, granting a third party access. Enforcement, honestly stated: a list of path and host patterns per well-known provider (blocked in the lease pane until the person approves one step), plus the approval card for anything the agent flags itself. This is a guard rail, not a proof: a site we have no patterns for is covered only by the lease's site list and expiry. The spec states this limit in the lease card.
- **Turning off:** one click in the Vault pane (and by the person's message to any agent that holds a lease) ends it at once, closes the lease panes and deletes the lease profile. Expiry does the same.

### 5.1 What the person sees before switching an account on

A card in the Vault pane, in words, naming the entry, the agent, the sites, the time and the cap. It states: what the agent can do (sign in, and act as that account in the listed sites, until the time ends); what it cannot do without asking (the sensitive list); that the agent will not see the password, passkey or codes; that every sign-in is recorded with a picture of the page; and how to turn it off. Master accounts show "cannot be leased". A confirm, not a modal: a panel inside the Vault entry.

### 5.2 Audit

Every sign-in, code use, passkey use, lease start, end and refusal writes a row in the existing hash-chained activity log (agent, entry, site, step, outcome; no values). Each sign-in also stores **one screenshot of the pane after the step**, kept locally, referenced by hash from the row, and shown in the entry's history. Screenshots are kept 30 days by default and are visible only to the person. A cap hit, an off-list site and a refused sensitive step are rows too.

## 6. Test mode: the AgentMux browser is the only sign-in browser

- A setting `Test mode: open sign-in pages in the AgentMux browser` (off by default; product users keep their own browser). When on, the host opens the URL it already extracts (`cli_login.rs`, `extract_auth_url`) in a Browser pane **opened by the agent that ran the login** (srv's `handle_ui_browser_open` path plus `browser_owner::record`, so that agent owns and can drive it) instead of calling `open_url_in_default_browser`. The frontend's first-choice path (`openOAuthBrowserPane` calls the system browser first) takes the same switch.
- **`BROWSER` alone is not enough** (section 13.2): the harness CLIs honour it only on Linux, and only Hermes honours it everywhere. So the switch also keeps each CLI from opening a browser itself, per harness, using what each documents: a print-URL or device-code flag (`agy login --no-browser`, `NO_BROWSER=true` for the Gemini CLI, `--device-auth` for Codex and Grok, `--device-code` for Copilot, `--no-browser` for Hermes), and for Claude Code the printed paste-code URL. Where a CLI offers no such switch on Windows or macOS (Claude Code, Pi), the child may still open the system browser too: that is **unproven** and is the first thing the first slice measures (section 9, item 4).
- Loopback logins (Claude Code, Codex, Gemini, Pi, Grok's browser mode) redirect to `127.0.0.1`. A pane on the same machine can reach it only if the pane's network policy lets it (unproven, section 9 item 5). Device-code and paste-code flows do not need it and are preferred in test mode.
- The pane's existing address policy applies. The person-driven screen-mode browser is not part of test mode.

## 7. Warnings and manual enable (summary)

Test tier: the person tags an entry `test-account` and sees the same style of card (what it allows, how to undo). Leases: section 5.1. Both are switched on by the person's click in the Vault pane and are visible in one list ("Accounts agents can use without asking"), with the time left, today's use, and a **Turn off** button each.

## 8. Risks and how the design answers them

| Risk | Answer |
|---|---|
| **Prompt injection from a page** makes the agent do something inside a signed-in session | The lease's site list and expiry; the sensitive-step list needs a fresh yes; the agent never has a secret to leak; lease profile deleted at the end. Residual: an injected page on a listed site can still act inside that site. Leases on real accounts should be short. |
| **A stolen session** (cookies in a profile) | Lease profile deleted at expiry; test profiles hold only throwaway accounts; profiles are local and never read by another agent (existing rule). |
| **One factor defeats another** (the same machine holds password, passkey and seed) | That is true and is the trade the person accepts when they switch it on; therefore master accounts are excluded, SMS is never the only factor, and real accounts get leases, not standing access. |
| **SIM swap** on SMS | SMS avoided; never the only factor on a leased account. |
| **An agent tags its own test account to get autonomy** | Tagging and leasing are the person's click; an agent may only propose. |
| **A site detects the embedded browser and refuses** | Recorded as a result, no spoofing (section 9). |
| **The Vault copy of a private key is stolen** | Same protection as every Vault value (the OS-protected store); passkey values are never returned by `show` or `list`. |

## 9. Unproven items (settle in the first slice, one short run each, on a testbed host, 30-minute cap)

1. **Is the WebAuthn DevTools domain available in this CEF build?** One call (`WebAuthn.enable`, `addVirtualAuthenticator`) from the in-process client. If not, passkeys wait for a CEF update or a different route, and the rest proceeds.
2. **Does the target service accept the AgentMux browser for sign-in?** Try the test account on one provider's sign-in with password plus code. If a provider refuses an embedded Chromium, record it and keep that provider's logins as a person step; do not change the browser's identity to pass.
3. **Does a virtual authenticator pass a real site's passkey registration and sign-in?** One public demo site first, then a test account (item 1 is done: yes, on the dev debug port, section 13.5; item 2 is done for password-only: yes; what is left of item 3 is the same sequence through the in-process client of a release build, and then a test account).
4. **When the host opens the login URL in a pane, does the harness CLI also open the system browser on its own (Windows, macOS)?** Per harness; Claude Code and Pi have no flag to prevent it.
5. **Can a pane reach a harness's loopback callback (`127.0.0.1:<port>`)** under the pane's network policy?

## 10. Smallest first slice, and tests

**Order (the lease is first-class, so it comes in the first slice):**

**Slice 1 (removes a person from a test run, and has the lease and audit that the rest hang on):**
1. **The lease record** (Vault): `tier`, `expires_at`, `cap_per_day` and a use counter on agent grants (section 13.4: grants have none today), the `lease` action (agent asks; Test entries are issued at once), the Vault card for the person's approval and a "Turn off" list, and lease expiry that deletes the lease profile.
2. **Audit with a picture:** a host-initiated screenshot of the pane after each sign-in (CDP `Page.captureScreenshot`, secret fields masked as the `UI` screenshot does), stored locally, its hash in the history row's `refs`.
3. TOTP generation in srv and `signin part: "totp"`, under a lease.
4. Test mode for harness logins (section 6), starting with the harnesses that have a device-code or print-URL flow.

**Slice 2:** the virtual authenticator and the `passkey` kind (the domain works on a dev build; slice 2 starts by proving it through the in-process client), the sensitive-step list, the lease profile. **Slice 3:** `backup-codes` and email codes. **Last, and only on a real need:** the SMS receiver (section 13.3).

**Tests.** Unit: TOTP against the RFC 6238 vectors for all three hashes and digit counts; code typed only on the entry's exact origin; second use in one step refused; test tier and lease checks (expired, over cap, off-list site, master flag); `show`/`list` never return a seed or passkey value. Integration: `cli_login` opens a pane, owned by the calling agent, when test mode is on, and the system browser when off; `BROWSER` helper refuses a non-https address. Real run (once, on a testbed host): the harness login catalog signs in with no person present, and the audit shows a row and a screenshot for each step.

**How QTest uses it:** with a test account tagged and test mode on, the sign-in catalog task (#49889) runs unattended: each harness login opens in a pane the harness's agent drives, signs in with password plus generated code, and the run reports from the audit rows instead of asking a person.

## 11. Decisions for the person

1. **Settled (the operator):** the agent never holds the secrets; the browser does the sign-in, and the agent takes out a lease for the superuser power.
2. **Settled by the change above:** the lease is built in the first slice, and a Test entry's lease is issued without a card. (Recommendation if the operator wants it stricter: Test leases also need a card the first time per agent.)
3. **The sensitive-step list** (section 5): is it the right list, and should a real account's lease be shorter than the default 8 hours?
4. **Backup and sync of passkeys through the managed Vault**: on by default for people who use it, or off until switched on.
5. **SMS:** is a spare phone running AgentMux Mobile as a receiver acceptable for internal test accounts?

Items 3 to 5 are still open; the recommendations above stand.

## 13. Findings from the research (2026-12-12; read from current main, from vendor sources, and one live probe)

### 13.1 What the Vault, the browser and CEF have today

Same as section 2, plus: **no TOTP code is computed anywhere**; srv-core already depends directly on `hmac` and `sha2` (HMAC-SHA256 is used for grants and Jekt services), but RFC 6238's default is HMAC-SHA1, so TOTP needs `sha1` as a direct dependency and a small base32 decoder (neither `totp-rs` nor a base32 crate is in the lockfile). The in-process DevTools client never calls the WebAuthn domain; whether this CEF build exposes it is the pending probe (13.5).

### 13.2 Pointing each harness login at the AgentMux browser

AgentMux starts every harness login as a child CLI on the host (`crates/cef/src/commands/cli_login.rs`; pipe or PTY by harness; `extract_auth_url` takes the first https URL with oauth, auth or login), then opens the URL in the **system browser** through `open_url_in_default_browser`; the frontend's `openOAuthBrowserPane` also tries the system browser first and uses an unowned in-app pane only if that fails. Nothing sets or honours `BROWSER` for login children (it is refused as an agent-settable name). A srv path that opens an agent-owned pane exists (`handle_ui_browser_open` and `browser_owner::record`), so the host can use it. By harness (from the code, the vendors' sources and `--help`; nothing was logged in to):

| Harness | Flow in AgentMux | Opens a browser itself? | `BROWSER` | Print-URL or device flow |
|---|---|---|---|---|
| Claude Code | URL plus paste-back (PTY); also a loopback callback | Yes (bundled npm `open`: `open`, PowerShell `Start`, `xdg-open`) | Linux at most; not Windows or macOS | The login screen prints the URL; paste-code URL works in any browser |
| Codex | Loopback, port 1455 (falls back 1457) | Yes (Rust `webbrowser`) | Linux and WSL only | `codex login --device-auth` (beta) |
| Grok | Device code (`--device-auth`), no paste | Possibly | Linux only (same crate) | Device flow already used |
| Gemini CLI | URL; loopback `127.0.0.1` | Yes (npm `open`) | Not read by the code | `NO_BROWSER=true` (paste-code); skipped with `CI` or no display |
| agy (Antigravity) | `acp --login`, pastes a code | Not verified | Not verified | `agy login --no-browser` |
| Copilot | Device code (`--device-code`) | Can | Not documented | Device flow already used |
| Muse | Link and code, waits for Enter | Unknown | Unknown | Unknown |
| Pi | Terminal login; provider loopbacks (1455, 8085, 51121) | Yes (`open`/`start`/`xdg-open`) | Linux via `xdg-open` only | Paste the redirect or code |
| Hermes | Terminal | Yes (Python `webbrowser`) | **Yes, every platform** | `--no-browser` |

Consequences: (a) the host, not `BROWSER`, must be the route: it already has the URL, so it opens it in the owner's pane; (b) the CLI's own opener is the remaining leak on Windows and macOS for Claude Code and Pi (no flag), which the first slice measures; (c) device-code and paste-code flows work in any browser and are the preferred test-mode flows; (d) loopback flows work in a pane on the same machine only if the pane may reach localhost, which is unproven (a different browser *context* is documented to fail; a different browser *instance* on one machine should not). Hermes is the only harness where a `BROWSER` helper works as designed.

### 13.3 Second factors by e-mail, SMS and what the connector gives

- **Gmail connector:** read scope is `gmail.readonly` only (restricted: offered to a client the person brought, so an own or org OAuth client is required); actions `search_threads` (newest first, subject, sender, date, snippet), `get_thread` (the full body, **returned to the caller**), `list_labels`. Grants are per agent with a read or write level and no expiry. There is **no path that reads a mail body inside srv without returning it to the agent**; `mask_codes` hides digits in snippets only. The `email-code` part therefore needs a new srv-internal function (search by allowed sender and subject, read, extract the code, hand it to the window) that never returns the body or the code to the agent. It is feasible, small, and not built.
- **AgentMux Mobile:** Android and iOS; permissions are network, multicast and camera only; **no SMS, no notification listener, no inbound text channel** (push exists only from agent to phone). An SMS receiver means a new Android permission (SMS or a notification listener), a new inbound path to the Vault, and an app-store policy question; it is a real build, so SMS stays last and is avoided by choosing test accounts that offer codes or passkeys.
- **Test accounts:** a test account with only a password is not a test of codes or passkeys. A second factor must be enrolled on a test account before slice 1's TOTP can be exercised end to end; a provider's enrolment may ask for a phone number, which is a person's step. A site that accepts app-based codes with no phone is the alternative.

### 13.4 Lease audit with screenshots

- Screenshots exist only as the `UI` tool's `screenshot` (an agent's call; handler redacts secret fields and writes a PNG under the mux data folder) and as frames of an agent-started `UI record` session. Nothing takes one on srv's own initiative. The CEF host has the capture (`Page.captureScreenshot`, in `canvas_clip.rs`) and the masking (`hidden_secrets.rs`), so a host-initiated capture after a sign-in is a small addition.
- A history row (`VaultActivityRow`: seq, at, entry, actor, action, target, outcome, version, host, reason, `refs` (a JSON array of short references), previous hash, hash) has **no image field**; the screenshot's hash and file name go in `refs`.
- Grants (`agent_grants.rs`, table `db_vault_grants`: entry, origin, granted_at) have **no expiry, no daily cap and no use counter**, and Personal and Cards kinds are excluded from agent grants. The lease therefore needs a schema change (columns above) and a decision on whether Personal-vault entries may be leased (the test account sits in the Personal vault).

### 13.5 The three probes

1. **Does the AgentMux browser pass a real site's sign-in? Done: yes, for password only.** On a test account, in a Browser pane of an agent's own profile, a major provider's sign-in page loaded, `Browser signin` typed the user name and then the password from the Vault, and the provider went straight to the account page: no captcha, no "browser not secure" refusal, no second step (no second factor was enrolled on the account). So an embedded Chromium is accepted for this flow today; what the provider does when a second factor exists is untested. No Vault value was read.
2. **WebAuthn DevTools domain in this CEF build, and a virtual authenticator registering and signing in on a public demo site: done, yes.** Run on a testbed host on a dev build of the v0.60.73 tag (CEF/Chromium 156.0.8078.129), in a real AgentMux Browser pane at a public passkey demo site, through the dev debug port, one CDP session, about 20 seconds. Every call answered ok:
   - `WebAuthn.enable`, then `WebAuthn.addVirtualAuthenticator` (ctap2, internal transport, resident keys, user verification on, automatic presence simulation on). On the page `PublicKeyCredential` exists and `isUserVerifyingPlatformAuthenticatorAvailable()` is true.
   - Register with a made-up user name: event `WebAuthn.credentialAdded` arrived in about 120 ms, page said success. Authenticate: event `WebAuthn.credentialAsserted` (sign count 1 to 2), page said logged in.
   - `WebAuthn.getCredentials` returned one credential with: credentialId (32 bytes), isResidentCredential, rpId, privateKey (48 bytes, never printed), userHandle, signCount, backupEligibility, backupState, userName, userDisplayName. The `credentialAdded` event carries the full record, so capture needs no polling.
   - **Constraint found:** the authenticator lives only while the CDP session that enabled it stays attached. The in-process client must therefore hold one attached session per pane for the pane's whole life (and re-add the authenticator and its credentials on a pane restart).
   - **Not tested:** a release build and the in-process client path (`SendDevToolsMessage` on the pane's browser) instead of the dev debug port. The first slice proves it with the same sequence from the host (section 9, item 3).
3. **Per-harness: does the child open its own browser when the host also opens one, and can a pane reach a loopback callback: not run.** It needs a real login for each harness (a person's or a test account's sign-in), so it is queued behind the second-factor test account and is the first measurement of slice 1.

## 12. Coordination

Browser pane and Vault sign-in: Agent1 (browser) and Wren (Vault). The `cli_login.rs` and `BROWSER` helper: whoever owns harness logins (ask AgentY). The Gmail connector for email codes: the connectors seat.
