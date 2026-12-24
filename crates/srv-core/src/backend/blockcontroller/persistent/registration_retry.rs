// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A persistent agent whose registration was skipped is registered again a moment later.
//!
//! The spawn path registers the agent without waiting for the reactive handler's lock (`try_register_agent_full`): it can run on
//! the very thread that holds it, and waiting there once froze the process. So it gives up after a few milliseconds. When many
//! agents start together the lock is busy for longer than that, and the registration was lost with nothing to bring it back: the
//! agent ran, but the machine's agent list left it out, its LAN announcement left it out, and a message from another computer was
//! held for it as if it were not running.
//!
//! The retry runs on a thread of its own, so it can wait for the lock without risk, and it stops as soon as there is nothing left
//! to do: the agent has a registration, the process has ended, or the attempts are used up.

use std::time::Duration;

/// How many times the registration is tried again, and how long the retry waits before each.
pub(super) const ATTEMPTS: u32 = 40;
pub(super) const DELAY: Duration = Duration::from_millis(250);

/// How a retry ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Healed {
    /// This retry registered the agent.
    Registered,
    /// Someone else registered it first: nothing to do, and nothing of theirs is replaced.
    AlreadyRegistered,
    /// The process this spawn started has ended, so there is nothing to register.
    ProcessEnded,
    /// Every attempt found the lock busy.
    GaveUp,
    /// The registration was refused for a reason another try would meet again: the retry stopped at once.
    Refused(String),
}

/// What one attempt found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// The agent was registered by this attempt.
    Registered,
    /// The agent already had a registration (any block's), which is left as it is.
    Present,
    /// The spawn's process has ended or been replaced.
    Ended,
    /// The handler's lock was busy.
    Busy,
    /// The registration was refused (an invalid agent id, a reserved name); trying again would be refused the same way.
    Refused(String),
}

/// Runs `attempt` until it registers, finds a registration, finds the process ended, or the attempts are used up; `wait` is the
/// pause between attempts. Everything one attempt does, the process check and the registration, happens inside `attempt`, so the
/// two cannot be separated by the process ending.
pub(super) fn heal(attempts: u32, mut wait: impl FnMut(), mut attempt: impl FnMut() -> Step) -> Healed {
    for n in 0..attempts {
        if n > 0 {
            wait();
        }
        match attempt() {
            Step::Registered => return Healed::Registered,
            Step::Present => return Healed::AlreadyRegistered,
            Step::Ended => return Healed::ProcessEnded,
            Step::Refused(why) => return Healed::Refused(why),
            Step::Busy => {}
        }
    }
    Healed::GaveUp
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A registration lost to a busy lock is made once the lock frees.
    #[test]
    fn a_busy_lock_is_tried_again_until_it_frees() {
        let tries = Cell::new(0);
        let waits = Cell::new(0);
        let out = heal(10, || waits.set(waits.get() + 1), || {
            tries.set(tries.get() + 1);
            if tries.get() < 4 { Step::Busy } else { Step::Registered }
        });
        assert_eq!((out, tries.get(), waits.get()), (Healed::Registered, 4, 3));
    }

    /// A registration somebody else made is never replaced, and is not tried again.
    #[test]
    fn a_registration_already_on_record_is_left_alone() {
        let tries = Cell::new(0);
        let out = heal(10, || {}, || {
            tries.set(tries.get() + 1);
            Step::Present
        });
        assert_eq!((out, tries.get()), (Healed::AlreadyRegistered, 1));
    }

    /// An agent whose process ended is not registered after the fact, which would leave a registration nothing removes.
    #[test]
    fn a_process_that_ended_stops_the_retry() {
        let tries = Cell::new(0);
        let out = heal(10, || {}, || {
            tries.set(tries.get() + 1);
            if tries.get() < 3 { Step::Busy } else { Step::Ended }
        });
        assert_eq!((out, tries.get()), (Healed::ProcessEnded, 3));
    }

    /// A refusal that is not a busy lock is told once and not tried again.
    #[test]
    fn a_refusal_stops_the_retry_at_once() {
        let tries = Cell::new(0);
        let out = heal(10, || {}, || {
            tries.set(tries.get() + 1);
            if tries.get() < 2 { Step::Busy } else { Step::Refused("reserved name".into()) }
        });
        assert_eq!((out, tries.get()), (Healed::Refused("reserved name".into()), 2));
    }

    /// The attempts are bounded.
    #[test]
    fn it_gives_up_after_the_attempts() {
        let tries = Cell::new(0);
        let out = heal(5, || {}, || {
            tries.set(tries.get() + 1);
            Step::Busy
        });
        assert_eq!((out, tries.get()), (Healed::GaveUp, 5));
        assert_eq!(heal(0, || {}, || Step::Registered), Healed::GaveUp);
    }
}
