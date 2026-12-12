// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A harness that fronts several providers' sign-ins (Pi: `pi auth login <provider>`) lets the person pick one from
 * "Log in". The pick runs as an ordinary sign-in of the harness, with the program, arguments and check of that choice
 * in place of the catalog's own.
 */

import type { LoginChoice, ProviderDefinition } from "../providers";

/** `program` in the folder of `cliPath`, with its extension: `pi.cmd` beside `pi-acp.cmd`, `pi` beside `pi-acp`. */
export function siblingProgram(cliPath: string, program: string): string {
    const match = /^(.*[\\/])([^\\/]+)$/.exec(cliPath);
    if (!match) return program;
    const ext = /\.(cmd|exe|bat)$/i.exec(match[2])?.[0] ?? "";
    return `${match[1]}${program}${ext}`;
}

/** What `choice` signs in with: the provider as the sign-in flows read it, and the program that runs. */
export function choiceTarget(
    provider: ProviderDefinition,
    cliPath: string,
    choice: LoginChoice,
): { provider: ProviderDefinition; cliPath: string } {
    return {
        provider: {
            ...provider,
            authLoginCommand: choice.loginArgs,
            authCheckCommand: choice.checkArgs,
            requiresLoginTty: true,
            headlessLoginUrlUnsupported: false,
            loginEnterFirst: choice.enterFirst,
        },
        cliPath: siblingProgram(cliPath, choice.program),
    };
}
