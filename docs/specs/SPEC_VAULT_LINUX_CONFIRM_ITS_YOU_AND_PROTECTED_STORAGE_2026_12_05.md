# Spec: The Vault on Linux: a standard way to confirm it is you (Reveal, Copy, unencrypted export) and protected storage at rest

**Task:** #49268 (the build follows it). **Author:** Agent2-6 (Vault). **Date:** 2026-12-05.
**Status:** active — PR 1 of 4 (the pass, the host commands, the panel and the passphrase) shipped in PR #9314; PR 2 (the login password through PAM) in PR #9489; PR 3 (polkit and the packaged files) in PR #9824; PR 4 (`systemd-creds` for the file store) is built in the next PR. Not yet checked on a real desktop: the polkit dialog, a fingerprint reader, and `systemd-creds --user` on a machine with systemd 256 or later.
Written against origin/main `b3a52b0b08`. It builds on `SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md` §5.3 and §5.7
(Reveal and Copy through the OS's confirmation; what the person is asked and when) and on
`SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24.md` §3 (the packages already install one polkit policy).

## 1. The requirement

On Linux the Vault's Reveal, Copy and unencrypted export are off today: the host's `verify_person` returns an error
(`crates/cef/src/commands/vault.rs`), and the Reveal card says "there is no standard way to confirm it is you without
administrator rights". Windows has Windows Hello and macOS has Touch ID or the account password.

Required: on Linux the person proves it is them before Reveal, Copy and the unencrypted export, **with no administrator
rights, on GNOME, KDE and a plain Wayland compositor (Hyprland, Omarchy)**, on every install format (AppImage, tarball,
`.deb`, `.rpm`, the planned `.pacman`). Secrets at rest on a machine with no desktop keyring (headless server, container)
are protected better than a plain `0600` file where the system can do it.

### 1.1 What the confirmation is, and what it is not

The confirmation is **a consent step for people, not a barrier against programs running as the user.** It makes sure a
person acts before the Vault shows or copies a value through AgentMux, and it stops an agent from doing so through
AgentMux's own Vault API. A program that runs as the same user (a native agent with a shell included) can reach what the
user's own account can reach, such as the desktop keyring, with or without this spec. **Container agents are the
recommended way to give agents use of the Vault**: they have no access to the host's keyring or files.

Not changed: Windows and macOS; what an agent may do with an entry (the use cards, grants and history of the other Vault
specs); the Vault key's home (the desktop's keyring on a desktop, the file store on headless).

## 2. Decisions

One line each; the sections after give the reason and the how.

| # | Decision |
|---|---|
| D1 | Linux has **three ways to confirm the person**, tried in this order: **the desktop's own prompt (polkit `auth_self`)**, **the person's own login password (PAM), asked in a panel of ours**, **a Vault passphrase** (Argon2id). The first that is available and answers is used. |
| D2 | **The desktop keyring (Secret Service) stays where the Vault key is kept and is not used to confirm the person.** Its unlock does not reliably ask anything (§4.1). |
| D3 | Reveal, Copy and export take **a pass**: one confirmation, for one entry, one part and one action, single use, 30 seconds. **srv itself refuses a reveal without a fresh pass** (§4.4), not only the host. No "unlocked for N minutes". |
| D4 | The confirmation panel is **inside the Reveal card** (the flow the person is already working through), not a second modal. It never shows an administrator prompt, and the Vault never asks for administrator rights. |
| D5 | **Nothing here can be started, answered or read by an agent.** The confirmation is a host command from the Vault pane; an agent's Vault tool has no way to reach it (§7). |
| D6 | Packages (`.deb`, `.rpm`, `.pacman`) install a polkit policy and a PAM service file; **the AppImage and tarball install nothing and still work**, through the PAM `login` service and the passphrase (§5). |
| D7 | Headless and server installs seal the file store with **`systemd-creds`** when the machine can do it, and say plainly when it cannot (§6). |
| D8 | Built in four PRs, in the order of §10. The first one already makes Reveal and Copy work on every Linux install. |

## 3. What the person sees

### 3.1 Reveal, Copy and export

The person presses Reveal or Copy. What follows depends on the way chosen (§4), and in every case the card says first, in
its description, what will confirm them.

- **Desktop prompt (polkit):** the desktop's own password dialog opens, drawn by the desktop (GNOME, KDE, Omarchy's agent
  and so on). AgentMux never sees the password. Its text is the policy's: "Authentication is required to show or copy a
  secret in the AgentMux Vault" (for export: "...to export every secret in the AgentMux Vault, unencrypted"). The card
  waits, with the line "Confirm in the window your desktop opened."
