//! Hands-free talking: where the owner's turn begins and ends, and whether
//! what the microphone heard was only the app's own voice. No sound and no
//! models here, so every case can be tested.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// Sound per decision, as the speech detector works.
pub const STEP: usize = 512;
const STEP_MS: usize = 32;
/// Speech for this long is a beginning, not a knock on the desk.
const BEGINS: usize = 192 / STEP_MS;
/// Quiet for this long ends a turn. People pause to think for less.
const ENDS: usize = 900 / STEP_MS;
/// Kept from before the beginning: the first sound of a word is quiet.
const BEFORE: usize = 480 / STEP_MS * STEP;
const LONGEST_TURN: usize = 90 * 1000 / STEP_MS * STEP;
/// Easier to go on than to begin.
const LOUD: f32 = 0.6;
const STILL: f32 = 0.35;

#[derive(Debug, PartialEq)]
pub enum Turn {
    Began,
    /// Everything that was said, with a little before it.
    Ended(Vec<f32>),
}

/// Cuts endless sound into turns.
#[derive(Default)]
pub struct Turns {
    sound: VecDeque<f32>,
    /// Steps of speech while waiting for a beginning.
    run: usize,
    quiet: usize,
    speaking: bool,
}

impl Turns {
    pub fn is_speaking(&self) -> bool {
        self.speaking
    }

    /// Samples of this turn so far.
    pub fn length(&self) -> usize {
        self.sound.len()
    }

    /// The last `samples` of this turn, or what there is.
    pub fn latest(&self, samples: usize) -> Vec<f32> {
        let skipped = self.sound.len().saturating_sub(samples);
        self.sound.iter().skip(skipped).copied().collect()
    }

    /// Forget all but the last `samples` of this turn, which goes on.
    pub fn keep_latest(&mut self, samples: usize) {
        let over = self.sound.len().saturating_sub(samples);
        self.sound.drain(..over);
    }

    /// The next step of sound and how likely it is speech.
    pub fn push(&mut self, sound: &[f32], speech: f32) -> Option<Turn> {
        self.sound.extend(sound);
        if !self.speaking {
            self.run = if speech > LOUD { self.run + 1 } else { 0 };
            if self.run >= BEGINS {
                self.speaking = true;
                self.quiet = 0;
                return Some(Turn::Began);
            }
            let kept = BEFORE + self.run * STEP;
            let over = self.sound.len().saturating_sub(kept);
            self.sound.drain(..over);
            return None;
        }
        self.quiet = if speech > STILL { 0 } else { self.quiet + 1 };
        if self.quiet >= ENDS || self.sound.len() >= LONGEST_TURN {
            let sound = std::mem::take(&mut self.sound).into();
            *self = Self::default();
            return Some(Turn::Ended(sound));
        }
        None
    }
}

/// The sound of the voice reaches the microphone a little later, and the
/// room keeps it for a moment.
const ROOM: Duration = Duration::from_millis(1500);
const REMEMBERED: Duration = Duration::from_secs(120);

/// What the app's own voice said, and when.
#[derive(Default)]
pub struct Said(VecDeque<Line>);

struct Line {
    from: Instant,
    to: Instant,
    words: String,
}

impl Said {
    pub fn add(&mut self, from: Instant, to: Instant, words: &str) {
        while self.0.front().is_some_and(|l| l.to + REMEMBERED < from) {
            self.0.pop_front();
        }
        self.0.push_back(Line {
            from,
            to,
            words: words.into(),
        });
    }

    /// The voice was stopped: what was still to come was never heard.
    pub fn stopped(&mut self, at: Instant) {
        self.0.retain(|l| l.from <= at);
        if let Some(last) = self.0.back_mut() {
            last.to = last.to.min(at);
        }
    }

