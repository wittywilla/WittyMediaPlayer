//! The visualizer in the window: WittyVisualizer's effects on the graphics card the window draws with, or the simple
//! styles on the processor where there is none. What the viewer chose (the effect, favourites, strength, calm mode) is
//! kept in the settings under `visualizer`, beside the notice about flashing light.

use std::sync::Arc;
use std::time::Instant;
use wmp_core::say;
use wmp_core::words::{tr, tr_any};

use serde_json::{Value, json};
use witty_paint::{Handles, View, Views};
use witty_scene::Paint;
use wmp_core::keys::VisualizerKey;
use wmp_visual::cpu::Style;
use wmp_visual::{ControlKey, FnSource, Settings as Chosen, Visualizer};

use crate::app::Player;

/// The simple styles' names, for the translators; the effects' own are read from their files.
#[cfg(test)]
const STYLES: [&str; 4] = [
    wmp_core::later!("Bars"),
    wmp_core::later!("Scope"),
    wmp_core::later!("Rings"),
    wmp_core::later!("Plasma"),
];

/// The slot the effects' texture goes in.
pub const SLOT: &str = "visuals";
const KEPT: &str = "visualizer";

/// The CD screen's `visual` setting for the effects; under it are the simple styles.
fn effects() -> i32 {
    Style::ALL.len() as i32
}

impl Player {
    /// The window has a graphics card that draws the effects.
    fn card(&self) -> bool {
        self.gpu.is_some() && !self.viz_card_failed
    }

    fn viz_wants_card(&self) -> bool {
        self.card() && (self.cd.is_none() || self.settings.cd.visual >= effects())
    }

    /// The picture is a texture: it goes in the scene's slot, and not where the film's frames do.
    pub(crate) fn viz_on_card(&self) -> bool {
        self.viz.as_ref().is_some_and(Visualizer::uses_gpu)
    }

    /// What shows the picture now. The slot is always in the scene: the window says which card it has when it fills it.
    pub(crate) fn viz_paints(&self) -> Vec<Paint> {
        let slot = Paint::View { slot: SLOT.into() };
        if self.viz_on_card() {
            vec![slot]
        } else {
            vec![Paint::Video, slot]
        }
    }

    fn viz_chosen(&self, card: bool) -> Chosen {
        let kept = self.settings.extra.get(KEPT);
        let mut chosen = kept.map_or_else(Chosen::default, |v| Chosen::from_json(&v.to_string()));
        if !card {
            // The simple styles are few: they come in order, from the one last chosen.
            chosen.random = false;
            chosen.effect = if self.cd.is_some() {
                usize::try_from(self.settings.cd.visual)
                    .ok()
                    .and_then(|i| Style::ALL.get(i))
                    .map(|s| s.id().to_string())
            } else {
                kept.and_then(|v| v["style"].as_str()).map(str::to_string)
            }
            .unwrap_or_default();
        }
        chosen
    }

    /// Keeps what the viewer chose for the next time.
    fn viz_keep(&mut self) {
        let Some(viz) = &self.viz else { return };
        let Ok(Value::Object(mut now)) = serde_json::to_value(viz.settings()) else {
            return;
        };
        now.remove("notice");
        if !viz.uses_gpu() {
            now.remove("random");
            if let Some(style) = now.remove("effect") {
                now.insert("style".into(), style);
            }
        }
        self.viz_keep_these(now);
    }

    fn viz_keep_these(&mut self, these: serde_json::Map<String, Value>) {
        let kept = self
            .settings
            .extra
            .entry(KEPT.into())
            .or_insert_with(|| json!({}));
        if !kept.is_object() {
            *kept = json!({});
        }
        if let Some(kept) = kept.as_object_mut() {
            kept.extend(these);
        }
        self.save();
    }

    fn less_motion(&self) -> bool {
        self.comfort().reduce_motion
    }