- **Login password (PAM):** a panel opens inside the Reveal card, under its description: the title **Confirm it's you**,
  the line "AgentMux is about to show *Label* (*part*). Enter the password you log in to this computer with. AgentMux
  checks it with your system and does not keep it.", a password field, **Confirm** and **Cancel** (Escape is Cancel, focus
  moves to the field on open: the `ConfirmPanel` pattern of the `ui-confirm-panels` skill). A fingerprint reader set up
  for the system's login shows the system's own line in the panel ("Place your finger on the reader") for as long as the
  system waits (§4.3).
- **Vault passphrase:** the same panel, titled **Confirm it's you**, with "Enter your Vault passphrase". First use asks
  the person to set one, with the lines "This passphrase is only for confirming it is you before a secret is shown. It
  does not protect the Vault by itself." and "Don't reuse a password you use anywhere else.", and a second field to
  repeat it.
- A wrong answer says "That wasn't right." and how many tries are left or how long the pause is (§4.4). Cancelling is not
  an error (as today).

### 3.2 Settings

The Vault section of Settings (the build puts it beside the existing key-store line) gains **Confirm it's you with**:

- A choice: **Automatic (recommended)**, **Desktop prompt**, **Login password**, **Vault passphrase**. Windows and macOS
  show their one way and no choice.
- A status line for each way, in words: *Desktop prompt: ready* / *needs the AgentMux policy file (packages install it;
  copy command)* / *no desktop password agent found the last time*. *Login password: ready (service "agentmux")* /
  *ready through the system's "login" service* / *not available: PAM isn't on this system*. *Vault passphrase: not set
  (Set one)* / *set*.
- A line **Display: Wayland** or **Display: X11 (XWayland)**, so the person and a bug report can see which session
  AgentMux runs under.
- **Change passphrase** and **Forgot it** (§4.4).
- For an install with no policy or PAM file, one **Copy command** that installs them from the app's own files with `sudo`
  in the person's own terminal. The Vault itself never runs it.

The pane's note (`vault-prompts.ts`, §5.7 of the Vault spec) says, for Linux, which way is in use now and replaces the
"aren't available on this system yet" line. `firstSaveNotice` is unchanged.

### 3.3 When none is available

