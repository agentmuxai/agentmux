# Spec: Vault authenticator codes (bring them in every common way, generate them for use) and passkeys (a built-in authenticator in the Browser pane)

**Status:** active — approved with every decision taken as recommended. Shipped: a replaced code key is kept 7 days (PR #10274); slice 1, code generation (PR #10289); slice 2a, import by file (`add_code`, the QR reader, the Aegis, 2FAS and `otpauth` readers, the checks at every door, the duplicate rules); slice 2b, `Browser capture` into a login's code key (the key as text, or read out of a QR picture); slice 2c, the pane takes text files and Aegis and 2FAS backups and asks for the password of a protected one. Slice 3 (passkeys, prove and register) shipped: the `passkey` kind, `Browser passkey` with modes `signin`, `register` and `result`, and the pane's authenticator (PR #10341), and a check after arming that the page finds the authenticator (PR #10352). A real run on a testbed registered a passkey and signed in with it on that build. Slice 3b shipped: the pane lists a login's passkeys under it, and the key of a passkey is shown to no one, not even the person (PR #10349). Slice 4 shipped: passkey import from a Bitwarden JSON export, a KeePassXC database and a KeePassXC `.passkey` file, ES256 only, kept for the browser profile chosen in the preview (PR #10351). The three formats' field names and encodings were checked against each program's own source, and a KeePassXC-readable database built to that shape was opened by KeePassXC itself; no real export from either program has been imported through the pane (the pane's file dialog is chosen by the person only, so a run needs someone at the machine), and a real Bitwarden export is not checked. Verified 2026-12-17.
**Area:** Vault, Browser pane

## 1. Goal and non-goals

**Goal.** A person's second factors live in the Vault and work for their agents the way their passwords do. Two parts:

1. **Authenticator codes.** The person (or an agent acting for them) can bring in the one-time-code keys they hold today, whichever app or manager holds them, attach each to the right login without duplicating anything, and then have the Vault generate codes for use: typed into a sign-in page by the browser, handed to a command-line sign-in, or shown to the person for their own use.
2. **Passkeys.** A built-in authenticator in the Browser pane lets an agent register and use a passkey on a site, with the private key kept in the Vault as a new entry kind and never in an agent's context.

**The rule that does not change.** A seed, a code and a passkey's private key never enter an agent's context, a log, a notice, an error message or a message to another agent. The Vault and the browser host handle them; the agent is told what was done.

**Non-goals.**
- No change to who may act as whom, or to the rule that a login the person marked `person-only` (or `master`) asks every time.
- No hiding of automation from a site: no spoofed browser identity, and no page script that fakes the browser's passkey API. If a site refuses, that is a recorded result.
- No export of a passkey or seed out of the Vault to another app in this spec (the Vault already exports files; passkeys in them are a later question, section 5.8).
- Nothing here asks a person to paste a secret into a chat.
- SMS codes, e-mail codes and single-use backup codes are covered by the sign-in autonomy spec (section 4.2) and are not repeated.

## 2. What exists today (read from main)

**Codes**
- A `login` entry has two secret parts, `password` and `totp`. The `totp` part holds a bare base32 key or an `otpauth://totp/` link. `totp.rs` makes RFC 6238 codes (SHA-1, SHA-256, SHA-512; 6 to 8 digits; 1 to 300 second steps), made at the moment of use and never kept.
- `Browser signin` with `part: "totp"` makes the code in srv and the browser host types it into a code field of the page's own frame, only when the page is of exactly the site the login is saved for. A second code for the same login in the same time step in the same pane is refused. The agent is told `typed` or why not. **Today the person is asked every time, silence is a no, and there is no "Always"** (the step was deliberately left a person's step when the other uses stopped asking).
- **Bringing a key in is the person's act only.** The Vault pane's "Add one-time code" panel reads QR codes from a pasted or dropped image in the window (jsQR; the image is never sent to srv or written to disk, and there is no camera path), reads `otpauth://totp/` links, a bare key, and Google Authenticator's `otpauth-migration://offline` export (several accounts per link, several links in a row, with a note of which codes of an export are missing). Counter-based (HOTP) and MD5 entries are listed as skipped. srv keeps the keys 15 minutes under a token and answers with issuer and account name only. `fits` ranks the person's logins by user name (2 points) and issuer in the site or label (1 point) and suggests one only when it is clear. No agent action takes or returns a key.
- A login flagged `master` takes no key.
- **Password-manager imports already carry seeds:** Bitwarden (plain and encrypted JSON), 1Password (`.1pux`), KeePass (`.kdbx`: the `otp` field and KeePass's own TimeOtp fields), Proton Pass, Dashlane, Enpass, Keeper, RoboForm, Zoho Vault and any CSV with a `totp`, `otp` or `otpauth` column put the text into the login's `totp` part as written. They do **not** check that it can make codes: a link that is HOTP, MD5 or Steam-style is stored and fails only at use.
- **Gaps found:** (a) replacing a login's `totp` part keeps no earlier value (only a new *password* is versioned), so a wrong seed on a login destroys the right one; (b) a command that names a login's `totp` part is handed the key itself (a command may be given any part of an entry), and no path hands it the code, so a command-line sign-in that asks for a code has no safe way; (c) nothing shows a person the current code; (d) the list shows no marker for which logins hold a key.

**Passkeys**
- No `passkey` kind, no authenticator. The importers drop passkeys (Bitwarden's `fido2Credentials` are ignored without a word; Proton Pass says "a passkey can't be imported").
- The browser host drives Chromium through an in-process DevTools client (`SendDevToolsMessage`, one registered observer per browser for the browser's life). The WebAuthn domain is not used yet. The remote-debugging server is off in release builds on purpose.

## 3. Authenticator codes: bringing keys in

### 3.1 Every common source, what it yields, what it cannot

What each source gives is from the app's own documentation and its public export formats (June to December 2026 sources); the build re-checks each against a real export before claiming support.

| Source | Gives | Cannot / caveat | Today | Plan |
|---|---|---|---|---|
| A site's setup page (QR, "can't scan" text key, or an `otpauth://` link) | One account with its algorithm, digits and period | The key is shown once | Person: paste or drop an image, or paste the key. Agent: nothing | Agent paths in 3.2 and 3.4 |
| Google Authenticator "transfer accounts" QR codes | Every account with issuer and name (up to 10 per QR, several QRs) | HOTP entries are listed as skipped; the QR is a plaintext seed on screen | Person's pane reads it | Keep; add the agent file path (3.2) |
| Microsoft Authenticator | Nothing exportable: its backup is readable only by the app (account or iCloud) | No file, no QR | None | Not importable. The way is to add a new factor on each account and use the site's setup page (3.4). Say so in the pane |
| Authy | Nothing exportable by the app; its desktop route ended in 2024 | Third-party extraction tools exist and take the person's backup password; we do not call or ship them | None | Not importable by us. Same way as Microsoft: re-enrol on each site |
| Aegis | JSON vault, plain or password-encrypted (type, key, algorithm, digits, period per entry); also a text file of `otpauth://` lines | Encrypted needs the person's password | None | Reader for plain JSON and the text lines; encrypted through the person's pane (they type the password) |
| 2FAS | JSON backup, plain or password-encrypted | Same | None | Same as Aegis |
| Ente Auth | Plain text of `otpauth://` lines (newline or comma separated) or an encrypted export | Same | `otpauth` text is read when pasted | Same reader as the text lines |
| andOTP, FreeOTP/FreeOTP+, Raivo, Proton Authenticator, Bitwarden Authenticator, OTP Auth, Stratum | JSON or `otpauth` text of the same shape (Proton Authenticator writes the Aegis format) | Some are encrypted | None | The plain-text and Aegis-shaped readers cover most; each is checked against a real file before it is listed as supported |
| Password-manager exports with seeds (section 2) | The seed on the login it belongs to | Seeds are not validated | Person's pane | Validate at preview (3.5) |
| Apple Passwords, Android and mobile managers' credential exchange | Passkeys and verification codes, app to app, no file | Needs the OS exchange API on the phone or Mac | None | Later: one reader of the FIDO exchange format would cover both codes and passkeys (5.7) |
| Browsers' password exports (Chrome, Edge, Firefox, Safari) | Passwords only | No seeds | n/a | None |
| A camera | Anything shown on a phone or another screen | Needs a camera in the pane | None | Later option (section 9): AgentMux Mobile has a camera and a link to the Vault's computer |

**What no route can recover:** an app that keeps its seeds sealed to itself (Microsoft Authenticator; Authy without third-party tools). The honest answer is a short note in the pane ("re-enrol this account: open its security settings and add an authenticator app") rather than a promise.

### 3.2 An agent can bring a key in itself

The person's pane stays the main path. A new Vault action, `add_code`, lets an agent do it with no card, on a reason, recorded as every agent use is (the 12-14 rule):

- **Input is never the key as text.** An agent given a seed in text would hold it, so the action takes a **file in the agent's own workspace or attachments folder** (an image holding QR codes, or an export file or `otpauth` text file the person put there or the agent downloaded), or a **Browser pane element** (3.4). It takes no `secret` argument. The path is resolved and refused if it leaves that folder; only image types and the text formats below are read; the size caps below apply.
- srv reads the file inside itself, with no window needed (a headless or container agent has none open): a QR decoder, Google's migration payload, the plain-text lines, Aegis and 2FAS plain JSON. The decoder is new Rust code, because today's reader lives only in the window, and a second implementation of the same reading must stay in step with it (shared test fixtures). The `image` crate is already in srv; **a QR decoder crate is not in the lock, and adding one is a supply-chain decision that needs the security lead's approval before slice 2** (the alternative is the window decoding and the agent handing it the image, which fails with no window open). Limits: images up to 12 megapixels, text up to 256 KB, at most 100 accounts (as the pane does today).
- The answer lists, for each account found, only **issuer, account name, what it matched, and what happened** (added, already there, replaced, skipped with a reason, not placed). No key, no code.
- **The file is deleted only when every code in it is saved.** A skipped, refused, duplicate or unplaced account, a QR code that can't be read, or text besides the links keeps the file, and the answer names what was not saved. One file gives a login one key. A person's image pasted in the pane is never a file, as today.
- Password-protected exports are the person's step in the pane: the password is theirs to type and the agent never holds it.
- The existing pace (30 changes an hour per agent) applies. Every import writes a history line **as the agent, with its reason**, on each login it touched (the pane's attach writes its line as the person; an agent path must not).

### 3.3 Attaching a key to the right login, with no duplicates

Matching is the existing `fits`, kept and extended:

1. **Match** by site and account name (user name equal, or the issuer found in the site or label). An agent may name the login (`entry`) or a `site` and `username` it knows, which is exact.
2. **Clear match:** attach. **Unclear or none:** the account is **not placed**; srv keeps it under a token for 15 minutes and the answer says so. The agent places it by naming an `entry`, or by giving `site` and `username` for a **code-only login** (a login with no password yet; its site must be an exact https origin; it can be given a password later). Unplaced accounts left at the end are simply forgotten with the token.
   - **A new login with a site the agent chose is a way for a secret to reach a place of the agent's choosing**, which the Vault already closes for passwords: a first site on a login the agent did not generate is filed as a sensitive request that the super agent reviews and the person can veto (`vault_place_add`). A seed is not "generated" by the agent, so the same rule applies here, using the same check (`inspect::place_is_free`): a site that is already the site of a login the agent may use, or the site of the page it captured the key on (3.4), goes ahead; any other waits for that review. Attaching a key to an existing login the agent may use needs no such step.
3. **Never duplicate:**
   - the same key already on that login: "already there", nothing changes and no history version is made;
   - the same key already on a *different* login (compared inside srv): reported as a duplicate of that login, not added unless the caller says so;
   - a different key on a login that has one: it replaces it, and **the earlier key is kept 7 days like a replaced password** (today it is lost: section 2, gap a). `update` keeps the earlier sealed row only when the change carries the kind's main part (a login's password); a change that carries only `totp` is not versioned, so `update` must version a replaced `totp` part too.
4. A `person-only` or `master` login takes no key from an agent.
5. The pane shows, on each login, that it holds a code key (a small marker, no value), and the agent's `list` and `show` give the same fact as a part name with no value.

### 3.4 A site's own setup page: capture straight into the login

When an agent enrols a test account's authenticator, the site shows a QR and often a "can't scan" key as text. The agent should never hold either. `Browser capture` already saves a value a page shows once into the Vault; it gains:

- a target of **a login's `totp` part** (`entry` plus `part`), for the text key, with a new `base32` shape so only a key-shaped value is accepted. **The target login must be saved for the page's own site** (the destination check every no-card use has), or the capture is refused; the answer says only that the key was kept, never the text;
- a **QR mode**: the ref is the QR's image or canvas, the host takes its pixels, srv decodes it, and only the key is stored. The answer says "saved", never the key.
- the site's single-use recovery codes, when it shows them, are captured the same way into a note (the sign-in autonomy spec's backup-code kind is a separate piece).

The pane's address policy and the hidden-secrets masking already keep a shown key out of snapshots and screenshots.

### 3.5 Checks at the door

Every import path (the pane, `add_code`, the password-manager importers) validates that a key can make codes: base32 decodes, the algorithm is SHA-1, SHA-256 or SHA-512, digits 6 to 8, period 1 to 300 seconds. A key that cannot (HOTP, MD5, a Steam-style `encoder`) is stored only with a visible "can't make codes" marker and the reason, or skipped, so the failure is at import and not at sign-in.

## 4. Authenticator codes: generating them for use

### 4.1 A code goes ahead on the agent's reason (decision D1)

Today the code step asks the person every time. The 12-14 spec took away the card from using a password and left the code asked "until the person says otherwise". **Recommendation: take the card away from the code too**, under the same guards as a password: a stated reason, the pace, the record, the destination check, and `person-only` still asks.

The reasoning to weigh: a password and its code in one Vault are one factor against someone who gets the Vault; the person accepted that when they put both there, and the pace, the destination check and the notice bound what a misled agent can do. A code is typed only into a code field of the exact site the login is saved for, once per time step per pane, never shown to the agent. What the card added was a pause, not a boundary. If the answer is no, everything else in this spec stands and the code step keeps today's card.

The change is small where it lives (the step's question is built with "silence is no" set, and the shared no-card decision excludes it). It waits for the decision and nothing is built on it until then.

New guards specific to codes: a separate pace (20 a hour per login), a notice on the first use of a login's code and on a burst, and the existing "typed once per step" rule.

### 4.2 Command-line sign-ins

A CLI sign-in that asks for a code has no path today. **`Terminal run` accepts `<entry>.totp` in `secrets` and `stdin_secret` as a derived part:** the value is not the seed but the current code, made when the command starts (waiting up to 3 seconds for the next step rather than giving a code with under 3 seconds left). It goes into one process's environment variable or standard input, as any secret does; the run's output is scrubbed of that code. Not allowed in `secret_files`. Local runs only, as for other secrets. Same reason, pace and record. A prompt that reads the terminal itself (not stdin) is not covered; the agent can use a command's flag or environment variable form (`--token-code`, an `MFA_CODE` variable), which is how most tools take it.

### 4.3 Other code kinds

- **HOTP (counter-based):** not supported (decision D7). It needs a counter stored and advanced before every use and merged across machines; no site we use needs it. Import marks it skipped, as today. If it is ever needed the rule is: the counter is advanced and recorded before the code is shown, and a sync conflict takes the higher counter.
- **Steam-style codes (five characters, HMAC-SHA-1 over 30-second steps, from a Steam shared secret):** **no, for now.** The reader accepts the `encoder=steam` form some apps write so a later addition is small; the Vault does not read Steam's secret out of Steam's own client, which is the person's affair.
- **Other lengths and steps:** already supported (6 to 8 digits, steps up to 300 seconds, three hashes).

### 4.4 Time skew

Codes depend on the clock. srv uses the machine's clock. When a page refuses a code that was typed, the answer says how many seconds remain in the step, so the agent waits for the next one (the existing same-step rule already stops a retry in the same step). **Added:** srv notes the difference between the machine's clock and the `Date` header of the site's own responses when it has one; a difference over 5 seconds is shown as a quiet notice on the Vault ("this computer's clock is N seconds off, codes may be refused") and, when measured against the same site twice, is applied for that site. No guessing at the previous or next step: trying three codes would look like guessing to a site.

### 4.5 A person sees their own code

In the Vault pane, a login with a key gets **Show code**: the current code with a countdown, and a copy button (the clipboard is cleared after 30 seconds, as for a password). It uses the same "confirm it's you" step as revealing any value, and a history line (by the person, no value). This is for the person typing a code on a phone or another computer, so they never need a second authenticator app. The code reaches the window only, never an agent.

## 5. Passkeys

### 5.1 What was proven (and what is not)

The first question was whether Chromium's virtual authenticator, driven through the WebAuthn DevTools domain, works in our CEF build. Probe results (a probe page served on `localhost`, no site contacted, no mouse or keyboard):

- **Windows, release 0.60.73 (Chromium 156.0.8078.129), dev build, a public demo site:** the domain is available; `addVirtualAuthenticator` (CTAP2, internal transport, resident keys, user verification, automatic presence), registration and sign-in worked; `getCredentials` returned the credential id, resident flag, relying-party id, private key, user handle, sign count, backup eligibility and state, and user names; the `credentialAdded` and `credentialAsserted` events carried the full record.
- **Linux, current main (Chromium 156.0.8078.129):** every step passed: enable, add authenticator, `create`, `credentialAdded` event, `get`, `credentialAsserted` event, `getCredentials` (one resident credential, sign count 2, private key 184 base64 characters), remove the authenticator, add a second one, `addCredential` with the saved credential, sign in with it, and the sign count carried on (2 to 3). The one failing step was a bug in the probe script itself (an `await` outside an async function), not the build.
- **macOS (arm64), Chromium runtime 156.0.8078.129, a dev build a few hundred files behind main:** 13 of 14 steps passed, including creating and signing in, `getCredentials` with every field, removing the authenticator, adding a second one, `addCredential` with the saved passkey and a sign-in with it, and the sign count carrying on. The one failure was the same probe bug as on Linux. The domain lives in the Chromium runtime, which is the same on main.
- **Not yet proven:** the same sequence through the in-process client (`SendDevToolsMessage`) of a **release** build. The domain is part of Chromium's content layer and not of the OS, and the in-process client holds one session per browser for the browser's life (the authenticator lives only as long as the session that enabled it), so it is expected to work; the first build slice proves it in code (section 7, slice 3, the first test) before anything else is built on it.

Constraints found: the authenticator lives only while the session that enabled it stays attached; `addCredential` takes an ES256 (ECDSA P-256) private key in PKCS#8, so other key types cannot be loaded and imports of them are skipped with a reason.

### 5.2 The design

**One virtual authenticator per agent-driven pane, made when the first passkey step is asked for, and holding nothing between steps.** To the site it is a platform authenticator (user-verifying). Nothing is injected into the page, with one exception: while a registration step runs, the page's `navigator.credentials.create` asks for ES256 only, the kind the Vault keeps, whichever kind the site lists first. A pane that never asks for a passkey is exactly as today (this matters: adding an authenticator to every pane would make sites offer passkey prompts that now do not appear, for example on Linux).

**A passkey use is a step the agent asks for, not a standing capability.** The agent calls a new `Browser passkey` action with a reason and a mode, then clicks the site's own button. Between steps the authenticator holds no credentials and automatic presence is off, so a page that calls the passkey API on its own (or a page the agent was misled to) finds nothing that answers.

- **Sign in** (`mode: signin`, optional `entry`): srv finds the passkeys, in Vaults open to the agent, whose relying-party id is valid for the page's origin (the WebAuthn rule: the id is the page's host or a registrable parent of it) and which are not `person-only`. If more than one fits and none is named, the answer lists them (label, user name) and asks the agent to pick. It hands the host those credentials; the host `addCredential`s them and turns presence on for 30 seconds. The agent clicks the site's "sign in with passkey" control. On the `credentialAsserted` event the host reports the new sign count to srv, then removes the credentials and turns presence off. A timeout does the same. Result to the agent: signed in, or why not; never a key.
- **Register** (`mode: register`): presence is on for 120 seconds. The agent clicks the site's "create passkey" control. On the `credentialAdded` event the host sends the credential to srv, which seals it as a new `passkey` entry (site, relying-party id, user name from the page's request, credential id, user handle, private key, sign count, backup flags) and writes a history line. Before anyone is asked, srv checks that the Vault the profile keeps sign-ins in is open to the agent; after the approval it reads the page again, and arms nothing if the page left; a credential whose relying-party id doesn't fit the page is not kept. The host then clears the authenticator. Result: "a passkey was saved as <label>".
- **Gate.** Registration changes how an account can be signed into, like a password change, so it **asks the person unless the login is tagged `test-account`** (decision D4). A sign-in with a passkey is an ordinary use: reason, pace, record, no card. `person-only` or `master` always asks.
- **Cross-origin and popups.** Sign-in flows that open a popup or run in an iframe need the authenticator in that target too. The in-process client already attaches frames with `Target.setAutoAttach` (flattened sessions); the passkey step enables the WebAuthn domain on every attached session of the pane for the step's length.
- **Attestation.** The virtual authenticator reports "none". Sites that require a vendor attestation (some enterprise sign-ins) will refuse it; that is a recorded result, not something to defeat. The authenticator is made with backup eligibility and state on so the passkey is honest about being a synced one, which the Vault is.

### 5.3 The `passkey` kind

A new entry kind in the Logins section. One entry per credential.

- **Secret part:** the private key, PKCS#8 (ES256 only).
- **Plain fields:** site (an exact https origin, as for a login), relying-party id, credential id, user handle, user name and display name, sign count, resident or not, backup flags, and the browser profile it is saved for (as a login's profile field works, so an agent's own profile may use it only when shared).
- **Where it lives in the code, and the tail.** A kind is one row of the kinds table (name, section, secret parts, fields), reusing the Logins section so no new section, pane list or empty state is needed. The tail: the kinds and sections are exported to the frontend as generated types (regenerate), the pane's kind list and entry form know each kind, and the per-kind maps used by the KeePass export, the plain export and the sync capture each need a row (read in the build). The shared no-card decision lets only api-key, login and note go ahead on a reason, so **a passkey asks by default** until that decision is extended to it; slice 3 does so for sign-in uses (not for registration, 5.2) and keeps passkeys out of any standing-grant list that remains.
- **Never returned.** `list` and `show` give the plain fields' names that are safe (site, user name, label) and the fact that the key is set; the private key is never in any answer. Credential id and user handle are not secret, but are not shown to agents either (they would only be useful to someone building a credential).
- **One account, several entries.** A login and its passkeys are shown together in the pane by site and user name. A passkey is its own entry (a login's parts are single values, and an account can hold several passkeys; imports map one credential to one entry).
- **Sign count** is updated after each use and merged by taking the higher on sync.

### 5.4 Where the private key lives

Sealed in the Vault like every other value. It travels only from srv to the browser host's process (over the existing local channel), is held in memory for one step, and is removed from the authenticator at the step's end. It does not go to the page's renderer process (the virtual authenticator lives in the browser process), is not in any DevTools log line (the in-process client must not log the parameters of `addCredential` or the `credentialAdded` event: a test below), and is not returned to the agent.

### 5.5 Sync, backup and a lost machine

Passkey entries follow the Vault: LAN sync with consent and the managed Vault's sync carry them as any entry, and the Vault key backup and restore covers them. Without sync a passkey lives on one machine and a lost machine loses it; the account's other factors remain. Guidance shown in the registration answer for a real account: keep at least one other way in (a code key on the same account counts, a recovery code better). A passkey made in one Vault is **one credential, copied by sync**, not a new passkey per machine.

### 5.6 What a site's real passkeys on the person's own devices are

A passkey the person made on their phone, in Windows Hello, in Chrome's own store or in a manager that does not export cannot be moved here; it is bound to that place and needs the person each time. The account gets a **new** passkey registered with the AgentMux authenticator (5.2). This is what the first version offers, and the sign-in page (not AgentMux) shows both.

### 5.7 Importing passkeys from other managers

**What exists as a file today** (public documentation; checked again at build time against real files):
- **Bitwarden JSON export:** each login item carries `fido2Credentials` with the private key as base64url PKCS#8 (ES256), the relying-party id, user handle, user names, a counter and a discoverable flag. The credential id is written as a UUID string; how it maps to the raw credential id bytes is confirmed against a real export in the build.
- **KeePassXC:** a passkey is an ordinary entry with `KPEX_PASSKEY_*` attributes (private key as a PKCS#8 PEM, credential id, user handle, relying party, user name), and an unencrypted `.passkey` JSON export for single credentials. Our KeePass reader opens the database and today drops these attributes.
- **Proton Pass:** the export names passkeys; our reader skips them with a note. Whether the file carries a usable key is checked in the build.
- **1Password:** passkeys are not in the `.1pux` export (its documentation says so); they leave only through the credential exchange on mobile.

**The FIDO credential exchange format** (passkeys and verification codes in one format) is a proposed standard; the transfer protocol is still a draft. Apple's Passwords, Android's credential manager, 1Password and Bitwarden ship app-to-app transfer on phones and Macs (2026), with no plaintext file. There is no OS API on Windows or Linux that we can call. A reader of the exchange format's data is therefore possible but depends on a source that writes a file; it is the last piece of the passkey import slice and is built only when a manager we can test with produces one. AgentMux Mobile could receive a phone's exchange and forward it to the Vault's computer (decision D8, later).

**Rules for import.** The person's pane only (a passkey file is the person's whole set of accounts; no agent route, decision D6). Only ES256 keys are imported; others are listed as skipped with the reason. Imported passkeys are ordinary entries with no `person-only` tag unless the person sets one. A preview lists each credential's site and user name, never a key.

### 5.8 Later options, not in this spec's slices

- **Windows 11 as a passkey provider.** Since Windows 11 24H2 with the November 2025 update, an MSIX-packaged app can register as a plugin passkey provider, so any app or browser on the machine, including the person's own, can create and use passkeys held by it, with Windows Hello for each use. This serves the person's own browsing rather than agents, needs a packaged component with a COM server and bindings the Rust Windows crate does not have, and asks the person every time by design. macOS has a similar credential-provider extension; Linux has none. Deferred (D9).
- **Passkey export** from the Vault to other managers, once an exchange file format is stable.

### 5.9 If the domain were unavailable in a release build

Passkeys wait, and codes plus passwords carry sign-in. No page script faking the passkey API is built. The probes say this is unlikely; the first passkey slice's first test decides it.

## 6. Security

- **Values never in an agent's context.** Seed, code and private key are not in any tool answer, error text, log line, history row, notice, screenshot, message or the output of a run. Errors from the host quote nothing: any text that contains a made code is replaced before it is returned (the existing pattern in the code step); a run's output is scrubbed of the code it was given.
- **What a stolen Vault key gives.** Everything sealed: passwords, seeds and passkey keys. So a password, its code and a passkey held together are one factor against that theft, which is the trade of keeping them together (stated to the person where they add a key). The ways to keep an account out of that: the `person-only` tag, which takes no seed and no passkey for agent use; and keeping the most valuable accounts' factors on a phone.
- **Destination.** A code is typed only into a field in the page's own frame, of exactly the site the login is saved for, rechecked after any wait. A passkey step offers only credentials whose relying-party id is valid for the page's origin, and only in the pane that asked.
- **Page-driven abuse.** A page cannot make an agent use a code or a passkey: the call is the agent's, carries a reason, and counts against the pace. Presence is off between steps. A prompt injection can still ask the agent to take a step on a listed site: the record and the pace are what bound it, as for passwords.
- **Pace and notices** (the existing pace and notice machinery): codes 20 a hour per login; passkey steps 10 a hour per entry; imports 30 changes an hour per agent; notices on the first use of a login's code or passkey, on a burst, on a use from another machine, and on a clock more than 5 seconds off.
- **Files.** A QR image or an export an agent imports is read only from the agent's own folder and is deleted only when every code in it is saved. The pane's pasted images are never written. Encrypted exports are opened only with a password the person types in the pane.
- **Debug port.** Release builds keep the remote-debugging server off; passkeys use the in-process client only.
- **Master or `person-only`** logins take no seed from an agent and no passkey for agent use.

## 7. Slices

Each slice is one PR (or two) and ships with the user docs for its release. Codes first: services accept them widely and they need no new browser machinery.

1. **Codes, generation (no import changes).** Version the `totp` part so a replaced key is kept 7 days; `<entry>.totp` in `Terminal run` secrets and `stdin_secret`; the code step on the agent's reason (D1, when approved); a "has a code key" marker in the pane and in `list`/`show`; **Show code** for the person; the pace of 20 codes an hour for each login. The notices (a first use, a burst, a clock that differs from the site's) ride the Vault's notices once that work lands; until then each use is a line in the login's History.
2. **Codes, import** (needs the QR decoder dependency approved first). Validate keys at every door (3.5); the Rust QR decoder; `add_code` with `file`, the not-placed step and code-only logins; readers for `otpauth` text lines, Aegis and 2FAS plain JSON; `Browser capture` into a login's `totp` part with the `base32` shape and a QR mode; the duplicate rules; delete after import; the pane accepts the same files (and asks for the password of encrypted ones).
3. **Passkeys, prove and register.** First: a test that runs the full probe sequence through the in-process client of a release-profile build. Then the `passkey` kind, the per-pane authenticator, `Browser passkey` register and sign in, the presence gate, the sign-count update, history lines, the pane's grouped display.
4. **Passkeys, import.** Bitwarden JSON, KeePassXC (database attributes and `.passkey`), Proton Pass if its file carries a key; preview and the person's confirmation.
5. **Optional and later:** the FIDO exchange-format reader, a scan from AgentMux Mobile, Steam-style codes, HOTP, the Windows plugin provider.

## 8. Tests

**Codes:** RFC 6238 vectors for all three hashes (existing) plus the code made at 3 seconds left waits; a key that cannot make codes is flagged or skipped at each import door; the same key twice is one, the same key on two logins is reported, a different key replaces and the old one is kept 7 days and can be put back; `add_code` returns no key in any answer or error and deletes the file after success but not after failure; a `person-only` login takes no key; an unmatched account is not placed and is forgotten with its token; code-only login needs an exact https site; an image of several QR codes, a Google migration set missing one code, Aegis/2FAS plain JSON, `otpauth` lines; `Browser capture` stores a key and answers "saved" with no value in snapshot, screenshot or log; `Terminal run` with `.totp` puts the code in the environment, scrubs it from the output, refuses `secret_files` and remote connections; a code is typed only on the exact origin, once per step per pane, after a rechecked login; the pace and the notices fire; a regression test over each path that no seed or code appears in any row, log or answer.
**Passkeys:** the in-process sequence (enable, add authenticator, create, credentialAdded, get, credentialAsserted, getCredentials, remove, add, addCredential, get) on a release-profile build on each OS; the authenticator holds no credential and has presence off between steps; a page that asks for a passkey with no step open gets nothing; a credential is offered only when its relying-party id is valid for the page; ES256 only; registration of a real account asks, a `test-account` login does not; `person-only` asks; the sign count is saved after use and the higher wins on sync; the private key is in no DevTools log line, history row, answer or screenshot; a passkey entry round-trips through the Vault key backup and restore; import skips non-ES256 keys with a reason and shows no key in the preview.
**Real runs (testbed machines, once each):** register and sign in with a passkey on a public demo site and then on a test account; the same sequence on each OS.

## 9. Decisions for the person, each with a recommendation

- **D1. A code goes ahead on the agent's reason (no card), as a password does.** Recommend: yes, with `person-only` still asking (section 4.1). If no, the code step keeps its card and the rest stands.
- **D2. Agents may bring a key in from a file or a page, with the key never returned (3.2 and 3.4), and srv gets its own QR decoder.** Recommend: yes, once the security lead approves the new dependency. The alternative (the window decodes and the agent hands it the image) avoids a second decoder but fails whenever no window is open and keeps the agent out of unattended runs.
- **D3. An account with no matching login becomes a code-only login (a site and user name, no password yet).** Recommend: yes, site required, and a site the agent chose goes through the same review as a first site on any login it did not generate (3.3).
- **D4. Registering a passkey on an account asks the person, unless the login is tagged `test-account`.** Recommend: yes. It changes how the account can be signed into; a throwaway test account harms nobody. The tag stays the person's to set (an agent may propose it).
- **D5. Passkeys follow the Vault's sync and backup.** Recommend: yes, no separate switch; they are entries.
- **D6. Passkey import is the person's pane only.** Recommend: yes. A passkey file holds the person's whole set of accounts.
- **D7. HOTP and Steam-style codes: not supported for now.** Recommend: no, add only when a site we use needs one.
- **D8. A camera or AgentMux Mobile scan, and the credential-exchange reader.** Recommend: later, after slice 4, driven by a real source that produces a file.
- **D9. Windows 11 as a passkey provider (and the macOS counterpart).** Recommend: defer; it serves the person's own browsing, not agents.
- **D10. What to say about the apps that cannot export (Microsoft Authenticator, Authy).** Recommend: a short note in the pane telling the person to add a new authenticator on each account and use the site's setup page.
