//! What kept something from playing, in plain words, each with what to do next. The window shows one of these as a page.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The file or folder isn't where it was.
    Gone,
    /// It is there, and may not be read.
    NotAllowed,
    /// It isn't video or sound this player reads.
    Unsupported,
    /// It is video whose colours the player would show wrong.
    Colours,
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

use crate::later;
use crate::words::tr;
use Trouble::*;

impl Trouble {
    pub const ALL: &[Trouble] = &[
        Gone,
        NotAllowed,
        Unsupported,
        Colours,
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
            Colours => "colours",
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
            Gone => tr("This isn't there any more"),
            NotAllowed => tr("The player isn't allowed to read this"),
            Unsupported => tr("The player can't read this kind of file"),
            Colours => tr("The player can't show this one's colours yet"),
            Protected => tr("This disc is copy-protected"),
            NoDisc => tr("There is no disc in the drive"),
            TakenOut => tr("The disc was taken out of the drive"),
            Unreadable => tr("This disc can't be read"),
            NotVideo => tr("There is nothing to play on this disc"),
            EmptyFolder => tr("There is nothing to play in this folder"),
            NoSound => tr("No sound device was found"),
            Other => tr("This couldn't be opened"),
        }
    }

    /// What it means.
    pub fn what(self) -> &'static str {
        match self {
            Gone => tr(
                "It was moved, renamed or deleted, or the disk it is on isn't connected to this computer.",
            ),
            NotAllowed => {
                tr("The file is there, but this computer keeps it from you or from the player.")
            }
            Unsupported => tr(
                "It isn't video or sound the player knows, only a part of it was copied, or a shop or service has locked it.",
            ),
            Colours => tr(
                "It is video in a kind of high dynamic range that would look wrong here, so it isn't played. Nothing is wrong with the file.",
            ),
            Protected => tr(
                "WittyMediaPlayer doesn't play or copy protected discs, and it never unlocks one.",
            ),
            NoDisc => tr("The drive is empty, or it hasn't finished looking at its disc."),
            TakenOut => tr("What played has stopped. Nothing is wrong with the disc."),
            Unreadable => tr(
                "It may be dirty, scratched or damaged, or a kind of disc this drive doesn't read.",
            ),
            NotVideo => tr("It holds files, and isn't a DVD, a Blu-ray or an audio CD."),
            EmptyFolder => {
                tr("This folder isn't a DVD or Blu-ray, and there is no video or audio in it.")
            }
            NoSound => tr("Everything plays, but nothing will be heard until there is one."),
            Other => tr("Something went wrong on the way."),
        }
    }

    /// What to do next, the likeliest first.
    pub fn steps(self) -> &'static [&'static str] {
        match self {
            Gone => &[
                later!("Connect the disk or the network folder it is on, then try again."),
                later!("If it was moved, open it from its new place."),
            ],
            NotAllowed => &[
                later!("Copy it to a folder of your own and open the copy."),
                later!("Or let yourself read it, in the file's own settings on this computer."),
            ],
            Unsupported => &[
                later!(
                    "Copy it again if it came from elsewhere, and check that both are the same size."
                ),
                later!("See which files the player opens: Settings, Which files open."),
                later!("Play something from a shop or a service in its own program."),
            ],
            Colours => &[
                later!("If you have the same film in another version, open that one."),
                later!("Look for a newer player: Settings, Updates."),
            ],
            Protected => &[
                later!("Play it in a disc player made for protected discs."),
                later!("Discs you made yourself, and others without protection, play here."),
            ],
            NoDisc => &[
                later!("Put the disc in with its printed side up, and close the drive."),
                later!("Wait until the drive's light stays off. That can take up to a minute."),
                later!("Then try again."),
            ],
            TakenOut => &[later!("Put it back, wait a moment, and try again.")],
            Unreadable => &[
                later!("Wipe it with a soft cloth, from the middle straight to the edge."),
                later!("Put it back and try again, or try it in another drive."),
            ],
            NotVideo => &[later!(
                "If its folders hold video or music, choose Open a folder and pick one."
            )],
            EmptyFolder => &[
                later!("Open the folder inside it that has the files."),
                later!("See which files the player opens: Settings, Which files open."),
            ],
            NoSound => &[
                later!(
                    "Connect speakers or headphones, or turn on the screen or speaker that has them."
                ),
                later!("Choose an output in this computer's own sound settings."),
                later!("Then let the player look again."),
            ],
            Other => &[
                later!("Try once more."),
                later!("See whether another file or disc opens: then it is this one."),
            ],
        }
    }

    /// Trying again can help.
    pub fn again(self) -> bool {
        !matches!(
            self,
            Protected | NotVideo | EmptyFolder | Unsupported | Colours
        )
    }
}

/// What the decoder says of a file whose colours it would show wrong.
const WRONG_COLOURS: &str =
    later!("The colours of this file can't be shown correctly yet, so it isn't played.");

impl Trouble {
    /// What the decoder's refusal of a file is, when its words say.
    pub fn of_playing(words: &str) -> Option<Trouble> {
        (words == tr(WRONG_COLOURS)).then_some(Colours)
    }
}

/// What a disc library or the drive helper said, for the viewer. Their own words are English and say the most; in
/// another language it is ours for the code they gave with them.
pub fn said(code: &str, words: &str) -> String {
    let ours = match code {
        "protected" | "encrypted" => {
            later!("This disc is protected. The player only opens discs without protection.")
        }
        "no-media" | "noMedia" | "no-disc" => later!("There is no disc in the drive."),
        "no-drive" => later!("The drive isn't there any more."),
        "not-video" | "notVideo" => later!("This disc has no video the player can open."),
        "audio-cd" | "audioCD" => later!("This is an audio CD."),
        "not-audio" => later!("This disc isn't an audio CD."),
        "no-raw-access" => {
            later!("The player isn't allowed to read this drive. Another program may be using it.")
        }
        "unreadable" | "no-read" => {
            later!("The disc can't be read there. It may be dirty, scratched or damaged.")
        }
        "missing" | "nothing-to-do" => {
            later!("The disc doesn't have that, or doesn't allow it now.")
        }
        "busy" => later!("The drive is busy. Try again in a moment."),
        "timeout" => later!("The drive took too long to answer."),
        "bad-page" | "bad-request" | "not-open" | "too-big" | "unsupported" => {
            later!("The disc can't do that.")
        }
        _ => return crate::words::tr_any(words),
    };
    crate::words::tr_or(words, Some(ours))
}

/// What the library for disc images noticed about one, in the same way.
pub fn warned(code: &str, words: &str) -> String {
    let ours = match code {
        "truncated" => later!("This image is shorter than it should be, so a track ends early."),
        "bad-tracks" => later!("Some of this image's tracks made no sense and were left out."),
        "nrg-chain" => {
            later!("This image's list of contents is damaged, so something may be missing.")
        }
        "cdtext-charset" => {
            later!("This disc's own names are written in a way the player can't show yet.")
        }
        _ => return crate::words::tr_any(words),
    };
    crate::words::tr_or(words, Some(ours))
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
        assert_eq!(Trouble::of_playing(WRONG_COLOURS), Some(Trouble::Colours));
        assert_eq!(Trouble::of_playing("Something else"), None);
    }

    #[test]
    fn a_library_keeps_its_own_words_where_nothing_is_translated() {
        assert_eq!(said("missing", "No such title."), "No such title.");
        assert_eq!(said("something new", "Odd."), "Odd.");
        assert_eq!(
            warned("truncated", "Track 3 ends early."),
            "Track 3 ends early."
        );
    }
}
