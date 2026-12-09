# Release channels: alpha, beta and stable

This is the next major project plan, as of 2026-12-09. It covers WittyMediaPlayer, alongside WittyMediaServer, its apps,
WittyPlay, the website and every module. Read it before you make a branch, a release or a version.

## Where WittyMediaPlayer stands

- WittyMediaPlayer's newest release is **0.1.3**. It stays on **0.1.x** for now: alpha versions look like 0.1.4-alpha, 0.1.5-alpha.
- Every project is in **alpha**. None is ready to be recommended as a beta yet; getting there is the goal.
- The plan below starts after WittyMediaServer's next release, 0.9.5-alpha. Until then, nothing here changes.

## The three branches

Every repository ends up with exactly three long-lived branches:

| Branch | What it is | When it moves | WittyMediaPlayer versions |
|---|---|---|---|
| `alpha` | Where all work lands. Builds every night. | Every merged pull request | 0.1.4-alpha, 0.1.5-alpha |
| `beta` | Ready to recommend to testers | When an alpha is promoted | 0.1.4-beta |
| `master` | Stable | Only at a stable release | 0.1.4 |

- The default branch is `main` now. Whether it's renamed `master` to match WittyMediaServer is still to be decided; until then, read `master` in this file as this repository's stable branch.
- Pull requests go to `alpha`. Release tags are `v0.1.4-alpha`, `v0.1.4-beta` or `v0.1.4`, made only by the Release workflow (`tag.yml`) with `branch` set to `alpha`, `beta` or `master`.

## Clearing out old branches

After that release, in this repository:

1. Delete every branch already merged into `alpha` or `master`.
2. Keep branches with an open pull request.
3. List the remaining unmerged branches, and delete them only once that's agreed. Deleting them loses work.

## Nightly builds

- `alpha` builds each night, from the scheduled workflow the WittyModule kit provides.
- Nightlies go to one rolling **nightly** pre-release. They never push a `v*` tag: only the Release workflow does
  that.

## Rules that still apply

- Releases, merges and pushes to `beta` or `master` need an explicit go-ahead.
- No backwards compatibility in alpha: move, don't copy, and update everything that uses the old way.
- Never name copyrighted media in issues, pull requests, commits, docs or code, and never commit screenshots
  of it.
- Tests never play sound on the computer they run on: browsers start muted, and the web dev server runs with
  `VITE_MUTE_ALL=1`.
