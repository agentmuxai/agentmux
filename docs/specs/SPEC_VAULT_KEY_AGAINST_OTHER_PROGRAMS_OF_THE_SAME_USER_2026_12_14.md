# SPEC: The Vault key against other programs of the same user

**Status:** active — the memory part is built in PR #10050.
**Author:** Wren@narko (2026-12-14).
**Scope:** what another program running as the same person can do to reach the Vault key and the secrets that open with it, on each platform, and what AgentMux does about it without adding a prompt. Not an opt-in Vault lock (Windows Hello, Touch ID, a passkey) and not a separate service account: both are possible later features.
**Hard rule:** no new prompt of any kind on any platform.

## 1. What each platform refuses to another program of the same user

| | The key's home | Another program asking for it | Reading the server's memory |
|---|---|---|---|
| **macOS** | the login keychain, an item whose access list trusts only the server program (the designated requirement `identifier "ai.agentmux.srv"` plus the Developer ID team) and whose partition list is the team | gets the system's allow/deny prompt, not the key | refused: the app is signed with the hardened runtime and no `get-task-allow`, and the process refuses a debugger |
| **Linux** | the desktop's Secret Service; on a headless server the file store, sealed by `systemd-creds` where it works | **not refused:** the Secret Service gives an unlocked collection to any program of the user on the session bus; `systemd-creds` opens for any program of the user | refused: the process is not dumpable, so no `ptrace`, no `/proc/<pid>/mem`, `environ`, `maps` or `fd`, and no core dump |
| **Windows** | the Credential Manager; on a headless service the file store, protected by DPAPI | **not refused:** the Credential Manager and DPAPI open for any program running as the same account | refused: the process's access list takes away reading and writing its memory, creating threads in it and copying its handles |

A development build keeps its own file store and stays attachable (people debug those), and a process started with `AGENTMUX_ALLOW_PTRACE` stays attachable too.

## 2. What was built

- **A headless server refuses memory access too.** The desktop's server, host and launcher already did; the headless server, which also holds the key, was left out. `agentmux status`, `stop` and `doctor` tell the server from a reused process id by its image, and on Linux a server that refuses memory access also refuses its `/proc/<pid>/exe` link, so the first word of its command line stands in for it. The launcher's check of a held `srv.lock` reads the server's environment to tell a headless server from the stale one of a closed desktop app, which a server that refuses memory access also refuses (an environment-only headless start would read as a desktop one and be stopped), so a server with no launcher writes `srv.kind` beside its lock and the launcher reads that too.
- **A test pins the macOS entitlements.** The signed app must have no `get-task-allow` (which would let any program of the user take its task port), no `allow-dyld-environment-variables` and no debugger entitlement.
- **Tests no longer make the machine's real Vault key.** A test that saves to the Vault without a test key made the real key in the login keychain, trusted only by that test binary. The test state now sets the test key.
- **The macOS item needed no change.** Its access list was read (metadata only, nothing secret) on a Mac: only the server program is a trusted application, the partition list is the team's, and the requirement is the same string across releases, so an upgrade does not change what the list trusts and does not prompt.

## 3. The honest limits

- On **Linux and Windows** the key's home is the operating system's own store, and that store opens for any program of the same user. Hardening the server's memory keeps a program from reading the key out of the running server; it does not keep it from asking the store. Only a lock the person opens (a later, opt-in feature) closes that.
- On every platform a program of the same user can still watch the keyboard or the screen, or ask the person to click Allow on a prompt that is not ours.
- Administrators and the system ignore these controls; on Windows a process holding the debug privilege reads any process.

## 4. Not done here

A minimal set of entitlements for the macOS server (it carries the desktop's JIT and library-validation entitlements it does not need) is a separate change that needs a test on a signed build.
