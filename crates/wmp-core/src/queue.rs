//! The queue: what plays one after another. It is kept with the settings, so it is there again the next time.

use serde::{Deserialize, Serialize};

/// How much the queue holds.
pub const MOST: usize = 1000;

/// What happens at the end of a file or of the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    One,
    All,
}

impl Repeat {
    pub fn parse(s: &str) -> Repeat {
        match s {
            "one" => Repeat::One,
            "all" => Repeat::All,
            _ => Repeat::Off,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue {
    pub items: Vec<String>,
    /// The one that plays, or played last. `None` while something outside the queue plays.
    pub at: Option<usize>,
}

impl Queue {
    /// Puts these at the end, and says where the first of them is.
    pub fn add(&mut self, paths: impl IntoIterator<Item = String>) -> usize {
        let first = self.items.len();
        self.items.extend(paths);
        self.items.truncate(MOST);
        first.min(self.items.len().saturating_sub(1))
    }

    pub fn current(&self) -> Option<&str> {
        self.items.get(self.at?).map(String::as_str)
    }

    /// The one to play is this one.
    pub fn go_to(&mut self, i: usize) -> Option<String> {
        let path = self.items.get(i)?.clone();
        self.at = Some(i);
        Some(path)
    }

    /// Something was opened: it is the queue's when the queue has it and is at it.
    pub fn opened(&mut self, path: &str) {
        if self.current() != Some(path) {
            self.at = None;
        }
    }

    /// Which one comes after the one that plays.
    pub fn after(&self, repeat: Repeat) -> Option<usize> {
        let next = self.at? + 1;
        if next < self.items.len() {
            Some(next)
        } else {
            (repeat == Repeat::All && !self.items.is_empty()).then_some(0)
        }
    }

    /// Which one came before it.
    pub fn before(&self) -> Option<usize> {
        self.at?.checked_sub(1)
    }

    pub fn remove(&mut self, i: usize) {
        if i >= self.items.len() {
            return;
        }
        self.items.remove(i);
        self.at = match self.at {
            Some(at) if at == i => None,
            Some(at) if at > i => Some(at - 1),
            at => at,
        };
    }

    /// Moves one up (`-1`) or down (`1`).
    pub fn shift(&mut self, i: usize, by: isize) {
        let Some(to) = i.checked_add_signed(by).filter(|t| *t < self.items.len()) else {
            return;
        };
        if i >= self.items.len() {
            return;
        }
        self.items.swap(i, to);
        self.at = match self.at {
            Some(at) if at == i => Some(to),
            Some(at) if at == to => Some(i),
            at => at,
        };
    }

    pub fn clear(&mut self) {
        *self = Queue::default();
    }

    /// Another order for what is still to come. What plays, and what was before it, stay where they are.
    pub fn mix(&mut self, seed: u64) {
        let from = self.at.map_or(0, |at| at + 1);
        let mut state = seed | 1;
        for i in (from + 1..self.items.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = from + (state % (i - from + 1) as u64) as usize;
            self.items.swap(i, j);
        }
    }

    /// What a file can hold and the queue can't: too many, or a place past the end.
    pub(crate) fn tidy(&mut self) {
        self.items.truncate(MOST);
        self.at = self.at.filter(|at| *at < self.items.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(n: usize) -> Queue {
        let mut q = Queue::default();
        q.add((0..n).map(|i| format!("/{i}.mkv")));
        q
    }

    #[test]
    fn it_goes_on_and_back_and_round() {
        let mut q = queue(3);
        assert_eq!(q.after(Repeat::All), None, "nothing of it plays");
        assert_eq!(q.go_to(1).as_deref(), Some("/1.mkv"));
        assert_eq!((q.before(), q.after(Repeat::Off)), (Some(0), Some(2)));
        q.go_to(2);
        assert_eq!(q.after(Repeat::Off), None);
        assert_eq!(q.after(Repeat::All), Some(0));
        q.opened("/2.mkv");
        assert_eq!(q.at, Some(2));
        q.opened("/elsewhere.mkv");
        assert_eq!(q.at, None, "something else plays, and the queue is kept");
        assert_eq!(q.items.len(), 3);
    }

    #[test]
    fn taking_out_and_moving_keep_what_plays() {
        let mut q = queue(4);
        q.go_to(2);
        q.remove(0);
        assert_eq!(q.current(), Some("/2.mkv"));
        q.shift(1, 1);
        assert_eq!((q.current(), q.at), (Some("/2.mkv"), Some(2)));
        q.shift(2, 1);
        assert_eq!(q.at, Some(2), "nothing is under the last");
        q.shift(0, -1);
        assert_eq!(q.items[0], "/1.mkv");
        q.remove(2);
        assert_eq!(q.at, None);
        q.remove(9);
        assert_eq!(q.items.len(), 2);
        q.clear();
        assert_eq!(q, Queue::default());
    }

    #[test]
    fn mixing_moves_only_what_is_to_come() {
        let mut q = queue(20);
        q.go_to(4);
        let before = q.items.clone();
        q.mix(12345);
        assert_eq!(q.items[..5], before[..5]);
        assert_ne!(q.items, before);
        let (mut a, mut b) = (q.items.clone(), before);
        a.sort();
        b.sort();
        assert_eq!(a, b, "all of them are still there");
    }
}
