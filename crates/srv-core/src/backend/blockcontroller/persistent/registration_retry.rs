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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Healed {
    /// This retry registered the agent.
    Registered,
    /// Someone else registered it first: nothing to do, and nothing of theirs is replaced.
    AlreadyRegistered,
    /// The process this spawn started has ended, so there is nothing to register.
    ProcessEnded,
    /// Every attempt found the lock busy.
    GaveUp,
}

/// Tries `register` until one of the outcomes of [`Healed`]. Before each attempt `alive` says whether the spawn's process still
/// runs, and `registered` whether the agent already has a registration on record (any block's: registering evicts another
/// block's registration of the same agent, which a late retry must not do). `wait` is the pause between attempts.
pub(super) fn heal(
    attempts: u32,
    mut wait: impl FnMut(),
    alive: impl Fn() -> bool,
    registered: impl Fn() -> bool,
    mut register: impl FnMut() -> Result<(), String>,
) -> Healed {
    for attempt in 0..attempts {
        if attempt > 0 {
            wait();
        }
        if !alive() {
            return Healed::ProcessEnded;
        }
        if registered() {
            return Healed::AlreadyRegistered;
        }
        if register().is_ok() {
            return Healed::Registered;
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
        let out = heal(
            10,
            || waits.set(waits.get() + 1),
            || true,
            || false,
            || {
                tries.set(tries.get() + 1);
                if tries.get() < 4 { Err("busy".into()) } else { Ok(()) }
            },
        );
        assert_eq!((out, tries.get(), waits.get()), (Healed::Registered, 4, 3));
    }

    /// A registration somebody else made is never replaced.
    #[test]
    fn a_registration_already_on_record_is_left_alone() {
        let tried = Cell::new(false);
        let out = heal(10, || {}, || true, || true, || {
            tried.set(true);
            Ok(())
        });
        assert_eq!(out, Healed::AlreadyRegistered);
        assert!(!tried.get());
    }

    /// An agent whose process ended is not registered after the fact, which would leave a registration nothing removes.
    #[test]
    fn a_process_that_ended_is_not_registered() {
        let ended = Cell::new(false);
        let tries = Cell::new(0);
        let out = heal(
            10,
            || ended.set(true),
            || !ended.get(),
            || false,
            || {
                tries.set(tries.get() + 1);
                Err("busy".into())
            },
        );
        assert_eq!((out, tries.get()), (Healed::ProcessEnded, 1));
    }

    /// The attempts are bounded.
    #[test]
    fn it_gives_up_after_the_attempts() {
        let tries = Cell::new(0);
        let out = heal(5, || {}, || true, || false, || {
            tries.set(tries.get() + 1);
            Err("busy".into())
        });
        assert_eq!((out, tries.get()), (Healed::GaveUp, 5));
        assert_eq!(heal(0, || {}, || true, || false, || Ok(())), Healed::GaveUp);
    }
}
