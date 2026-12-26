# Changelog

What changed in WittyMediaPlayer, newest first. What changed before it had a repository of its own is in the
[WittyMediaServer changelog](https://github.com/wittywilla/WittyMediaServer/blob/master/CHANGELOG.md).

## 0.10.0-alpha (not released)

- **The player can't start itself over and over.** It never takes itself for one of its helpers, and a helper that keeps ending, or Java asked for again and again, is started three times a minute at most.
- **NVIDIA graphics cards on Linux** decode films on the card (NVDEC, through the driver's own libraries), after VA-API; a computer without them, or a card that says no, plays in software as before.
- **Newer parts inside:** FFmpeg 9.1, Java 25 for Blu-ray menus (21 on Windows on Arm), and the newest zlib, LAME, Opus and Ogg.
- **Settings are one page with a search:** Playback, Picture, Sound, Subtitles, Discs, CDs, Look, Keys, Which files open and Updates, every choice with a sentence on what it does, each section set back with one button, all of them saved to a file and used from one on another computer. That file holds no history and no folders.
- **Files go on from where they were left**, and the start page says where that was. A disc's place is in the Disc menu. What was opened can be cleared, one at a time or all, or never remembered.
- **A queue**, kept until it is emptied: several files or a folder dropped or opened play one after another, with repeat and mixing. Next and Previous go through a file's chapters and then the queue.
- While a file plays: its speed, sound and subtitles earlier or later, adding a subtitle file, how subtitles look, the picture's shape, pictures kept as PNG, a small window over the others, the window kept over others, the details of the file, and the time and a small picture over the time line, which can be held and moved.
- The system's media keys and its card for what plays work the player, and the computer stays awake while something plays.
- **The first start is two steps**, the look and what may be remembered, and an empty start page says how to begin. **Help and keys** (F1) lists every key.
- **Each failure has a page of its own** with the next step in plain words: a file that is gone or can't be read, a kind the player doesn't know, a protected disc, an empty drive, no sound device. A broken file in the queue is passed over.
- **Music:** a song goes on into the next without a pause, songs are as loud as each other by their own tags (or an album as a whole, or not at all), covers are shown, and a folder or CD has an album page. Music plays on under the player's pages, with a row to hold it, and the visualizer comes on with it once that was agreed to.
- **The player's words can be translated:** every text is looked up in the language chosen in Look or the system's, as in WittyMediaClient, and a language read from the right turns the window. A translator adds one file and no code, and sees it in the player from a folder beside the settings ([how](docs/TRANSLATING.md)). Errors, what discs say, the effects' names and the Windows uninstaller take part. There is no translation yet.
- **A picture at a time**, forward and back (`.` and `,`), and **a part repeated** from here to here: L starts it, ends it and stops it, the Playback menu has all three, and the time line shows the part.
- What the player notices about a file is said once over the picture and kept in its details: only sound because the picture is too large, a file that ends early or is still being written, a drive that keeps it waiting, or a computer that can't keep up. While the window can't be seen, a film's pictures aren't decoded and its sound goes on. A file whose colours would be wrong has a page of its own that says so.
- **`--check-start`** starts the player once with no window, no sound and settings of its own, draws the start page, says what it found and ends with 0 or 1: for CI and the packages' check, also without a display.
- A disc's short sounds, such as its menu's buttons, are never louder than the film, and silent when it is muted.
- A Blu-ray's Java menus run only where the disc program's walls have been proven, on Linux and macOS for now, and can be turned off. Elsewhere the disc plays its film.
- **On macOS the player's window starts the disc's Java**, inside its box, and hands only its pipes to the disc reader; the window itself reads nothing from it.
- **A Blu-ray's Java menus run only on the Java that comes with the player**, now a smaller one without the parts that reach a network or start programs. A disc keeps only its bookmarks and scores.
- Menus, the control bar and dialogs follow the text size. The small window is moved by its picture and keeps its shape when it is resized. The controls say what they do and their key while the pointer rests on them.
- Interlaced video (old television, many DVDs) is put together again without combs, and a Blu-ray menu's buttons make their sounds. Both were in 0.1.4 and missing here.
- An idle player does next to nothing: while something plays the window is drawn when the time or the subtitles change, decoded pictures go to the graphics card without a copy in between, and long queues and large folders stay small.
- The letters can be put on other keys. Less motion, high contrast and larger text can be chosen in the player, besides what the system asks for.
- An address on a network is refused in clear words: the player opens files and discs on the computer.
- **Optical drives on Linux, macOS and Windows.** Drives are listed, and audio CDs played and copied, through a helper program of the player's own, `witty-cd-drive`, which comes in the package (with libcdio on Linux and macOS, so there is nothing to install). A drive that stops answering says so and leaves the window working. Store builds do not carry the helper.
- VLC support removed: everything plays through the built-in engine; nothing extra to install.
- Discs are read in a program of their own, `wmp-disc-helper`: a damaged disc can't take the window down.
- DVD menus draw their buttons as sharp as the window, not at the disc's 480 or 576 lines.
- Opening a disc or a file never holds up the window: a slow drive says so after a moment, with a Cancel button that frees the drive.
- Game controllers work every screen: the pad and stick move, two buttons choose and go back, the others reach the controls, the menus, a disc's menu and full screen, and there are letters on the screen for typing.
- **Open-source credits**, from About: every crate and library in the player with its licence's whole text, and a search. It is made from what the build really used.
- WittyVisualizer's effects are drawn by the graphics card, with the simple styles where there is none. The effect, favourites, strength and calm mode are kept, and calm mode is in Settings.
- The arrow keys stay with the picture and a disc's menu, also on Blu-rays whose menus are Java programs. The seek bar and the volume have the arrow keys, Home and End, and a screen reader can set them.
- DVDs and Blu-rays play from more kinds of image: `.bin` with its `.cue`, `.ccd`, `.toc` or `.mds`, `.nrg` and `.chd`.
- Media keys work on the CD screen.
- **The Windows installer** offers every type the player opens under Open with and in Default apps, and puts "Play with WittyMediaPlayer" in the menu of folders and drives, without taking over what a double click does. Packages say which processor they are for.
- Uninstalling on Windows removes only your own settings, never another account's, and clears what Blu-ray Java menus saved when you ask for it.
- On Windows, looking for updates no longer flashes a console window.
- **One window.** On Windows and Linux a file opened while the player runs opens in the window that is there, as on macOS.
- Subtitle files can be dropped on the video that plays. Files and disc folders dropped on the window open, as before.
- A window that is fully covered draws nothing, and the sound goes on.
- **Audio hidden before track 1 of a CD** is track 00: listed, played and copied.
- **Copies of a CD's tracks join without a gap.** A track's copy runs to where the next one starts, Opus files are converted across the join, and AAC files carry the tag players look for, as MP3, Opus and Vorbis files already do.
- **Copies can be compared with other people's**, in the AccurateRip and CUETools databases: off until turned on, sending only the disc's table of contents. The report says how each track compares.
- Checking every read twice uses the drive helper's verified reads for the second pass, which read ahead and line up drives that drift.

## 0.1.4

- Built for module API 6, with WittyMediaServer 0.9.0-alpha's libraries: the disc helpers `wittydvdplayer` and `wittyblurayplayer` 0.5.0 (on WittyDVD and WittyBluray 0.6.0), WittyModule 0.6.0, WittyDisc 0.4.0 and WittyCD 0.4.0. A downloaded disc module built for module API 5 or older is no longer used, and the built-in copy plays the disc instead; a version that doesn't say how finished it is (`status`) is refused, as module API 6 requires (#30).

## 0.1.3

- Built on the disc helpers for module API 5 (`wittydvdplayer` and `wittyblurayplayer` 0.4.0, on WittyDVD and WittyBluray 0.5.1), WittyModule 0.5.4, WittyDisc 0.3.2, WittyCD 0.3.1 and WittyMediaServer 0.8.0-alpha's pages. The helper still contains no network code: the disc engines no longer link their module service (#18).
- **Design 2: the screens are server-driven UI.** The start page (open, drives, recent), Settings (what plays your media, disc options), Disc modules, Look, About, a disc's guide, Why this title, Disc health and WittyRemote are now SDUI documents, the same kind WittyMediaServer sends its apps, made by the engine from the player's own data (`engine/internal/pages`) and drawn by one Qt renderer (`src/sdui`). Nothing about them needs a server. Playback, disc menus, the control bar and the visualizer stay native. **Disc, Disc guide** lists the film, its other cuts, episodes and the other titles; **Disc health** says what couldn't be read and what was mended; **View, WittyRemote** (Ctrl+R) is the disc remote, its keys from the catalogue, the ones a disc doesn't use dimmed and in place. The old Settings window and the message box for Why this title are gone. See DESIGN.md.
- **Themes are the server's.** The fifteen themes of WittyMediaServer (Witty, Midnight, Cinema, Evergreen, True black, Light, Paper, High contrast, Aero Day, Aero Aurora, Aero Meadow, Aero Sunset, Cable blue, Satellite, Teletext) replace the ten dark ones; an earlier choice moves to the closest. **View, Look** has them as cards that wear their own colours, **Import a theme…** takes a ZIP by the server's rules (variables and fonts only, readable text, no way out of the ZIP), and Aero's gloss and glass, Satellite's bevel and the themes' scenes are drawn, with a **Flat** choice. The first time the player starts, the Look is chosen first. Copies are made by `scripts/sync-themes.sh`.

- **Linux:** an AppImage for 64-bit Linux (`scripts/setup-toolchain-linux.sh`, `scripts/build-linux.sh`), with a menu entry, its icon and an AppStream description (`packaging/linux/`), checked by `scripts/check-package-linux.sh` like the Windows package: no network code in its FFmpeg, no disc-decryption library. Both builds now take FFmpeg's parts from one list, `scripts/ffmpeg-components.sh`. Not yet built or run on Linux.
- The window, its dialogs and the About box carry the new icon on every system, not only the Windows program file.
- The test that the player's FFmpeg has no network code says why it is skipped on a developer's FFmpeg (Homebrew's, a distribution's) instead of failing; the release's test run (`scripts/test.sh`) still requires it.
- A new icon in the family's new look: a ring with a play button inside and a sky-blue dot, on the dark tile. It and the installer's pictures are now drawn by WittyMediaServer's genicon, the generator for every logo of the family (`scripts/sync-brand.sh`), which replaces this repository's own `engine/tools/genicon`.
Version 0.1.3. Version 0.1.2 was tagged but never published, because its build failed on GitHub, so everything below
arrives with 0.1.3.

- **The film on a disc that hides it.** The player now uses the disc engines' ranking of a disc's titles in full. **Disc,
  Play main feature** plays the film whole: a film the disc cuts into several titles plays as one, with one seek bar, and
  one its commands put together plays in their order. **Disc, Why this title** says why that title was picked and how sure
  the pick is, with the engine's warnings, where the disc's index was mended and what couldn't be read. A film's other cuts
  are under **Versions** (DVD) or **Editions** (Blu-ray), a TV disc's episodes under **Episodes**, and decoy titles move out
  of the way, under **Titles, More titles**. Nothing is unlocked to work any of this out.
- **Your own pick for a disc.** Choose another cut under **Versions** or **Editions**, or **Play title N as the main
  feature from now on** while a title plays, and **Play main feature** plays that on this disc from then on, until
  **Forget your main feature for this disc**. It is kept in your settings by a fingerprint of the disc's titles, the same
  for the disc, its image and a folder copy; nothing else about the disc is kept.
- On a Blu-ray the status line points to **Disc, Why this playlist**, which is what the menu calls it there, and the
  answer counts what couldn't be read of the whole disc so far, not only of its index.
- The licences that ship now say the Witty disc libraries are under the GNU AGPL 3.0 or later, as they have been since
  the relicence, and `licenses/AGPL-3.0.txt` goes with them. The package check and the installer check look for it.
- A Blu-ray playlist chosen from the Disc menu plays as a title, with chapters and a seek bar, even when none of the
  disc's own titles names it. A Blu-ray whose own program plays nothing starts with the film instead of stopping.
- This needs the disc modules that answer two new calls, `guide` and `choose`: `wittydvdplayer` and `wittyblurayplayer`
  0.3.0, on WittyDVD and WittyBluray 0.4.0. A downloaded disc module from before them still plays discs, without the new menus.
- The release build works on GitHub's Windows machines. Its compiler's `make` crashed there because those machines don't
  name a shell, and now the build names one ([#1](https://github.com/wittywilla/WittyMediaPlayer/issues/1)).
- Buttons that can't be used, such as Play with nothing open, now look dimmed, and the control bar's icons are sharp on
  screens set above 200% ([#6](https://github.com/wittywilla/WittyMediaPlayer/issues/6)).
- Previous and next chapter can only be pressed on a disc. On a file they did nothing
  ([#8](https://github.com/wittywilla/WittyMediaPlayer/issues/8)).
- **A** and **S** say which audio or subtitle track they chose, for a moment over the picture and to a screen reader
  ([#10](https://github.com/wittywilla/WittyMediaPlayer/issues/10)).
- The Subtitles menu says "No subtitles" when there are none, instead of opening empty, and the track menus no longer
  keep a little memory from every time a disc's menu moved ([#12](https://github.com/wittywilla/WittyMediaPlayer/issues/12)).
- The title bar is dark like the rest of the window, even with Windows set to light
  ([#14](https://github.com/wittywilla/WittyMediaPlayer/issues/14)).
- Built on the current disc modules: WittyDVD and WittyBluray 0.3.0, WittyCD and WittyDisc 0.2.0, and the module kit 0.3.0. A downloaded disc module now has to use module API 3, the oldest the kit takes.
- WittyMediaPlayer is now a project of its own, developed and released from this repository.
- **A real Windows installer.** An MSI with a Start menu entry, for just you or for everyone, with an optional desktop
  shortcut, and the file types it should be listed for asked in plain words. A newer one upgrades in place. It has silent
  options for administrators. The zip is still there for a copy that isn't installed.
- **A real uninstaller.** Installed apps now opens `Uninstall WittyMediaPlayer.exe`, which closes the player, asks whether to
  also delete your settings and downloaded modules, removes everything else (program files, shortcuts, registry entries,
  file types, what File Explorer noted about it) and lists what it removed and what it couldn't. It has `/S` and `/RemoveData`
  for scripts. Your media, and anything it didn't make, stay.
- **Clear program names.** `wittymediaplayer.exe` is now `WittyMediaPlayer.exe`, the one to open, and the two helpers moved into
  `bin\`. If you have a shortcut or a script, point it at the new names.
- **Every program has an icon, a description and a version** in its Properties and in Task Manager, and the player has an icon.
- A release now includes the source of FFmpeg and LAME, as the licences page always said it did.
- Looking for your VLC only reads the registry. Before, a player run as an administrator on a computer with no VLC left an
  empty `VideoLAN` key behind.