    /// Whether words heard from `from` to `to` are only the app's own voice
    /// coming back through the microphone. When in doubt they are the
    /// owner's: a few of the voice's words among many others change nothing.
    pub fn is_echo(&self, heard: &str, from: Instant, to: Instant) -> bool {
        let own: Vec<String> = self
            .0
            .iter()
            .filter(|l| l.from <= to && l.to + ROOM >= from)
            .flat_map(|l| words(&l.words))
            .collect();
        if own.is_empty() {
            return false;
        }
        let heard = words(heard);
        if heard.is_empty() {
            return true;
        }
        let known: HashSet<&str> = own.iter().map(String::as_str).collect();
        let same = heard
            .iter()
            .filter(|w| known.contains(w.as_str()) || own.iter().any(|o| nearly(o, w)))
            .count();
        // One or two words, such as "stop" or "tak", have to follow each other
        // in the voice's words as well.
        if heard.len() <= 2 {
            return own.windows(heard.len()).any(|w| w == heard);
        }
        same * 10 >= heard.len() * 7
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// The same word with another ending or one letter misheard.
fn nearly(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let shorter = a.len().min(b.len());
    shorter >= 5
        && a.len().abs_diff(b.len()) <= 2
        && a.iter().zip(&b).take_while(|(x, y)| x == y).count() * 4 >= shorter * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(turns: &mut Turns, speech: f32, steps: usize) -> Vec<Turn> {
        (0..steps)
            .filter_map(|_| turns.push(&[speech; STEP], speech))
            .collect()
    }

    #[test]
    fn a_turn_begins_with_speech_and_ends_with_quiet() {
        let mut turns = Turns::default();
        assert!(run(&mut turns, 0.1, 500).is_empty());
        assert!(turns.length() <= BEFORE);
        // A knock.
        assert!(run(&mut turns, 0.9, BEGINS - 1).is_empty());
        assert!(run(&mut turns, 0.1, 100).is_empty());
        assert_eq!(run(&mut turns, 0.9, BEGINS), [Turn::Began]);
        assert!(turns.is_speaking());
        // A pause to think does not end it.
        assert!(run(&mut turns, 0.1, ENDS - 1).is_empty());
        assert!(run(&mut turns, 0.5, 20).is_empty());
        let ended = run(&mut turns, 0.1, ENDS);
        let [Turn::Ended(sound)] = &ended[..] else {
            panic!("{ended:?}")
        };
        assert_eq!(sound.len(), BEFORE + (BEGINS + ENDS - 1 + 20 + ENDS) * STEP);
        assert!(!turns.is_speaking());
        assert_eq!(turns.length(), 0);
    }

    #[test]
    fn the_voice_before_the_owner_is_left_out() {
        let mut turns = Turns::default();
        run(&mut turns, 0.9, 100);
        turns.keep_latest(STEP);
        assert_eq!(turns.latest(5 * STEP).len(), STEP);
        assert!(turns.is_speaking());
        let ended = run(&mut turns, 0.1, ENDS);
        assert_eq!(
            ended,
            [Turn::Ended(
                [[0.9; STEP].to_vec(), vec![0.1; ENDS * STEP]].concat()
            )]
        );
    }

    #[test]
    fn nobody_speaks_without_end() {
        let mut turns = Turns::default();
        let ended = run(&mut turns, 0.9, LONGEST_TURN / STEP + 1);
        assert_eq!(ended.len(), 2);
    }

    #[test]
    fn the_apps_own_voice_is_not_taken_for_the_owner() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut said = Said::default();
        said.add(
            at(0),
            at(4),
            "Plan na piątek jest gotowy, zespół dostał wiadomość.",
        );
        said.add(at(4), at(8), "Czy mam przygotować też raport?");
        let echo = |t: &str, from, to| said.is_echo(t, at(from), at(to));
        assert!(echo("plan na piątek jest gotowy zespół dostał", 0, 3));
        // Misheard here and there.
        assert!(echo("Plan na piątek jest gotowe, zespół dostała", 1, 4));
        assert!(echo("jest gotowy", 1, 2));
        // The owner, over the voice.
        assert!(!echo("Stop", 1, 2));
        assert!(!echo("Nie, plan zmieniamy na sobotę rano", 1, 4));
        assert!(!echo("Tak, przygotuj raport", 5, 9));
        // The same words long after the voice said them are the owner's.
        assert!(!echo("Plan na piątek jest gotowy", 20, 23));
        let mut said = said;
        said.stopped(at(2));
        assert!(!said.is_echo("czy mam przygotować też raport", at(5), at(8)));
        assert!(!Said::default().is_echo("", at(0), at(1)));
    }
}
