//! How a stopping pane's process is first asked to end, before the SIGKILL backstop.

/// Asks `target` (a pid, or a negated process group) to exit. A shell gets SIGHUP first, as a terminal
/// closing sends: an interactive shell ignores SIGTERM, and on a hang-up it exits and hangs up its own
/// jobs. A pane's own command gets SIGTERM alone, so its cleanup runs.
pub(super) fn ask_to_exit(target: libc::pid_t, runs_shell: bool) {
    // SAFETY: kill() is a well-defined POSIX syscall.
    unsafe {
        if runs_shell {
            libc::kill(target, libc::SIGHUP);
        }
        libc::kill(target, libc::SIGTERM);
    }
}
