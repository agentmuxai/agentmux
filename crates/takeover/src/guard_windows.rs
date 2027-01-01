// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The guard on Windows: a hook thread that only blocks, a thread for the
//! overlays, and the main thread, which watches both, srv and the computer.
//! Every end terminates the process, which takes hooks and overlays with it.

mod hooks;
mod overlay;
mod system;

use std::io::{BufRead, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

use crate::protocol::{self, FromGuard, ToGuard};
use crate::rules::{Blocker, EndReason, Step};
use crate::{DRAIN_MS, HEARTBEAT_LOST_MS, HEARTBEAT_MS, MAX_MINUTES};

const TICK: Duration = Duration::from_millis(50);
/// A hook or overlay thread that doesn't answer for this long ends the guard.
const WATCHDOG_MS: u64 = 500;
const CONDITIONS_MS: u64 = 200;
const PROBE_ANSWER_MS: u64 = 500;

static BLOCKER: Mutex<Option<Blocker>> = Mutex::new(None);

fn blocker() -> MutexGuard<'static, Option<Blocker>> {
    BLOCKER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Milliseconds since the first call.
pub(super) fn now() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub(super) fn die() -> ! {
    // Not ExitProcess: a hung thread must not be able to delay the end.
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::abort();
}

/// What the other threads tell the main one.
pub(super) enum Msg {
    Command(ToGuard),
    /// srv's end of the pipe closed.
    SrvGone,
    Step(Step),
    /// Something on the computer that ends the takeover.
    Happened(EndReason),
}

pub(super) fn run() -> i32 {
    system::set_dpi_aware();
    let (tx, rx) = mpsc::channel::<Msg>();
    let out = writer();
    let mut lines = std::io::stdin().lock().lines();
    let start = lines.next().and_then(Result::ok).and_then(|l| serde_json::from_str::<ToGuard>(&l).ok());
    let Some(ToGuard::Start { agent, mark, probe, minutes, watch }) = start else {
        return 2;
    };
    drop(lines);
    read_commands(tx.clone());
    let limit_ms = minutes.clamp(1, MAX_MINUTES) * 60_000;
    *blocker() = Some(Blocker::new(mark, probe, limit_ms, now()));

    match Session::start(&agent, probe, watch, tx) {
        Ok(session) => session.watch(rx, out),
        Err(reason) => finish(&out, reason),
    }
}

struct Session {
    probe: u32,
    watched: system::Watched,
    computer: system::Computer,
    hooks: hooks::Hooks,
    overlay: overlay::Overlay,
    /// A self-check in flight: the count to reach and the deadline.
    probing: Option<(u64, u64)>,
    /// Actions waiting for that check.
    checks: Vec<u64>,
}

impl Session {
    fn start(agent: &str, probe: u32, watch: Vec<u32>, tx: Sender<Msg>) -> Result<Self, EndReason> {
        let began = now();
        let step = |done: &str| note(format_args!("start: {done} after {} ms", now().saturating_sub(began)));
        step("running");
        // One takeover on the computer, whichever AgentMux asked.
        system::claim_computer()?;
        let watched = system::Watched::open(&watch)?;
        let computer = system::Computer::read().map_err(|_| EndReason::CannotBlock)?;
        if let Some(reason) = computer.wrong_now() {
            return Err(reason);
        }
        step("computer read");
        // The overlays first: the hooks never go in without them.
        let overlay = overlay::Overlay::start(agent, tx.clone()).map_err(|_| EndReason::CannotBlock)?;
        step("overlay up");
        let hooks = hooks::Hooks::start(tx).map_err(|_| EndReason::CannotBlock)?;
        step("hooks in");
        Ok(Self { probe, watched, computer, hooks, overlay, probing: None, checks: Vec::new() })
    }

    fn watch(mut self, rx: Receiver<Msg>, out: Out) -> ! {
        out.send(&FromGuard::Started);
        let began = now();
        let (mut heard, mut last, mut looked, mut probed) = (began, began, 0u64, 0u64);
        let mut shown = None;
        loop {
            let mut steps = Vec::new();
            let mut ending = None;
            let message = rx.recv_timeout(TICK).ok();
            for msg in message.into_iter().chain(rx.try_iter()) {
                match msg {
                    Msg::Command(ToGuard::Ping) => {
                        heard = now();
                        out.send(&FromGuard::Pong);
                    }
                    Msg::Command(ToGuard::Check { seq }) => {
                        heard = now();
                        self.checks.push(seq);
                        self.probe_now();
                    }
                    Msg::Command(ToGuard::End { reason }) => ending = Some(reason),
                    Msg::Command(ToGuard::Start { .. }) => {}
                    Msg::SrvGone => ending = Some(EndReason::AgentMuxGone),
                    Msg::Step(step) => steps.push(step),
                    Msg::Happened(reason) => ending = Some(reason),
                }
            }
            let t = now();
            // A jump in the clock: the computer slept, or the guard was frozen.
            if t.saturating_sub(last) > HEARTBEAT_LOST_MS {
                ending = Some(EndReason::Sleep);
            } else if t.saturating_sub(self.hooks.seen().min(self.overlay.seen()).max(began)) > WATCHDOG_MS {
                let (hooks, overlay) = (t.saturating_sub(self.hooks.seen()), t.saturating_sub(self.overlay.seen()));
                note(format_args!("a thread stopped answering: hooks {hooks} ms ago, overlay {overlay} ms ago"));
                die();
            }
            last = t;
            self.hooks.ping();
            self.overlay.ping();
            if t.saturating_sub(heard) > HEARTBEAT_LOST_MS {
                ending = Some(EndReason::AgentMuxGone);
            }
            if t.saturating_sub(looked) >= CONDITIONS_MS {
                looked = t;
                ending = ending.or_else(|| self.watched.gone()).or_else(|| self.computer.wrong_now());
            }

            {
                let mut b = blocker();
                if let Some(b) = b.as_mut() {
                    let held = !b.blocking() && system::anything_held();
                    steps.extend(b.tick(t, held));
                    if let Some(reason) = ending {
                        steps.extend(b.end(reason));
                    }
                }
            }
            for step in steps {
                match step {
                    Step::Block => {
                        shown = Some(overlay::Shows::Control);
                        self.overlay.show(overlay::Shows::Control);
                        probed = 0;
                        out.send(&FromGuard::Active);
                    }
                    Step::Ending(reason) => out.send(&FromGuard::Ending { reason }),
                    Step::Finished(reason) => self.over(&out, reason),
                }
            }

            let (blocking, countdown, seen) = blocker().as_ref().map_or((false, None, 0), |b| (b.blocking(), b.countdown(t), b.probes_seen()));
            if !blocking {
                let want = countdown.map_or(overlay::Shows::LetGo, overlay::Shows::Countdown);
                if shown != Some(want) {
                    shown = Some(want);
                    self.overlay.show(want);
                }
                continue;
            }
            self.check_hooks(&out, seen, t, &mut probed);
        }
    }

    /// A hook Windows removed says nothing: end rather than show a band over free input.
    fn check_hooks(&mut self, out: &Out, seen: u64, t: u64, probed: &mut u64) {
        match self.probing {
            Some((goal, _)) if seen >= goal => {
                self.probing = None;
                for seq in self.checks.drain(..) {
                    out.send(&FromGuard::Checked { seq });
                }
            }
            Some((goal, by)) if t >= by => {
                note(format_args!("self-check failed: the hooks saw {seen} of {goal} probes"));
                let step = blocker().as_mut().and_then(|b| b.end(EndReason::CannotBlock));
                if step.is_some() {
                    self.over(out, EndReason::CannotBlock);
                }
            }
            Some(_) => {}
            None if t.saturating_sub(*probed) >= HEARTBEAT_MS => {
                *probed = t;
                self.probe_now();
            }
            None => {}
        }
    }

    fn probe_now(&mut self) {
        if self.probing.is_some() {
            return;
        }
        let Some(seen) = blocker().as_ref().filter(|b| b.blocking()).map(Blocker::probes_seen) else {
            return;
        };
        // One keyboard and one mouse event: each hook must see its own.
        self.probing = Some((seen + 2, now() + PROBE_ANSWER_MS));
        system::send_probe(self.probe);
    }

    /// Input is the person's again: hide, say why, and stay only to drop what the agent
    /// was still sending.
    fn over(&self, out: &Out, reason: EndReason) -> ! {
        let held = blocker().as_ref().map(Blocker::agent_held).unwrap_or_default();
        system::release(&held);
        self.overlay.hide();
        out.send_and_wait(&FromGuard::Ended { reason });
        std::thread::sleep(Duration::from_millis(DRAIN_MS));
        die();
    }
}

/// Why the guard is ending, for srv's log: a guard that dies says nothing else.
fn note(what: std::fmt::Arguments) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{what}");
}

/// Control never started: say why, and end the process.
fn finish(out: &Out, reason: EndReason) -> ! {
    out.send_and_wait(&FromGuard::Ended { reason });
    die();
}

fn read_commands(tx: Sender<Msg>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Ok(command) = serde_json::from_str::<ToGuard>(&line) {
                if tx.send(Msg::Command(command)).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Msg::SrvGone);
    });
}

/// stdout, on a thread of its own: a srv that stops reading must not stall the guard.
struct Out(Sender<(String, Option<Sender<()>>)>);

impl Out {
    fn send(&self, message: &FromGuard) {
        let _ = self.0.send((protocol::line(message), None));
    }

    fn send_and_wait(&self, message: &FromGuard) {
        let (done, wait) = mpsc::channel();
        let _ = self.0.send((protocol::line(message), Some(done)));
        let _ = wait.recv_timeout(Duration::from_millis(300));
    }
}

fn writer() -> Out {
    let (tx, rx) = mpsc::channel::<(String, Option<Sender<()>>)>();
    std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        for (line, done) in rx {
            let _ = writeln!(stdout, "{line}").and_then(|()| stdout.flush());
            if let Some(done) = done {
                let _ = done.send(());
            }
        }
    });
    Out(tx)
}
