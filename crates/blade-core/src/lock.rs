//! Who may edit the timeline right now. While an agent works it holds the
//! timeline, so the person's edits cannot shift the times it is working
//! with. The person can take over at any time, and then agents can still
//! read but not edit until the person hands back. See docs/spec/04-editing.md.
//!
//! Times are Unix milliseconds, passed in, so this is easy to test.

use crate::error::{Error, Result};

/// An agent's hold lapses this long after its last request.
pub const AGENT_LEASE_MS: i64 = 60_000;
/// The person's hold lapses this long after their last edit.
pub const PERSON_IDLE_MS: i64 = 120_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    /// The agent that made the last request. Several agents can work at
    /// once; the lock only keeps the person out of their way.
    Agent(String),
    Person,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
    pub holder: Holder,
    /// What the agent is doing, like `searching for "outlook"`.
    pub doing: String,
    pub until: i64,
}

/// An agent's renewed hold is told to the app again once it has moved this
/// far past what the app was last told, so the app's countdown stays right
/// without an event for every request.
const RETELL_MS: i64 = 10_000;

#[derive(Clone, Debug, Default)]
pub struct Gate {
    lock: Option<Lock>,
    /// The expiry last reported as a change, see `agent`.
    told_until: i64,
}

impl Gate {
    /// The lock, if it has not lapsed.
    pub fn current(&self, now: i64) -> Option<&Lock> {
        self.lock.as_ref().filter(|l| l.until > now)
    }

    /// An agent's request. Takes or renews the agent's hold, unless the
    /// person holds the timeline: then reads go through and edits are
    /// refused with `taken_over`. Returns true when the app should hear of
    /// it: a new holder, a new activity, or a lease renewed well past what
    /// was last told.
    pub fn agent(&mut self, name: &str, doing: Option<&str>, edit: bool, now: i64) -> Result<bool> {
        if let Some(Lock { holder: Holder::Person, .. }) = self.current(now) {
            return if edit {
                Err(Error::coded(
                    "taken_over",
                    "the person took over the timeline. Wait until they hand it back, or ask them in chat. Reading still works",
                ))
            } else {
                Ok(false)
            };
        }
        let held = self.current(now).cloned();
        let doing = match (doing, &held) {
            (Some(text), _) => text.to_string(),
            (None, Some(lock)) => lock.doing.clone(),
            (None, None) => String::new(),
        };
        let until = held.as_ref().map_or(0, |l| l.until).max(now + AGENT_LEASE_MS);
        let holder = Holder::Agent(name.to_string());
        let changed = match &held {
            Some(lock) => {
                lock.holder != holder || lock.doing != doing || until - self.told_until >= RETELL_MS
            }
            None => true,
        };
        if changed {
            self.told_until = until;
        }
        self.lock = Some(Lock {
            holder,
            doing,
            until,
        });
        Ok(changed)
    }

    /// An agent asks to hold the timeline for `for_ms`, through a long
    /// think between commands.
    pub fn agent_hold(&mut self, name: &str, for_ms: i64, now: i64) -> Result<()> {
        self.agent(name, None, true, now)?;
        if let Some(lock) = self.lock.as_mut() {
            lock.until = lock.until.max(now + for_ms);
        }
        Ok(())
    }

    /// An agent hands the timeline back. False if it did not hold it.
    pub fn agent_release(&mut self, now: i64) -> bool {
        let held = matches!(self.current(now), Some(Lock { holder: Holder::Agent(_), .. }));
        if held {
            self.lock = None;
        }
        held
    }

