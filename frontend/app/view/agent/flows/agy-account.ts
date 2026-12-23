// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An Antigravity CLI (`agy`) account is an agy home of its own (SPEC_AGY_MULTIPLE_ACCOUNTS_2026_12_12.md §3.1).
 *
 * agy has no variable for its home: the folder is given as the flag `--gemini-dir=<dir>` (of `agy acp`, so the sign-in is
 * `agy acp --login --gemini-dir=<dir>`), and agy keeps its sign-in in the operating system's credential store unless
 * `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` is set, which makes it write the token into that folder. So a login for an account
 * carries both. `AGENTMUX_AGY_HOME` (the provider's `authConfigDirEnvVar`) names the folder in AgentMux's own environment.
 *
 * Only an env that names the folder AND carries the switch is an account's: an agent on the machine's own sign-in has neither.
 */

const AGY = "agy";
/** agy's switch to keep its sign-in in a file of its home. */
export const AGY_FILE_STORAGE_VAR = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";

/** `authEnv` for a login into the account folder `authEnv[dirVar]`: agy gets the file-storage switch, any other provider none. */
export function withAccountEnv(providerId: string, authEnv: Record<string, string>, dirVar: string): Record<string, string> {
    if (providerId !== AGY || !authEnv[dirVar]) return authEnv;
    return { ...authEnv, [AGY_FILE_STORAGE_VAR]: "1" };
}

/** The login command, with agy's home flag when `authEnv` is an account's (see the file's note); otherwise as it is. */
export function accountLoginArgs(providerId: string, args: string[], authEnv: Record<string, string>, dirVar: string): string[] {
    const dir = authEnv[dirVar];
    if (providerId !== AGY || !dir || authEnv[AGY_FILE_STORAGE_VAR] !== "1") return args;
    return [...args, `--gemini-dir=${dir}`];
}

/**
 * Whether a login makes a folder of its own for an account. agy does so only when asked to (the Accounts view's Connect, or a
 * reconnect of an account): an agy agent's first sign-in from its pane stays the machine's own agy login, as before.
 */
export function mintsAccountDir(providerId: string, p: { addAccount?: boolean; existingAccountId?: string }): boolean {
    return providerId !== AGY || !!p.addAccount || !!p.existingAccountId;
}

/**
 * What a reconnect adds to each check of the sign-in: the account's old token file is still in its folder, so srv is told how
 * long ago this sign-in started and counts only a token written since (`agy_signin`). A new connect, and any other provider,
 * add nothing. Call it when the sign-in starts.
 */
export function reconnectCheckEnv(providerId: string, existingAccountId: string | undefined): () => Record<string, string> {
    const startedAt = performance.now();
    return (): Record<string, string> =>
        providerId === AGY && existingAccountId ? { AGENTMUX_SIGNIN_STARTED_AGO_MS: String(Math.round(performance.now() - startedAt)) } : {};
}
