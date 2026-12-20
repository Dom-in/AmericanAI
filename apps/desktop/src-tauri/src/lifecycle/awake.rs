//! Keeping the computer awake while employees work: when, and letting go.
//! The Windows calls are in [`super::power`].

use serde::Serialize;

/// The operating system's side, so the rules can be tested without it.
pub trait Power {
    /// Running on mains power. Unknown counts as no.
    fn on_mains(&self) -> bool;
    /// Ask the system not to fall asleep on its own.
    fn hold(&mut self) -> Result<(), String>;
    /// Take the request back.
    fn release(&mut self) -> Result<(), String>;
}

/// What the owner sees.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AwakeState {
    /// The owner has not turned it on.
    #[default]
    Off,
    /// Turned on; nothing is running, so the computer may sleep.
    Idle,
    /// Turned on and work is running, but not on mains power.
    OnBattery,
    /// The computer is being kept awake now.
    Active,
    /// The system refused.
    Failed { reason: String },
}

pub struct KeepAwake<P: Power> {
    power: P,
    held: bool,
    /// The app is exiting: never ask again.
    finished: bool,
}

impl<P: Power> KeepAwake<P> {
    pub fn new(power: P) -> Self {
        Self {
            power,
            held: false,
            finished: false,
        }
    }

    /// Bring the request in line with the setting and the work. `working`
    /// is work that is really moving: nothing paused, stopped or waiting.
    pub fn update(&mut self, enabled: bool, working: bool) -> AwakeState {
        let wanted = if !enabled || self.finished {
            AwakeState::Off
        } else if !working {
            AwakeState::Idle
        } else if !self.power.on_mains() {
            AwakeState::OnBattery
        } else {
            AwakeState::Active
        };
        if wanted == AwakeState::Active {
            if !self.held {
                if let Err(reason) = self.power.hold() {
                    return AwakeState::Failed { reason };
                }
                self.held = true;
            }
        } else if let Err(reason) = self.let_go() {
            return AwakeState::Failed { reason };
        }
        wanted
    }

    /// Release for good, on exit.
    pub fn finish(&mut self) {
        self.finished = true;
        if let Err(e) = self.let_go() {
            tracing::warn!(error = %e, "the keep-awake request could not be taken back; Windows drops it when the app ends");
        }
    }

    fn let_go(&mut self) -> Result<(), String> {
        if self.held {
            self.power.release()?;
            self.held = false;
        }
        Ok(())
    }
}

impl<P: Power> Drop for KeepAwake<P> {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Log {
        mains: bool,
        held: bool,
        holds: u32,
        releases: u32,
        refuse: bool,
    }
    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<Log>>);

    impl Power for Fake {
        fn on_mains(&self) -> bool {
            self.0.borrow().mains
        }
        fn hold(&mut self) -> Result<(), String> {
            let mut l = self.0.borrow_mut();
            if l.refuse {
                return Err("refused".into());
            }
            assert!(!l.held, "held twice");
            l.held = true;
            l.holds += 1;
            Ok(())
        }
        fn release(&mut self) -> Result<(), String> {
            let mut l = self.0.borrow_mut();
            assert!(l.held, "released without a request");
            l.held = false;
            l.releases += 1;
            Ok(())
        }
    }

    fn on_mains() -> (Fake, KeepAwake<Fake>) {
        let fake = Fake::default();
        fake.0.borrow_mut().mains = true;
        (fake.clone(), KeepAwake::new(fake))
    }

    #[test]
    fn off_by_default_and_only_while_work_runs() {
        let (fake, mut k) = on_mains();
        assert_eq!(k.update(false, true), AwakeState::Off);
        assert_eq!(k.update(true, false), AwakeState::Idle);
        assert_eq!(fake.0.borrow().holds, 0);
        assert_eq!(k.update(true, true), AwakeState::Active);
        assert_eq!(k.update(true, true), AwakeState::Active);
        assert_eq!(fake.0.borrow().holds, 1, "one request, not one per check");
    }

    #[test]
    fn released_when_work_stops_or_pauses_and_when_turned_off() {
        let (fake, mut k) = on_mains();
        // Stopped or paused work is not "working".
        k.update(true, true);
        assert_eq!(k.update(true, false), AwakeState::Idle);
        assert!(!fake.0.borrow().held);
        k.update(true, true);
        assert_eq!(k.update(false, true), AwakeState::Off);
        assert!(!fake.0.borrow().held);
        assert_eq!(fake.0.borrow().releases, 2);
    }

    #[test]
    fn never_on_battery_and_released_when_the_plug_is_pulled() {
        let (fake, mut k) = on_mains();
        assert_eq!(k.update(true, true), AwakeState::Active);
        fake.0.borrow_mut().mains = false;
        assert_eq!(k.update(true, true), AwakeState::OnBattery);
        assert!(!fake.0.borrow().held);
        fake.0.borrow_mut().mains = true;
        assert_eq!(k.update(true, true), AwakeState::Active);
    }

    #[test]
    fn released_on_exit_and_never_asked_for_again() {
        let (fake, mut k) = on_mains();
        k.update(true, true);
        k.finish();
        assert!(!fake.0.borrow().held);
        // A late check while the app is shutting down.
        assert_eq!(k.update(true, true), AwakeState::Off);
        assert_eq!(fake.0.borrow().holds, 1);

        let (fake, mut k) = on_mains();
        k.update(true, true);
        drop(k);
        assert!(!fake.0.borrow().held, "dropping releases too");
    }

    #[test]
    fn a_refusal_is_reported_and_tried_again() {
        let (fake, mut k) = on_mains();
        fake.0.borrow_mut().refuse = true;
        assert_eq!(
            k.update(true, true),
            AwakeState::Failed {
                reason: "refused".into()
            }
        );
        fake.0.borrow_mut().refuse = false;
        assert_eq!(k.update(true, true), AwakeState::Active);
    }
}
