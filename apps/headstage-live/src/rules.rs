//! When the room is on: the switch, and two rules that can work it.

use crate::dsp::Shared;
use crate::engine::Output;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Time between two looks for Steam.
const PAUSE: Duration = Duration::from_secs(2);

/// Both are off at first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    /// The room is on only while the sound goes to this output.
    pub only_with: Option<Output>,
    /// The room is off while Steam runs.
    pub off_for_steam: bool,
}

/// What the rules look at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    /// The sound goes to the output of the first rule.
    pub headphones: bool,
    pub steam: bool,
}

/// Why the room is on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    On,
    Headphones,
    Steam,
    Manual,
}

impl Reason {
    pub fn room_on(self) -> bool {
        self == Self::On
    }

    /// For `status`.
    pub fn word(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Headphones => "headphones",
            Self::Steam => "steam",
            Self::Manual => "manual",
        }
    }
}

/// Whether the room is on. `hand` is what the person chose with the switch,
/// as long as that choice stands.
pub fn decide(rules: &Rules, inputs: Inputs, hand: Option<bool>) -> Reason {
    match hand {
        Some(true) => Reason::On,
        Some(false) => Reason::Manual,
        None if rules.only_with.is_some() && !inputs.headphones => Reason::Headphones,
        None if rules.off_for_steam && inputs.steam => Reason::Steam,
        None => Reason::On,
    }
}

#[derive(Default)]
struct State {
    rules: Rules,
    /// Output the sound goes to; `None` until the engine has told.
    output: Option<Option<String>>,
    steam: bool,
    hand: Option<bool>,
    stopped: bool,
}

impl State {
    /// Inputs of rules that are off never change.
    fn inputs(&self) -> Inputs {
        let headphones = self.rules.only_with.as_ref().map(|o| &o.name);
        let output = self.output.as_ref().and_then(Option::as_ref);
        Inputs {
            headphones: headphones.is_some() && headphones == output,
            steam: self.rules.off_for_steam && self.steam,
        }
    }

    fn reason(&self) -> Reason {
        decide(&self.rules, self.inputs(), self.hand)
    }
}

/// Holds the rules and everything they depend on, and tells the audio thread.
pub struct Switch {
    shared: Arc<Shared>,
    /// Lists the running programs, one numbered folder each.
    programs: PathBuf,
    state: Mutex<State>,
    /// The watch for Steam has something to do.
    wake: Condvar,
}

