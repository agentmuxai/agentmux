// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A path on another computer: a UNC path (`//host/…`, `\\host\…`, with either separator) or Windows' `\??\` form,
 * which can name one. Inline media never loads one and a link never opens one.
 */
export function isNetworkPath(path: string): boolean {
    return /^[\\/]{2}/.test(path) || /^[\\/]\?\?[\\/]/.test(path);
}
