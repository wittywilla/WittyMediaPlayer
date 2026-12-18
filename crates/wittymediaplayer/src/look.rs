//! The window's look: the chosen theme (one of the built-in fifteen, or one the viewer imported) in the three forms
//! the window draws with, and the Flat finish.
//!
//! The theme's server `theme.json` becomes the page theme (`witty_screens::scene::Theme`) the SDUI pages are drawn
//! with, and `witty_page::app_theme` of it is what the window's own screens (menus, control bar, messages) use, so
//! every screen wears the same colours. The Flat finish turns gloss, glass and bevel off in what the window draws
//! itself; the pages carry none.

use witty_scene::Theme as SceneTheme;
use witty_screens::scene::Theme as PageTheme;
use wmp_core::theme::{Finish, Theme, Themes, builtin_json};

pub struct Look {
    themes: Themes,
    /// What the theme file says.
    pub theme: Theme,
    /// The pages' colours, corners and weights.
    pub page: PageTheme,
    /// The window's own screens' colours.
    pub scene: SceneTheme,
    pub flat: bool,
}

/// The theme file of an id: a built-in one, or the viewer's imported folder's.
fn json_of(themes: &Themes, id: &str) -> Option<String> {
    if let Some(text) = builtin_json(id) {
        return Some(text.to_string());
    }
    std::fs::read_to_string(themes.import_dir().join(id).join("theme.json")).ok()
}

impl Look {
    /// The look of a theme. An id that isn't there is the house look.
    pub fn load(themes: Themes, requested: &str, flat: bool) -> Look {
        let theme = themes.load(requested);
        let page = json_of(&themes, &theme.id)
            .and_then(|text| PageTheme::from_json(&text).ok())
            .or_else(|| builtin_json("default").and_then(|text| PageTheme::from_json(text).ok()))
            .unwrap_or_else(PageTheme::sample);
        let scene = witty_page::app_theme(&page);
        Look {
            themes,
            theme,
            page,
            scene,
            flat,
        }
    }

    pub fn themes(&self) -> &Themes {
        &self.themes
    }

    /// The finish the window draws its own controls with: nothing when the viewer chose Flat.
    pub fn finish(&self) -> Finish {
        self.theme.finish_for(self.flat)
    }

    /// Switches to another theme, keeping the finish choice.
    pub fn choose(&mut self, id: &str) {
        *self = Look::load(self.themes.clone(), id, self.flat);
    }

    /// The CD screen's classic look: its own colours over the midnight theme, whatever theme the app wears.
    pub fn classic(&self) -> Look {
        let mut look = Look::load(self.themes.clone(), wmp_core::cd::CLASSIC_THEME, self.flat);
        let tokens = wmp_core::cd::CLASSIC_COLOURS
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        look.page = look.page.with(&tokens);
        look.scene = witty_page::app_theme(&look.page);
        look
    }

    pub fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(id: &str, flat: bool) -> Look {
        Look::load(
            Themes::new(std::env::temp_dir().join("wmp-no-such-themes")),
            id,
            flat,
        )
    }

    #[test]
    fn every_built_in_theme_gives_pages_colours_and_the_window_its_own() {
        for id in Themes::ids() {
            let look = look(id, false);
            assert_eq!(look.theme.id, *id);
            assert_ne!(look.scene.background.0[3], 0, "{id} has a background");
            assert_ne!(
                look.scene.text, look.scene.background,
                "{id}: text is readable"
            );
        }
    }

    #[test]
    fn flat_turns_the_finish_off_for_the_window() {
        let glossy = Themes::ids()
            .iter()
            .map(|id| look(id, false))
            .find(|l| l.theme.finish.any());
        let glossy = glossy.expect("some built-in theme has a finish");
        assert!(glossy.finish().any());
        let mut flat = look(&glossy.theme.id, true);
        assert!(!flat.finish().any());
        flat.set_flat(false);
        assert!(flat.finish().any());
    }

    #[test]
    fn a_theme_that_isnt_there_is_the_house_look() {
        assert_eq!(look("nothing-like-it", false).theme.id, "default");
    }

    // Was: src/cdpage.cpp:applyLook (the classic look keeps its colours whatever the theme)
    #[test]
    fn the_cd_screens_classic_look_is_its_own() {
        for id in ["light", "default"] {
            let classic = look(id, false).classic();
            assert_eq!(
                classic.scene.accent,
                witty_scene::Rgba([0x2f, 0xd6, 0xc0, 255]),
                "{id}"
            );
            assert_eq!(
                classic.page.colour("bg"),
                witty_screens::scene::Colour::parse("#0c132c").unwrap(),
                "{id}"
            );
            assert_ne!(classic.scene.text, classic.scene.background);
        }
        assert!(
            look("default", true).classic().flat,
            "the finish choice stays"
        );
    }
}