Only if polkit, PAM and the passphrase are all unusable (no polkit policy or agent, no `libpam`, and the person has not
set a passphrase and cancels setting one). Reveal and Copy stay off with a card that names what to do ("Set a Vault
passphrase to turn them on") rather than a refusal. This is a state the person leaves with one step, not a dead end.

## 4. The three ways, verified

Each is from primary sources (the list is in §12); what could not be verified is marked and is a build-time check.

### 4.1 Why not the desktop keyring (Secret Service) to confirm the person

Proposed as layer 1 and rejected as a way to confirm, kept as the Vault key's home.

- The spec defines no access control: "This specification does not mandate any form of access control", and a service "can
  re-lock items at any time".
- `Unlock` on a collection that is already open returns no prompt (the spec's `/`; GNOME Keyring's `unlock_with_password`
  begins "Shortcut if already unlocked"). A keyring with an empty password also unlocks with no prompt (a comment in
  gnome-keyring: "Try to unlock with an empty password, which produces no prompt"). Omarchy's installer creates exactly
  that: a default keyring with no password and no lock on idle. On an Omarchy install an Unlock asks nothing.
- The daemons differ where it matters: GNOME Keyring supports only the `default` alias and **always prompts to choose a
  password for a new collection**; KWallet's `ksecretd` accepts any alias; KeePassXC opens its own database window and
  has its own per-application confirmation. A Vault collection that "is locked after use" would behave three ways, and on
  KeePassXC it would create a database the person did not ask for.
- `Lock` is `Service.Lock` only (there is no `Collection.Lock`), and a `Lock` does nothing for the next client that asks.

So the keyring is kept for what it is good at, holding the Vault key (`seal.rs`, unchanged), and the confirmation does not
depend on what a daemon decides to ask.

### 4.2 The desktop prompt: polkit `auth_self`

- **Policy.** `ai.agentmux.vault-confirm` (Reveal and Copy) and `ai.agentmux.vault-export` (unencrypted export), in
  `/usr/share/polkit-1/actions/`, with `allow_any=no`, `allow_inactive=no`, `allow_active=auth_self`. `auth_self`
  is "Authentication by the owner of the session that the client originates from": the person's own password, not an
  administrator's. Plain `auth_self` is asked every time (`auth_self_keep` is the cached one, and is **not** used). It
  follows the packaged upgrade policy (`assets/linux/ai.agentmux.install-update.policy`), which is `auth_admin`.
- **Call.** `org.freedesktop.PolicyKit1.Authority.CheckAuthorization` over the system bus with `AllowUserInteraction`, by
  `zbus` (already in the tree through the Secret Service store; no polkit crate is used: the ones on crates.io are
  libpolkit-gobject bindings). **The subject is a `system-bus-name`** (the host's unique name on the bus). The bare PID
  forms are known to race (polkit's own docs: "this designed is now known broken"; CVE-2013-4288), and are not used.
- **The agent draws the dialog**, not AgentMux ("Authentication agents are provided by desktop environments"). GNOME, KDE
  and Omarchy (polkit-gnome on its stable branch; a Quickshell agent on its `quattro` branch) have one; a bare Hyprland
  setup may not. With no agent, polkit answers at once with "not authorised, challenge" and no dialog.
- **Telling "no agent" from "the person cancelled".** The result's details carry `polkit.dismissed` when the dialog was
  dismissed (to verify on the first build against a real agent; if absent, an immediate challenge with no dialog is read
  as no agent). No agent: the way is marked unavailable for this session and the same press falls to the next way, so the
  person never presses twice. The next launch tries again.
- **A missing policy file is a hard failure** in polkit ("Action is not registered"), so the way checks that the policy file
  exists before it calls, and reports "needs the policy file" in Settings.
- **Why it is first.** The password never touches AgentMux (the packaged upgrade path already follows this: "AgentMux never
  renders a password field or handles a credential itself"), and the desktop's own PAM stack makes a fingerprint work for
  free wherever it is set up.

### 4.3 The person's own login password: PAM, asked in our panel

- **How a password is checked without root.** `pam_unix` runs its setuid helper `unix_chkpwd`, which "will only check the
  password of the user invoking it", so a screen locker needs no root; swaylock, hyprlock and gtklock work this way.
- **The service.** AgentMux uses the PAM service **`agentmux`** when `/etc/pam.d/agentmux` exists, else the system's
  **`login`** service (the one swaylock and hyprlock's shipped files include; hyprlock itself falls back to `su` when its
  file is missing). The packaged file is one line: `auth include login`. It is a separate file so an administrator can
  tune it (for example, no fingerprint) and so logs name AgentMux. An unconfigured service is denied by PAM, so the build
  checks that `/etc/pam.d/agentmux` or `/etc/pam.d/login` exists first and says so in Settings.
- **How it is called.** `libpam.so.0` is **opened at run time** (`dlopen`), with a small set of bindings of our own
  (`pam_start`, `pam_authenticate`, `pam_end`, a conversation callback), not linked at build time: a system without PAM
  (Alpine and other musl systems) loses the way and nothing else. The crates that exist are old (`pam-client` 0.5.0, 2022)
  and link at build time. One PAM handle is started per attempt and used on one thread only (Linux-PAM's guidance), on a
  worker thread of its own, because a failed `pam_authenticate` waits about two seconds by design.
- **The conversation.** A request for a hidden answer takes the password from the panel; the system's information and error
  lines (`PAM_TEXT_INFO`, `PAM_ERROR_MSG`: "Place your finger on the reader", a faillock message) are shown in the panel.
  The password is in the host's memory only for the call, in a zeroed buffer, and is never sent to srv, logged or put in an
  error text.
- **Fingerprint.** Where the person's login stack has `pam_fprintd` (Debian's `common-auth` when fingerprint login is
  enabled; Fedora's `system-auth` with the fingerprint feature), `login` includes it and the panel shows its line. The
  module waits up to its own timeout (30 seconds by default) before the password is asked; the panel says so ("Place your
  finger, or wait for the password box"). **Not in the first build:** a Skip button, and the direct fprintd path that
  hyprlock has (§11, question 4).
- **Faillock.** Many stacks include `pam_faillock`, whose defaults are three failures within 15 minutes and a ten-minute
  lockout of the person's own account. A password guessed wrong here counts. So **AgentMux allows two wrong passwords per
  15 minutes** and then pauses this way for 15 minutes (§4.4), and stops at once on a faillock message from the system.
  Where `/etc/security/faillock.conf` is readable, its `deny` is read and the allowance is the lower of two and
  `deny` minus one (never less than one).
  Whether a custom service shares the person's tally is not stated in the man pages: **verified on the test machines
  before the PR merges** (§9).
- **Sandboxes.** AppArmor's `authentication` abstraction allows PAM and `unix_chkpwd`; Flatpak and snap are not
  AgentMux's install formats; where PAM cannot run, the way is "not available" and Settings says why.

### 4.4 The Vault passphrase, and the rules every way shares

- **What it is.** A passphrase the person sets in the panel, used only to confirm it is them. It is not the Vault key and
  does not encrypt entries (§11, question 2). It is the way that works everywhere, including a system with no desktop, no
  PAM and no polkit agent, and it needs no installed file.
- **How it is stored.** A file `vault-confirm.json` (mode `0600`, in the shared data folder, written atomically) holding
  the format version, the Argon2id parameters, a 16-byte random salt and a sealed fixed string. The key is **Argon2id
  with 64 MiB, 3 passes, 4 lanes** (RFC 9106's second recommended option; OWASP's minimum is 19 MiB, 2 passes, 1 lane) from
  the RustCrypto `argon2` crate, a 32-byte output, and the fixed string is sealed with ChaCha20-Poly1305 (the AEAD the
  Vault already uses through `ring`), the parameters and version as associated data. **A wrong passphrase is a failed AEAD
  tag**, not a comparison of stored hashes. About 100 ms to check on a current laptop.
- **Throttle (all three ways, each its own count, kept across restarts in `vault-confirm-state.json`).**
  Password (PAM): 2 wrong, then paused 15 minutes. Passphrase: the first 3 wrong are free, then the wait doubles from 1
  second to a cap of 15 minutes; 10 wrong in a row pause that way for an hour. A right answer clears the count. The panel
  names the other available ways while one is paused. NIST SP 800-63B's upper bound is 100 consecutive failures; these are
  lower on purpose.
- **Forgot it.** The passphrase can be changed by giving the old one. If it is forgotten, **Forgot it** starts a 24-hour
  wait, shown in the pane's note and cancellable, after which the person sets a new one. Nothing is lost, because nothing
  is encrypted by it.
- **The pass (D3).** A successful confirmation makes a pass bound to the entry id, the part and the action
  (`revealed`, `copied`, `exported`), valid for 30 seconds, single use. `vault_reveal`, `vault_copy` and the unencrypted
  export refuse without a matching, unspent pass. This replaces calling the OS inside `reveal` and `copy`; Windows and
  macOS produce the same pass from their own prompts, so there is one rule on every OS.
- **srv checks the pass too.** The host registers each pass with srv when it makes it (over the host-only channel), and
  srv's `reveal` operation refuses, and records the refusal in the entry's activity, unless it holds a fresh pass for
  exactly that entry, part and action; it spends the pass as it answers. The pass is never in the page's storage and never
  logged. So the guarantee does not rest on the host's check alone: **srv refuses a reveal without a fresh pass.**

## 5. Which way is used, and what each install gets

**Automatic order:** polkit, then PAM, then the passphrase. The first that is available *and* answers is used; "available"
is checked when the Vault pane opens (policy file present, `libpam` present, a passphrase set), "answers" at the press
(§4.2: no desktop agent). A choice in Settings is used alone: if it does not work the card says why and offers
Settings, and **does not quietly use another way** (a downgrade is the person's choice).

| Install | polkit | PAM | passphrase |
|---|---|---|---|
| `.deb`, `.rpm`, `.pacman` | policy installed by the package | `/etc/pam.d/agentmux` installed (a configuration file, so edits survive upgrades) | yes |
| AppImage, tarball | no (needs root to install; Settings offers the copy command) | yes, through the system's `login` service | yes |
| No `libpam` | as above | no | yes |

The packages' two files are `/usr/share/polkit-1/actions/ai.agentmux.vault-confirm.policy` and
`/etc/pam.d/agentmux`, added next to the upgrade policy in `scripts/build-deb-linux.sh` and `scripts/build-rpm-linux.sh`
(and the `.pacman` build when it lands). The upgrade policy stays `auth_admin`; the Vault's are `auth_self`.

## 6. At rest

- **Desktop:** unchanged. The Vault key is one keyring item (`vault-key`), and entries are sealed in the database.
- **Headless, containers and servers (the file store, `--secret-store file`, the headless default):** today each secret
  is a `0600` file in a `0700` folder. With this spec, when `systemd-creds` is usable the file holds a **credential sealed
  by `systemd-creds encrypt --user --name=<entry hash> --with-key=auto`**, and is opened by `systemd-creds decrypt --user`.
  The value goes by standard input and output, never in an argument or a file name.
- **Usable means:** `systemd-creds` is on the path, `systemd --version` is **256 or later** (the release that added
  `--user`), and a round trip of a random test value works. The self-test is the gate, not the version.
  Without it the store stays the `0600` file, and `doctor` and the startup log say "secrets: plain files (systemd-creds
  not usable: reason)". No silent change either way: a store that holds sealed files and cannot open them reports it and
  does not fall back (the file store's existing rule).
- **What it protects against, plainly.** `auto` uses the TPM2 when the machine has one and is not a container, else the
  system's host key (`/var/lib/systemd/credential.secret`, root only). A copy of the secrets folder alone (a backup, a
  synced home, an image layer) cannot be opened. With a TPM2, the disk taken out of the machine cannot either; with
  the host key alone it could be, by someone who also takes `/var/lib/systemd`. It is not a barrier between programs
  running as the same user: they can ask the same service to open it. `doctor` shows `systemd-analyze has-tpm2`'s answer.
- **Not covered here:** moving other stored keys onto the sealed store. It is an API other secrets can use; each move is
  its own task.

## 7. What an agent can and cannot do

- **Cannot** start a confirmation, see its panel, answer it, read the pass, or set, change or reset the passphrase. These
  are host commands (`vault_confirm_begin`, `vault_confirm_answer`, `vault_confirm_cancel`, the existing `vault_reveal`
  and `vault_copy`) sent by the Vault pane; the page-to-host channel is the app's own windows, and the pane is not reachable
  by an agent's browser or UI tools (the existing "Vault is shown" rules of §5.3: the on-screen note, the screenshot
  blackout, `UI window` refusing AgentMux windows).
- **Cannot** read the value: Reveal returns it to the pane only, Copy never brings it into the page and clears the
  clipboard after 30 seconds (as today). The password and passphrase are never sent to srv.
- **Can** still use an entry through the existing use cards (fill, run), which ask the person in the agent's pane and are
  unchanged by this spec.
- The polkit dialog is the desktop's; the PAM and passphrase panels are in the Vault pane's own card, which is "shown"
  only while the pane is on screen (the card closes with the pane, as the Reveal card does today).

## 8. Wording

All strings go through `frontend/app/i18n/locales/en.json` (`vault.confirm.*`); the existing `vault.reveal.unavailable`
is removed. The Reveal card's description names the way: "AgentMux will ask your desktop to confirm it is you." / "...ask
for your login password." / "...ask for your Vault passphrase." The "Vault never asks for administrator rights" sentence
stays in the pane's note, and is now true on Linux in the sense that matters: `auth_self` is the person's own password.

## 9. Tests

- **Unit (every OS in CI):** the pass (single use, expiry, binding to entry and part and action; srv refuses a reveal with
  no pass, an expired one, a spent one, and one for another entry, part or action); the throttle (counts,
  doubling, the cap, persistence across a restart, a right answer clears it); the passphrase file (round trip, a wrong
  passphrase fails the tag, a changed parameter fails the tag, damaged file, the file's mode); the order of ways and the
  no-quiet-downgrade rule; the polkit subject's wire shape (a `system-bus-name` subject, never a PID) against a fake
  authority on a private bus; the secret never appears in a log line or error text (a test that greps them).
- **Linux container harness** (`scripts/linux-upgrade-harness`, extended): a container with a test user and a known
  password: PAM through `login` and through `/etc/pam.d/agentmux` (a real `unix_chkpwd`), two wrong tries then the pause,
  a faillock configuration (Fedora image) to **settle whether a custom service shares the tally**, a missing-file case;
  `systemd-creds` round trip on an image with systemd 256 or later and the refusal on one without.
- **On real desktops, one pass/fail checklist per machine** (not a matrix; each run is planned and time-capped first):
  **an Omarchy 4.5 virtual machine** (polkit agent present, `auth_self` dialog, Reveal and Copy, the keyring with its empty
  password, the PAM panel with the agent stopped, the AppImage with no packaged files); **a Linux test machine with the
  packaged `.deb` or `.rpm`** (GNOME or KDE agent if it has one); a **fingerprint** check where a reader exists (the
  panel's line and the 30-second wait). Each records: which way was chosen, whether the dialog or panel opened, the result
  of a wrong and a right answer, and the log lines.
- **Visual:** the panel inside the Reveal card is a visual change, so it gets the macOS and Linux look checks before it
  merges.

## 10. Order of the builds

1. **PR 1: the pass, the host commands, the panel and the passphrase.** Has
   srv refuse a reveal without a fresh pass. Removes `CAN_CONFIRM`'s platform test for a real
   check, adds `vault_confirm_*`, the pass, the inline panel in the Reveal card, the passphrase way, its throttle,
   the Settings row and the pane's note. After it, Reveal, Copy and export work on every Linux install (and the macOS and
   Windows prompts feed the same pass).
2. **PR 2: PAM.** The `dlopen` bindings, the conversation, `login` and `agentmux` services, fingerprint lines, the faillock
   rules. The first PR the Omarchy VM checklist runs on.
3. **PR 3: polkit and the packaged files.** The zbus call, `polkit.dismissed` handling, the two policy files and
   `/etc/pam.d/agentmux` in the `.deb` and `.rpm` builds, the Settings "copy command", the automatic order.
4. **PR 4: `systemd-creds` for the file store.** The sealed format, the self-test, `doctor` and the startup line, the
   container tests.

Each PR carries its own changeset and the docs update (`agentmux-docs`: the Vault page's Linux section, which today says
Reveal is unavailable).

## 11. Questions for the operator (recommended answer first)

1. **Is the order polkit, then PAM, then passphrase right?** Recommended: yes. It differs from the first proposal (PAM
   first) so that where the desktop has a password agent, AgentMux never handles the password, as the upgrade path
   already does.
2. **Should the passphrase also encrypt the Vault key, so the Vault is closed until it is typed once per run?** Recommended:
   not in this build. It would stop an agent's use of an entry until the person has unlocked, which changes how agents use
   the Vault today; it is filed as its own held spec task, for after the beta.
3. **Is the 24-hour wait for a forgotten passphrase acceptable?** Recommended: yes.
4. **Fingerprint:** the first build shows the system's fingerprint line and waits its timeout (up to 30 seconds) before
   the password. Recommended: accept, and file a follow-up for the direct fingerprint path with a Skip button, which needs
   its own D-Bus work.
5. **Should an AppImage or tarball offer to install the two system files?** Recommended: only the copy command in
   Settings (the person runs it in their own terminal). The Vault must not ask for administrator rights.

## 12. Sources read (public)

- Secret Service API: <https://specifications.freedesktop.org/secret-service/latest/> (Unlock, Lock, CreateCollection, aliases,
  prompts, "does not mandate any form of access control").
- gnome-keyring `daemon/dbus/gkd-secret-*.c`, KWallet `src/runtime/ksecretd`, KeePassXC `src/fdosecrets`; Omarchy installer
  scripts (`default-keyring.sh`, `sddm.sh`, `greetd.sh`, package lists).
- `pam_unix(8)`, `unix_chkpwd.c`, `pam.conf(5)`, `pam_faillock(8)`, `faillock.conf(5)`, `pam_fail_delay(3)`; swaylock `pam.c`
  and `pam/swaylock`; hyprlock `Pam.cpp`, `pam/hyprlock`, `Fingerprint.cpp`; gtklock `auth.c`; kscreenlocker README; Linux-PAM
  issue 109 (one handle per thread).
- polkit: `polkit(8)`, the Authority interface (`CheckAuthorization`, subjects), `polkit-agents`, `PolkitUnixProcess`,
  `pkcheck(1)`, CVE-2013-4288.
- `systemd-creds(1)`, `systemd-creds` source and `units/systemd-creds.socket`, systemd NEWS 250, 256, 257; RFC 9106 §4;
  OWASP Password Storage Cheat Sheet; NIST SP 800-63B §5.2.2 (rev 3) and §3.2.2 (rev 4); `argon2` 0.6.0 docs.

**Not verified from a primary source, and settled by the build's tests:** `polkit.dismissed`'s presence in the result;
whether a custom PAM service shares the person's faillock tally; a distro's `/etc/pam.d/login` and `other` on Arch,
Fedora and openSUSE; the fingerprint line's exact text; `systemd-creds --user` where systemd is not PID 1;
gnome-keyring with no system prompter.
