// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What "Add one-time code" takes besides pictures: a text file of otpauth links (Ente Auth's export, one per line or separated by
// commas) and an Aegis or 2FAS backup as JSON. The pane reads the file as text and sends it to srv, which reads the accounts out
// of it; a backup protected by a password is sent with the password the person types, and srv uses it for that call only.

/** The most a file may be: srv takes 256 KB of text at once. */
export const MOST_FILE_BYTES = 256 * 1024;

/** Whether `file` is a text file or a backup the panel reads (a picture is read as a QR code instead). */
export function isKeyFile(file: { name: string; type: string }): boolean {
    return /\.(json|txt|csv)$/i.test(file.name) || file.type === "application/json" || file.type === "text/plain";
}

/**
 * Whether `text` is a backup that needs its password: an Aegis file with its database as one sealed string, or a 2FAS file with
 * no services in the clear and `servicesEncrypted` instead. Looked at without reading the accounts of a backup that has none to hide.
 */
export function isProtectedBackup(text: string): boolean {
    const t = (text.charCodeAt(0) === 0xfeff ? text.slice(1) : text).trim();
    if (!t.startsWith("{")) return false;
    if (/"db"\s*:\s*"/.test(t)) return true;
    return /"servicesEncrypted"\s*:\s*"/.test(t) && !/"services"\s*:\s*\[\s*\{/.test(t);
}
