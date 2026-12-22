// SPDX-License-Identifier: GPL-3.0-or-later
//! What a person can do to the visualizer: the list of effects by name, next and previous,
//! random order (R), favourite (S), strength + and -, and calm mode. No drawing in here.
//! The controls are shown only for audio; see [`Controls::visible_for`].

use crate::effects::{Cycle, EffectInfo, Settings, eligible};

/// The keys the visualizer answers to when it is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKey {
    Next,
    Previous,
    /// R: turns random order on and off.
    Random,
    /// S: marks or unmarks the effect on screen as a favourite.
    Favourite,
    /// +: reacts more strongly.
    StrengthUp,
    /// -: reacts less.
    StrengthDown,
}

impl ControlKey {
    /// From a key's name as the window system gives it ("ArrowLeft", "n", "+", "="...). Letters
    /// match either case.
    pub fn from_name(name: &str) -> Option<ControlKey> {
        match name {
            "Left" | "ArrowLeft" | "p" | "P" => Some(ControlKey::Previous),
            "Right" | "ArrowRight" | "n" | "N" => Some(ControlKey::Next),
            "r" | "R" => Some(ControlKey::Random),
            "s" | "S" => Some(ControlKey::Favourite),
            "+" | "=" | "Plus" | "Equal" => Some(ControlKey::StrengthUp),
            "-" | "Minus" | "\u{2212}" => Some(ControlKey::StrengthDown),
            _ => None,
        }
    }
}

/// The settings, the list and the order, together.
#[derive(Debug, Clone)]
pub struct Controls {
    pub settings: Settings,
    infos: Vec<EffectInfo>,
    cycle: Cycle,
    system_less_motion: bool,
    weak: bool,
}

impl Controls {
    pub fn new(infos: Vec<EffectInfo>, settings: Settings, seed: u64) -> Self {
        let mut c = Controls {
            settings: settings.normalize(),
            infos,
            cycle: Cycle::new(seed),
            system_less_motion: false,
            weak: false,
        };
        c.start();
        c
    }

    /// The effect to begin with: the one last chosen, when it stays on one, else the next in order.
    fn start(&mut self) {
        let ids = self.available();
        let saved = self.settings.effect.clone();
        if self.settings.cycle_sec == 0 && ids.contains(&saved) {
            self.cycle.select(&saved);
        } else {
            let random = self.settings.random;
            self.cycle.next(&ids, random);
        }
        self.settings.effect = self.cycle.current.clone();
    }

    /// Every effect, with its name, in order.
    pub fn list(&self) -> &[EffectInfo] {
        &self.infos
    }

    /// The ids that may run now: calm, favourites and a weak machine narrow them.
    pub fn available(&self) -> Vec<String> {
        eligible(&self.infos, &self.settings, self.is_calm(), self.weak)
    }

    pub fn current(&self) -> &str {
        &self.cycle.current
    }

    pub fn current_info(&self) -> Option<&EffectInfo> {
        self.infos.iter().find(|e| e.id == self.cycle.current)
    }

    pub fn current_name(&self) -> &str {
        self.current_info().map_or("", |e| e.name.as_str())
    }

    pub fn is_favourite(&self) -> bool {
        self.settings.favourites.contains(&self.cycle.current)
    }

    pub fn set_system_less_motion(&mut self, on: bool) {
        self.system_less_motion = on;
    }

    /// A machine that cannot afford the costliest effects.
    pub fn set_weak(&mut self, weak: bool) {
        self.weak = weak;
    }

    pub fn is_calm(&self) -> bool {
        self.settings.is_calm(self.system_less_motion)
    }

    /// -1 follows the system, 0 off, 1 on. In calm mode, an effect that is not gentle gives way.
    pub fn set_calm(&mut self, mode: i32) {
        self.settings.calm = mode.clamp(-1, 1);
        self.keep_to_what_may_run();
    }

    fn keep_to_what_may_run(&mut self) {
        let ids = self.available();
        if !ids.contains(&self.cycle.current) {
            let random = self.settings.random;
            self.cycle.next(&ids, random);
            self.settings.effect = self.cycle.current.clone();
        }
    }

    pub fn next(&mut self) -> &str {
        let ids = self.available();
        let random = self.settings.random;
        self.cycle.next(&ids, random);
        self.settings.effect = self.cycle.current.clone();
        &self.cycle.current
    }

    pub fn previous(&mut self) -> &str {
        let ids = self.available();
        let random = self.settings.random;
        self.cycle.previous(&ids, random);
        self.settings.effect = self.cycle.current.clone();
        &self.cycle.current
    }

    /// Chooses an effect by id. False if there is no such effect.
    pub fn select(&mut self, id: &str) -> bool {
        if !self.infos.iter().any(|e| e.id == id) {
            return false;
        }
        self.cycle.select(id);
        self.settings.effect = id.to_string();
        true
    }