    fn viz_make(&mut self) -> Visualizer {
        let card = self.viz_wants_card();
        let made = self.gpu.as_ref().filter(|_| card).and_then(|gpu| {
            Visualizer::new(gpu.device.clone(), gpu.queue.clone())
                .map_err(|why| log::warn!("the effects can't use this graphics card: {why}"))
                .ok()
        });
        self.viz_card_failed |= card && made.is_none();
        let chosen = self.viz_chosen(made.is_some());
        let mut viz = made
            .unwrap_or_else(Visualizer::software)
            .with_settings(chosen);
        let audio = self.pb.audio_output().clone();
        let (tap, on) = (audio.tap_shared(), audio.tap_shared());
        viz.set_source(Arc::new(FnSource {
            read: move |out: &mut [i16], frames: usize| tap.read(out, frames),
            enable: move |yes: bool| on.set_enabled(yes),
            rate: audio.sample_rate(),
        }));
        viz.controls_mut()
            .set_system_less_motion(self.less_motion());
        viz.settings_changed();
        viz
    }

    /// Moves between the card and the processor when what is wanted changed. Whether it did.
    fn viz_fit(&mut self) -> bool {
        let Some(viz) = &mut self.viz else {
            return false;
        };
        if viz.uses_gpu() == (self.gpu.is_some() && !self.viz_card_failed)
            && (self.cd.is_none() || viz.uses_gpu() == (self.settings.cd.visual >= effects()))
        {
            return false;
        }
        let (was_card, running) = (viz.uses_gpu(), viz.is_running());
        viz.set_running(false);
        let mut new = self.viz_make();
        new.set_running(running);
        let changed = new.uses_gpu() != was_card;
        self.viz = Some(new);
        changed
    }

    /// Makes the visualizer when there is none, and sets it going. On the CD screen it starts on the style chosen
    /// there.
    pub(crate) fn viz_run(&mut self) {
        // Whether it shows a file or a CD may have changed since it last ran.
        if self.viz.as_ref().is_none_or(|v| !v.is_running()) {
            self.viz = Some(self.viz_make());
        }
        if let Some(viz) = self.viz.as_mut().filter(|v| !v.is_running()) {
            viz.set_running(true);
            self.viz_due = Some(Instant::now());
        }
    }

    /// The window is as big as this now, in pixels, and the viewer may have changed how much may move.
    pub(crate) fn viz_sized(&mut self, width: f32, height: f32) {
        let less = self.less_motion();
        let Some(viz) = &mut self.viz else { return };
        viz.set_size(width.max(2.0) as u32, height.max(2.0) as u32);
        let calm = viz.controls().is_calm();
        viz.controls_mut().set_system_less_motion(less);
        if viz.controls().is_calm() != calm {
            viz.settings_changed();
        }
    }

    /// The window draws, with this card or none: what goes in the slot.
    pub(crate) fn viz_view(&mut self, gpu: Option<&Handles>, views: &mut Views) {
        if !self.viz_showing() {
            return;
        }
        if let Some(gpu) = gpu
            && self.gpu.as_ref().is_none_or(|g| g.device != gpu.device)
        {
            // The first card, or another after the window lost one: what was made on that is gone with it.
            self.gpu = Some(gpu.clone());
            self.viz_card_failed = false;
            if self.viz_on_card() {
                let new = self.viz_make();
                self.viz = Some(new);
                self.viz_run();
            }
        }
        if self.viz_fit() {
            self.viz_swapped = true;
            self.viz_due = Some(Instant::now());
        }
        if let Some(texture) = self.viz.as_ref().and_then(Visualizer::texture) {
            views.set(
                SLOT,
                View::Texture {
                    view: texture.create_view(&Default::default()),
                    width: texture.width(),
                    height: texture.height(),
                },
            );
        }
    }