impl Switch {
    /// `off` is the person's own choice, made earlier.
    pub fn new(shared: Arc<Shared>, rules: Rules, off: bool) -> Self {
        let programs = std::env::var_os("HEADSTAGE_PROC").unwrap_or_else(|| "/proc".into());
        let programs = PathBuf::from(programs);
        let state = State {
            steam: rules.off_for_steam && steam_runs(&programs),
            rules,
            hand: off.then_some(false),
            ..State::default()
        };
        let switch = Self {
            shared,
            programs,
            state: Mutex::new(state),
            wake: Condvar::new(),
        };
        switch.apply(&switch.lock());
        switch
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn apply(&self, state: &State) {
        let bypass = !state.reason().room_on();
        self.shared.bypass.store(bypass, Relaxed);
        // The correction belongs to the headphones, so neither the hand nor Steam counts.
        let other = state.rules.only_with.is_some() && !state.inputs().headphones;
        self.shared.other_output.store(other, Relaxed);
    }

    pub fn reason(&self) -> Reason {
        self.lock().reason()
    }

    pub fn rules(&self) -> Rules {
        self.lock().rules.clone()
    }

    /// Whether the person turned the room off; a rule's doing does not count.
    pub fn off_by_hand(&self) -> bool {
        self.lock().hand == Some(false)
    }

    /// The person works the switch. This stands until a rule's input changes.
    pub fn by_hand(&self, on: bool) {
        let mut state = self.lock();
        state.hand = Some(on);
        self.apply(&state);
    }

    pub fn set_rules(&self, rules: Rules) {
        let steam = rules.off_for_steam && steam_runs(&self.programs);
        let mut state = self.lock();
        if state.rules == rules {
            return;
        }
        (state.rules, state.steam) = (rules, steam);
        // A new rule works at once, unless the person turned the room off.
        state.hand = state.hand.filter(|on| !on);
        self.apply(&state);
        self.wake.notify_all();
    }

    /// The engine tells where the sound goes.
    pub fn set_output(&self, name: Option<String>) {
        self.observe(|state| {
            let first = state.output.is_none();
            state.output = Some(name);
            first
        });
    }

    /// `change` returns whether this was the first look, which is no change.
    fn observe(&self, change: impl FnOnce(&mut State) -> bool) {
        let mut state = self.lock();
        let before = state.inputs();
        let first = change(&mut state);
        if !first && state.inputs() != before {
            state.hand = None;
        }
        self.apply(&state);
    }

    /// Looks for Steam while its rule is on. Returns after [`Switch::stop`].
    pub fn watch(&self) {
        loop {
            let mut state = self.lock();
            while !state.stopped && !state.rules.off_for_steam {
                state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if !state.stopped {
                let waited = self.wake.wait_timeout(state, PAUSE);
                state = waited.unwrap_or_else(|e| e.into_inner()).0;
            }
            if state.stopped {
                return;
            }
            drop(state);
            let runs = steam_runs(&self.programs);
            self.observe(|state| {
                state.steam = runs;
                false
            });
        }
    }

    pub fn stop(&self) {
        self.lock().stopped = true;
        self.wake.notify_all();
    }
}

/// Whether a program of this user is called exactly `steam`.
#[cfg(unix)]
fn steam_runs(programs: &Path) -> bool {
    let owner = |path: &Path| std::fs::metadata(path).map(|m| m.uid()).ok();
    let me = owner(Path::new("/proc/self"));
    let Ok(list) = std::fs::read_dir(programs) else {
        return false;
    };
    list.flatten().any(|entry| {
        let name = entry.file_name();
        let number = name.as_encoded_bytes().iter().all(u8::is_ascii_digit);
        let path = entry.path();
        number
            && owner(&path) == me
            && std::fs::read(path.join("comm")).is_ok_and(|c| c.trim_ascii_end() == b"steam")
    })
}

#[cfg(not(unix))]
fn steam_runs(_programs: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::tests::TempDir;

    fn output(name: &str) -> Output {
        Output {
            name: name.into(),
            description: name.to_uppercase(),
        }
    }

    fn rules(only_with: Option<&str>, off_for_steam: bool) -> Rules {
        Rules {
            only_with: only_with.map(output),
            off_for_steam,
        }
    }

    fn switch(rules: Rules, off: bool, programs: &Path) -> Switch {
        let mut switch = Switch::new(Arc::new(Shared::new(48_000, 1024)), rules, off);
        switch.programs = programs.into();
        switch
    }

    #[test]
    fn the_hand_comes_first_then_headphones_then_steam() {
        let decide = |only: bool, steam_rule, headphones, steam, hand| {
            let rules = rules(only.then_some("a"), steam_rule);
            super::decide(&rules, Inputs { headphones, steam }, hand)
        };
        for bits in 0..16u8 {
            let [only, steam_rule, headphones, steam] = [1, 2, 4, 8].map(|b| bits & b != 0);
            let case = |hand| decide(only, steam_rule, headphones, steam, hand);
            assert_eq!(case(Some(true)), Reason::On);
            assert_eq!(case(Some(false)), Reason::Manual);
            let want = if only && !headphones {
                Reason::Headphones
            } else if steam_rule && steam {
                Reason::Steam
            } else {
                Reason::On
            };
            assert_eq!(case(None), want, "{bits:04b}");
        }
    }

    #[test]
    fn the_room_follows_the_headphones() {
        let s = switch(rules(Some("a"), false), false, Path::new("/none"));
        assert_eq!(s.reason(), Reason::Headphones);
        assert!(s.shared.bypass.load(Relaxed));
        s.set_output(Some("a".into()));
        assert_eq!(s.reason(), Reason::On);
        assert!(!s.shared.bypass.load(Relaxed));

        // By hand, until the headphones go; other outputs do not matter then.
        s.by_hand(false);
        s.set_output(Some("a".into()));
        assert_eq!((s.reason(), s.off_by_hand()), (Reason::Manual, true));
        s.set_output(Some("b".into()));
        assert_eq!((s.reason(), s.off_by_hand()), (Reason::Headphones, false));
        s.by_hand(true);
        s.set_output(None);
        s.set_output(Some("c".into()));
        assert_eq!(s.reason(), Reason::On);
        s.set_output(Some("a".into()));
        s.set_output(Some("b".into()));
        assert_eq!(s.reason(), Reason::Headphones);
    }

    #[test]
    fn the_correction_stays_with_the_headphones_whatever_the_hand_says() {
        let s = switch(rules(Some("a"), false), false, Path::new("/none"));
        let away = || s.shared.other_output.load(Relaxed);
        assert!(away());
        s.set_output(Some("a".into()));
        assert!(!away());
        s.by_hand(false);
        assert!(!away() && s.shared.bypass.load(Relaxed));
        s.set_output(Some("b".into()));
        s.by_hand(true);
        assert!(away() && !s.shared.bypass.load(Relaxed));
        // Without the rule there is no telling which output is the headphones.
        s.set_rules(Rules::default());
        assert!(!away());
    }

    #[test]
    fn without_a_rule_only_the_hand_counts() {
        let s = switch(Rules::default(), true, Path::new("/none"));
        for name in ["a", "b"] {
            s.set_output(Some(name.into()));
            assert_eq!((s.reason(), s.off_by_hand()), (Reason::Manual, true));
        }
        s.by_hand(true);
        assert_eq!((s.reason(), s.off_by_hand()), (Reason::On, false));
        // A new rule works at once.
        s.set_rules(rules(Some("a"), false));
        assert_eq!((s.reason(), s.off_by_hand()), (Reason::Headphones, false));
        s.set_rules(Rules::default());
        assert_eq!(s.reason(), Reason::On);
        // But it does not turn on what the person turned off.
        s.by_hand(false);
        s.set_rules(rules(Some("b"), false));
        assert_eq!(s.reason(), Reason::Manual);
    }

    #[test]
    fn a_choice_from_last_time_outlives_the_first_look() {
        let s = switch(rules(Some("a"), false), true, Path::new("/none"));
        s.set_output(Some("a".into()));
        assert_eq!(s.reason(), Reason::Manual);
        s.set_output(Some("b".into()));
        assert_eq!(s.reason(), Reason::Headphones);
    }

    #[cfg(unix)]
    #[test]
    fn only_a_program_called_exactly_steam_counts() {
        let dir = TempDir::new("programs");
        let add = |folder: &str, name: &str| {
            std::fs::create_dir_all(dir.0.join(folder)).unwrap();
            std::fs::write(dir.0.join(folder).join("comm"), name).unwrap();
        };
        assert!(!steam_runs(&dir.0.join("none")));
        add("12", "steamwebhelper\n");
        add("13", "Steam\n");
        add("self", "steam\n");
        std::fs::create_dir_all(dir.0.join("14")).unwrap();
        assert!(!steam_runs(&dir.0));

        let s = switch(Rules::default(), false, &dir.0);
        add("15", "steam\n");
        assert_eq!(s.reason(), Reason::On);
        s.set_rules(rules(None, true));
        assert_eq!(s.reason(), Reason::Steam);
        s.by_hand(true);
        add("15", "bash\n");
        std::thread::scope(|scope| {
            scope.spawn(|| s.watch());
            let start = std::time::Instant::now();
            while s.lock().hand.is_some() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20));
            }
            s.stop();
        });
        assert_eq!((s.reason(), s.lock().hand), (Reason::On, None));
    }
}
