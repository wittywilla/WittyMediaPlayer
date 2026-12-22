# Translating WittyMediaPlayer

You need no programming for this: a language is one file of texts, which any translation tool for `.po` files opens
(Poedit, Lokalize, Gtranslator, Weblate and others).

## Add a language

1. Copy [`crates/wmp-core/words/player.pot`](../crates/wmp-core/words/player.pot) and call the copy by the language's tag:
   `da.po`, `ja.po`, `pt-BR.po`. Most tools do this for you with "New from POT file".
2. Translate **The name of this language, in the language itself** first, such as `Dansk`. The list of languages shows it.
3. Translate the rest, in any order. You can stop anywhere: see [What isn't translated yet](#what-isnt-translated-yet).

Words in curly brackets, such as `{name}` in `Playing {name}`, are filled in by the player. Keep them as they are and put
them where your language wants them. A translation that lost or renamed one is left out, and the English is shown.

## See it in the player

Put your file in a folder called `words` beside the player's settings, and start the player again:

| System | Folder |
| --- | --- |
| Windows | `%APPDATA%\WittyMediaPlayer\words` |
| Linux and macOS | `~/.config/WittyMediaPlayer/words` |

Your file is used before the player's own of the same language, so you can also try a correction this way. The player reads
it when it starts. A file over 4 MB isn't read.

## Send it

Add the file to `crates/wmp-core/words/` in a pull request, or attach it to an issue. Nothing else has to change: every
`.po` file in that folder is in the next version, and the Windows uninstaller takes its own texts from the same file.

## How the player chooses

The player speaks the system's language when it has it. Settings, Look, Language chooses another. When there is no file for
exactly that language, one of the same family is used: `pt-PT` gets `pt-BR`. When there is none at all, the player is in
English. Languages read from the right, such as Arabic and Hebrew, turn the whole window.

## What isn't translated yet

A text with no translation, or one marked as needing work ("fuzzy"), is shown in English. Nothing is ever blank, and a
half-finished file is worth having.

Texts change with new versions. "Update from POT file" in your tool, with the new `player.pot`, keeps what still fits and
marks what changed.

What discs and files say themselves (titles, names of tracks) is never translated. When a disc can't be read, the reason
comes from the disc's library in English; in your language the player says the same thing in its own, more general words.