    /// The person's request. Refuses an edit with `locked` while an agent
    /// holds the timeline, and renews the person's own hold.
    pub fn person(&mut self, edit: bool, now: i64) -> Result<()> {
        match self.current(now) {
            Some(Lock { holder: Holder::Agent(name), .. }) if edit => Err(Error::coded(
                "locked",
                format!("{name} is working on the timeline. Take over to edit (Cmd-.)"),
            )),
            Some(Lock { holder: Holder::Person, .. }) if edit => {
                if let Some(lock) = self.lock.as_mut() {
                    lock.until = now + PERSON_IDLE_MS;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The person takes the timeline, from an agent or when free.
    pub fn take_over(&mut self, now: i64) {
        self.lock = Some(Lock {
            holder: Holder::Person,
            doing: String::new(),
            until: now + PERSON_IDLE_MS,
        });
    }

    /// The person gives the timeline back to whoever asks next.
    pub fn hand_back(&mut self) {
        self.lock = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(result: Result<impl std::fmt::Debug>) -> String {
        match result {
            Err(Error::Coded { code, .. }) => code.to_string(),
            other => panic!("expected a coded error, got {other:?}"),
        }
    }

    #[test]
    fn an_agent_request_locks_the_person_out_of_edits() {
        let mut gate = Gate::default();
        assert!(gate.person(true, 0).is_ok(), "free: the person edits");
        assert!(gate.agent("claude", Some("searching"), false, 1_000).unwrap());
        assert_eq!(code(gate.person(true, 2_000)), "locked");
        assert!(gate.person(false, 2_000).is_ok(), "watching still works");
        // Another agent works alongside and takes over the label.
        assert!(gate.agent("codex", None, true, 3_000).is_ok());
        let lock = gate.current(3_000).unwrap();
        assert_eq!(lock.holder, Holder::Agent("codex".into()));
        assert_eq!(lock.doing, "searching", "no new text keeps the last one");
    }

    #[test]
    fn steady_requests_are_told_now_and_then() {
        let mut gate = Gate::default();
        assert!(gate.agent("claude", Some("reading"), false, 0).unwrap(), "new hold");
        assert!(!gate.agent("claude", Some("reading"), false, 500).unwrap(), "same hold");
        assert!(gate.agent("claude", Some("cutting"), true, 1_000).unwrap(), "new activity");
        assert!(!gate.agent("claude", None, false, 5_000).unwrap());
        assert!(
            gate.agent("claude", None, false, 11_000).unwrap(),
            "renewed 10 s past what the app last heard"
        );
        assert!(gate.agent("codex", None, false, 11_500).unwrap(), "new agent");
    }

    #[test]
    fn the_agent_hold_lapses_without_requests() {
        let mut gate = Gate::default();
        gate.agent("claude", None, false, 0).unwrap();
        gate.agent("claude", None, false, 30_000).unwrap();
        assert!(gate.current(30_000 + AGENT_LEASE_MS - 1).is_some(), "renewed");
        assert!(gate.current(30_000 + AGENT_LEASE_MS).is_none());
        assert!(gate.person(true, 30_000 + AGENT_LEASE_MS).is_ok());
    }

    #[test]
    fn taking_over_stops_agent_edits_but_not_reads() {
        let mut gate = Gate::default();
        gate.agent("claude", Some("cutting"), true, 0).unwrap();
        gate.take_over(1_000);
        assert!(gate.person(true, 2_000).is_ok());
        assert_eq!(code(gate.agent("claude", None, true, 3_000)), "taken_over");
        assert!(!gate.agent("claude", None, false, 3_000).unwrap(), "reads go through");
        // Each edit by the person keeps the hold; idle, it lapses.
        gate.person(true, 100_000).unwrap();
        assert!(gate.current(100_000 + PERSON_IDLE_MS - 1).is_some());
        assert!(gate.agent("claude", None, true, 100_000 + PERSON_IDLE_MS).is_ok());
    }

    #[test]
    fn hand_back_and_release() {
        let mut gate = Gate::default();
        gate.take_over(0);
        gate.hand_back();
        assert!(gate.agent("claude", None, true, 1).is_ok());
        assert!(gate.agent_release(2));
        assert!(gate.current(2).is_none());
        assert!(!gate.agent_release(3), "nothing to release");
        gate.agent_hold("claude", 600_000, 10).unwrap();
        assert!(gate.current(10 + 599_999).is_some(), "an explicit hold outlasts the lease");
        gate.take_over(20);
        assert_eq!(code(gate.agent_hold("claude", 1_000, 30)), "taken_over");
    }
}
