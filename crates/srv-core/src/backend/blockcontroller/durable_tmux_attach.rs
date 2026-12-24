// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Telling a tmux client that attached from one that only ran. What a client's terminal shows is no proof: on Windows
//! the console host writes its own start codes before the client says anything, and ssh writes why it failed. Only
//! what tmux itself sends to a terminal it attaches to counts.

use std::time::Duration;

/// Sent by a tmux client as it takes over its terminal, and by nothing on the way to one: entering the alternate
/// screen (the console host swallows the first of the two and passes the second), and tmux's questions about what the
/// terminal is.
const FROM_TMUX: [&[u8]; 4] = [b"\x1b[?1049h", b"\x1b[22;0;0t", b"\x1b[>c", b"\x1b[>q"];

/// How much of the end of one read is kept, so that a sequence cut in two is still seen.
const KEPT: usize = 8;

/// How many clients in a row may fail at once before the pane stops asking.
const START_TRIES: u32 = 5;

/// A client that lived this long was not a failure to start, whatever it showed.
const AT_ONCE: Duration = Duration::from_secs(30);

/// Watches one client's output for its attach.
#[derive(Default)]
pub(super) struct AttachWatch {
    end: Vec<u8>,
    attached: bool,
}

impl AttachWatch {
    /// Takes the next bytes of the client's output. True once: at the read that shows it has attached.
    pub(super) fn just_attached(&mut self, bytes: &[u8]) -> bool {
        if self.attached {
            return false;
        }
        let mut seen = std::mem::take(&mut self.end);
        seen.extend_from_slice(bytes);
        self.attached = FROM_TMUX.iter().any(|sent| seen.windows(sent.len()).any(|w| w == *sent));
        seen.drain(..seen.len().saturating_sub(KEPT));
        self.end = seen;
        self.attached
    }
}

/// Where a run of clients that dropped stands: how long to back off, whether the drop was said, and how many
/// in a row failed at once.
#[derive(Default)]
pub(super) struct Drops {
    pub(super) attempt: u32,
    pub(super) noted: bool,
    failed_starts: u32,
}

impl Drops {
    /// A client ended and its session did not. True when the pane stops asking: `START_TRIES` in a row never
    /// attached and ended at once. A lost link (`link_failed`) is retried for as long as the pane is open.
    pub(super) fn gives_up(&mut self, attached: bool, link_failed: bool, lived: Duration) -> bool {
        if attached {
            // The next drop is a new failure: a fresh backoff and a fresh note, as the helper loop does.
            *self = Drops::default();
        } else if !link_failed && lived < AT_ONCE {
            self.failed_starts += 1;
        }
        self.failed_starts >= START_TRIES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the Windows console host wrote for a client that printed nothing and exited (seen on Windows 10).
    const CONSOLE_START: &[u8] = b"\x1b[6n\x1b[m\x1b]0;C:\\Windows\\System32\\OpenSSH\\ssh.exe\x07\x1b[?25h";

    fn attaches(reads: &[&[u8]]) -> usize {
        let mut watch = AttachWatch::default();
        reads.iter().filter(|r| watch.just_attached(r)).count()
    }

    #[test]
    fn the_console_hosts_start_codes_are_not_an_attach() {
        assert_eq!(attaches(&[CONSOLE_START]), 0);
    }

    #[test]
    fn what_ssh_or_tmux_says_on_failing_is_not_an_attach() {
        assert_eq!(attaches(&[CONSOLE_START, b"ssh: connect to host h port 22: Connection timed out\r\n"]), 0);
        assert_eq!(attaches(&[b"no sessions\r\n"]), 0);
        assert_eq!(attaches(&[b"open terminal failed: not a terminal\r\n"]), 0);
    }

    #[test]
    fn a_tmux_attach_is_seen_once_wherever_a_read_ends() {
        assert_eq!(attaches(&[CONSOLE_START, b"\x1b[?25l\x1b[K\x1b[22;0;0t\x1b[H", b"\x1b[>c\x1b[>q$ "]), 1);
        assert_eq!(attaches(&[b"\x1b[?1049h\x1b[22;0;0t"]), 1);
        assert_eq!(attaches(&[b"abc\x1b[22;", b"0;0t"]), 1);
        assert_eq!(attaches(&[b"\x1b", b"[", b">", b"q"]), 1);
    }

    const SOON: Duration = Duration::from_secs(1);

    #[test]
    fn a_client_that_keeps_failing_at_once_is_given_up_after_a_few_tries() {
        let mut drops = Drops::default();
        for _ in 1..START_TRIES {
            assert!(!drops.gives_up(false, false, SOON));
        }
        assert!(drops.gives_up(false, false, SOON));
    }

    #[test]
    fn a_lost_link_or_a_long_lived_client_is_retried_for_ever() {
        let mut drops = Drops::default();
        for _ in 0..50 {
            assert!(!drops.gives_up(false, true, SOON));
            assert!(!drops.gives_up(false, false, Duration::from_secs(600)));
        }
    }

    #[test]
    fn an_attach_starts_the_count_and_the_backoff_again() {
        let mut drops = Drops::default();
        for _ in 1..START_TRIES {
            drops.gives_up(false, false, SOON);
        }
        drops.attempt = 3;
        drops.noted = true;
        assert!(!drops.gives_up(true, false, SOON));
        assert_eq!((drops.attempt, drops.noted), (0, false));
        assert!(!drops.gives_up(false, false, SOON), "one failure after an attach is the first");
    }
}
