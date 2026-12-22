//! What kept something from playing, in plain words, each with what to do next. The window shows one of these as a page.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The file or folder isn't where it was.
    Gone,
    /// It is there, and may not be read.
    NotAllowed,
    /// It isn't video or sound this player reads.
    Unsupported,
    Protected,
    /// The drive is empty.
    NoDisc,
    /// The disc was taken out while it played.
    TakenOut,
    /// The disc is damaged, dirty, or of a kind the drive can't read.
    Unreadable,
    /// A disc of files with nothing to play.
    NotVideo,
    /// A folder with nothing to play.
    EmptyFolder,
    NoSound,
    Other,
}

use Trouble::*;

impl Trouble {
    pub const ALL: &[Trouble] = &[
        Gone,
        NotAllowed,
        Unsupported,
        Protected,
        NoDisc,
        TakenOut,
        Unreadable,
        NotVideo,
        EmptyFolder,
        NoSound,
        Other,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Gone => "gone",
            NotAllowed => "not-allowed",
            Unsupported => "unsupported",
            Protected => "protected",
            NoDisc => "no-disc",
            TakenOut => "taken-out",
            Unreadable => "unreadable",
            NotVideo => "not-video",
            EmptyFolder => "empty-folder",
            NoSound => "no-sound",
            Other => "other",
        }
    }

    pub fn of(id: &str) -> Trouble {
        *Trouble::ALL.iter().find(|t| t.id() == id).unwrap_or(&Other)
    }

    /// What the engine's refusal of a disc is, by its code.
    pub fn of_refusal(code: &str) -> Trouble {
        match code {
            "protected" => Protected,
            "no-media" => NoDisc,
            "not-video" => NotVideo,
            "unreadable" => Unreadable,
            _ => Other,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Gone => "This isn't there any more",
            NotAllowed => "The player isn't allowed to read this",
            Unsupported => "The player can't read this kind of file",
            Protected => "This disc is copy-protected",
            NoDisc => "There is no disc in the drive",
            TakenOut => "The disc was taken out of the drive",
            Unreadable => "This disc can't be read",
            NotVideo => "There is nothing to play on this disc",
            EmptyFolder => "There is nothing to play in this folder",
            NoSound => "No sound device was found",
            Other => "This couldn't be opened",
        }
    }

    /// What it means.
    pub fn what(self) -> &'static str {
        match self {
            Gone => {
                "It was moved, renamed or deleted, or the disk it is on isn't connected to this computer."
            }
            NotAllowed => {
                "The file is there, but this computer keeps it from you or from the player."
            }
            Unsupported => {
                "It isn't video or sound the player knows, only a part of it was copied, or a shop or service has locked it."
            }
            Protected => {
                "WittyMediaPlayer doesn't play or copy protected discs, and it never unlocks one."
            }
            NoDisc => "The drive is empty, or it hasn't finished looking at its disc.",
            TakenOut => "What played has stopped. Nothing is wrong with the disc.",
            Unreadable => {
                "It may be dirty, scratched or damaged, or a kind of disc this drive doesn't read."
            }
            NotVideo => "It holds files, and isn't a DVD, a Blu-ray or an audio CD.",
            EmptyFolder => {
                "This folder isn't a DVD or Blu-ray, and there is no video or audio in it."
            }
            NoSound => "Everything plays, but nothing will be heard until there is one.",
            Other => "Something went wrong on the way.",
        }
    }

    /// What to do next, the likeliest first.
    pub fn steps(self) -> &'static [&'static str] {
        match self {
            Gone => &[
                "Connect the disk or the network folder it is on, then try again.",
                "If it was moved, open it from its new place.",
            ],
            NotAllowed => &[
                "Copy it to a folder of your own and open the copy.",
                "Or let yourself read it, in the file's own settings on this computer.",
            ],
            Unsupported => &[
                "Copy it again if it came from elsewhere, and check that both are the same size.",
                "See which files the player opens: Settings, File types.",
                "Play something from a shop or a service in its own program.",
            ],
            Protected => &[
                "Play it in a disc player made for protected discs.",
                "Discs you made yourself, and others without protection, play here.",
            ],
            NoDisc => &[
                "Put the disc in with its printed side up, and close the drive.",
                "Wait until the drive's light stays off. That can take up to a minute.",
                "Then try again.",
            ],
            TakenOut => &["Put it back, wait a moment, and try again."],
            Unreadable => &[
                "Wipe it with a soft cloth, from the middle straight to the edge.",
                "Put it back and try again, or try it in another drive.",
            ],
            NotVideo => &["If its folders hold video or music, choose Open a folder and pick one."],
            EmptyFolder => &[
                "Open the folder inside it that has the files.",
                "See which files the player opens: Settings, File types.",
            ],
            NoSound => &[
                "Connect speakers or headphones, or turn on the screen or speaker that has them.",
                "Choose an output in this computer's own sound settings.",
                "Then let the player look again.",
            ],
            Other => &[
                "Try once more.",
                "See whether another file or disc opens: then it is this one.",
            ],
        }
    }

    /// Trying again can help.
    pub fn again(self) -> bool {
        !matches!(self, Protected | NotVideo | EmptyFolder | Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_trouble_has_its_words_and_a_next_step() {
        let mut titles = std::collections::HashSet::new();
        for t in Trouble::ALL {
            assert_eq!(Trouble::of(t.id()), *t);
            assert!(titles.insert(t.title()), "two are called {}", t.title());
            assert!(!t.what().is_empty() && !t.steps().is_empty());
        }
        assert_eq!(Trouble::of("anything"), Trouble::Other);
        assert_eq!(Trouble::of_refusal("no-media"), Trouble::NoDisc);
        assert_eq!(Trouble::of_refusal(""), Trouble::Other);
    }
}