    /// The next picture. Whether there is one to draw, and whether the scene has to be made again for it.
    pub(crate) fn viz_step(&mut self) -> (bool, bool) {
        let Some(viz) = &mut self.viz else {
            return (false, false);
        };
        let was_card = viz.uses_gpu();
        let drawn = viz.step();
        let mut changed = std::mem::take(&mut self.viz_swapped);
        if was_card && (drawn.is_err() || !viz.uses_gpu()) {
            // An effect this card can't draw: the simple styles do it from here.
            self.viz_card_failed = true;
            self.viz_fit();
            changed = true;
        }
        let drawn = drawn.unwrap_or_else(|why| {
            log::warn!("the visualizer stopped: {why}");
            false
        });
        self.viz_due = self
            .viz
            .as_ref()
            .and_then(Visualizer::next_frame_in)
            .map(|d| Instant::now() + d);
        (drawn, changed)
    }

    /// From the simple styles of the CD screen to the effects, when the card can draw them.
    pub(crate) fn cd_more_effects(&mut self) -> bool {
        let more = self.card() && self.cd.is_some() && self.settings.cd.visual < effects();
        if more {
            self.settings.cd.visual = effects();
            self.viz_fit();
            self.save();
        }
        more
    }

    /// The CD screen's visuals are off: the next time they start with the simple styles again.
    pub(crate) fn cd_simple_again(&mut self) {
        if self.settings.cd.visual >= effects() {
            self.settings.cd.visual = 0;
        }
    }

    pub(crate) fn visualizer_key(&mut self, key: VisualizerKey) {
        let at_last = Style::ALL.last().is_some_and(|last| {
            self.viz
                .as_ref()
                .is_some_and(|v| v.controls().current() == last.id())
        });
        // Next after the last simple style is the effects.
        let moved = key == VisualizerKey::NextEffect && at_last && self.cd_more_effects();
        let Some(viz) = &mut self.viz else { return };
        if !moved {
            viz.controls_mut().handle_key(match key {
                VisualizerKey::PreviousEffect => ControlKey::Previous,
                VisualizerKey::NextEffect => ControlKey::Next,
                VisualizerKey::Random => ControlKey::Random,
                VisualizerKey::Favourite => ControlKey::Favourite,
                VisualizerKey::Stronger => ControlKey::StrengthUp,
                VisualizerKey::Weaker => ControlKey::StrengthDown,
            });
            viz.settings_changed();
        }
        let name = tr_any(viz.controls().current_name());
        let words = match key {
            VisualizerKey::PreviousEffect | VisualizerKey::NextEffect => name,
            VisualizerKey::Random if viz.settings().random => tr("Effects in random order").into(),
            VisualizerKey::Random => tr("Effects in order").into(),
            VisualizerKey::Favourite if viz.controls().is_favourite() => {
                say!("{name} is a favourite", name)
            }
            VisualizerKey::Favourite => say!("{name} is no favourite now", name),
            VisualizerKey::Stronger | VisualizerKey::Weaker => {
                say!(
                    "Strength {intensity}%",
                    intensity = format_args!("{:.0}", viz.settings().intensity * 100.0)
                )
            }
        };
        if self.cd.is_some()
            && let Some(i) = Style::from_id(viz.controls().current())
                .and_then(|s| Style::ALL.iter().position(|a| *a == s))
        {
            // The CD screen keeps its style.
            self.settings.cd.visual = i as i32;
        }
        self.viz_keep();
        self.show_notice(&words);
    }

    /// Calm mode as it is now, for the Settings page: what was chosen, else what the system asks for.
    pub(crate) fn calm(&self) -> bool {
        self.viz_chosen(true).is_calm(self.less_motion())
    }

    pub(crate) fn set_calm(&mut self, on: bool) {
        self.viz_keep_these(
            [("calm".to_string(), json!(i32::from(on)))]
                .into_iter()
                .collect(),
        );
        if let Some(viz) = &mut self.viz {
            viz.controls_mut().set_calm(i32::from(on));
            viz.settings_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_simple_style_can_be_translated() {
        let names: Vec<_> = wmp_visual::cpu::Style::ALL
            .iter()
            .map(|s| s.name())
            .collect();
        assert_eq!(names, STYLES);
    }
}