    pub fn toggle_random(&mut self) -> bool {
        self.settings.random = !self.settings.random;
        self.settings.random
    }

    /// Marks or unmarks the effect on screen. Returns whether it is a favourite now.
    pub fn toggle_favourite(&mut self) -> bool {
        let id = self.cycle.current.clone();
        if let Some(at) = self.settings.favourites.iter().position(|f| *f == id) {
            self.settings.favourites.remove(at);
            false
        } else {
            if self.settings.favourites.len() < 64 {
                self.settings.favourites.push(id);
            }
            true
        }
    }

    pub fn strength_up(&mut self) -> f64 {
        self.settings.intensity =
            ((self.settings.intensity + 0.1).min(1.5) * 100.0).round() / 100.0;
        self.settings.intensity
    }

    pub fn strength_down(&mut self) -> f64 {
        self.settings.intensity =
            ((self.settings.intensity - 0.1).max(0.3) * 100.0).round() / 100.0;
        self.settings.intensity
    }

    /// Does what the key says. False if it was not one of the visualizer's keys.
    pub fn handle_key(&mut self, key: ControlKey) -> bool {
        match key {
            ControlKey::Next => {
                self.next();
            }
            ControlKey::Previous => {
                self.previous();
            }
            ControlKey::Random => {
                self.toggle_random();
            }
            ControlKey::Favourite => {
                self.toggle_favourite();
            }
            ControlKey::StrengthUp => {
                self.strength_up();
            }
            ControlKey::StrengthDown => {
                self.strength_down();
            }
        }
        true
    }

    /// The controls belong to the music screen: they show for audio, and never for a video.
    pub fn visible_for(is_audio_only: bool) -> bool {
        is_audio_only
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::builtin_infos;

    fn controls() -> Controls {
        Controls::new(builtin_infos(), Settings::default(), 3)
    }

    #[test]
    fn next_and_previous_walk_the_list_and_back() {
        let mut c = controls();
        c.settings.random = false;
        let first = c.current().to_string();
        let second = c.next().to_string();
        assert_ne!(first, second);
        assert_eq!(c.previous(), first);
        assert!(c.select(&second));
        assert_eq!(c.settings.effect, second);
        assert!(!c.select("no-such-effect"));
    }

    #[test]
    fn random_favourite_and_strength_keys() {
        let mut c = controls();
        assert!(c.settings.random);
        assert!(c.handle_key(ControlKey::Random));
        assert!(!c.settings.random);
        assert!(!c.is_favourite());
        c.handle_key(ControlKey::Favourite);
        assert!(c.is_favourite());
        c.handle_key(ControlKey::Favourite);
        assert!(!c.is_favourite());
        for _ in 0..20 {
            c.handle_key(ControlKey::StrengthUp);
        }
        assert_eq!(c.settings.intensity, 1.5);
        for _ in 0..30 {
            c.handle_key(ControlKey::StrengthDown);
        }
        assert_eq!(c.settings.intensity, 0.3);
    }

    #[test]
    fn calm_mode_keeps_only_the_gentle_effects() {
        let mut c = controls();
        c.set_calm(1);
        assert!(c.is_calm());
        let infos = c.list().to_vec();
        for _ in 0..40 {
            c.next();
            assert!(infos.iter().find(|e| e.id == c.current()).unwrap().gentle);
        }
        // Following the system.
        c.set_calm(-1);
        assert!(!c.is_calm());
        c.set_system_less_motion(true);
        assert!(c.is_calm());
    }

    #[test]
    fn turning_calm_on_moves_off_a_lively_effect() {
        let mut c = controls();
        let lively = c.list().iter().find(|e| !e.gentle).unwrap().id.clone();
        c.select(&lively);
        c.set_calm(1);
        assert_ne!(c.current(), lively);
    }

    #[test]
    fn it_starts_on_the_effect_last_chosen() {
        let id = builtin_infos()[3].id.clone();
        let c = Controls::new(
            builtin_infos(),
            Settings {
                effect: id.clone(),
                ..Default::default()
            },
            1,
        );
        assert_eq!(c.current(), id);
    }

    #[test]
    fn keys_by_name() {
        assert_eq!(
            ControlKey::from_name("ArrowLeft"),
            Some(ControlKey::Previous)
        );
        assert_eq!(ControlKey::from_name("N"), Some(ControlKey::Next));
        assert_eq!(ControlKey::from_name("="), Some(ControlKey::StrengthUp));
        assert_eq!(ControlKey::from_name("x"), None);
    }

    #[test]
    fn controls_are_for_audio_only() {
        assert!(Controls::visible_for(true));
        assert!(!Controls::visible_for(false));
    }
}
