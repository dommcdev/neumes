# Neumes

Neumes adds guitar chords to Gregorian chant. Open a chant score, click a
note, and type a chord; it appears above that note, ready to print. Scores are
[GABC](https://gregorio-project.github.io/gabc/) files, the plain-text format
that the [Gregorio](https://gregorio-project.github.io/) chant engraver reads.
The desktop app also edits [LilyPond](https://lilypond.org/) (`.ly`) scores,
such as hymns.

Neumes only adds and removes chords. It never rewrites the music, lyrics or
anything else in the file, so a score you open and save unchanged stays exactly
the same, byte for byte.

## Install

**In the browser:** open [neumes.dommcdev.net](https://neumes.dommcdev.net) in
Chrome, Edge or another Chromium browser on a computer. Nothing is installed or
uploaded; scores stay on your computer. Other browsers can't open and save local
files from a web page.

**Desktop app (Linux x86_64):** install or update the latest release into
`~/.local`, with a menu entry, an icon and file associations for `.gabc` and
`.ly`:

```sh
curl -fsSL https://raw.githubusercontent.com/dommcdev/neumes/main/install.sh | bash
```

To remove it, add `-s -- --uninstall` after `bash`. On other systems, build it
from source (see [Developing](#developing)). LilyPond scores need
[LilyPond](https://lilypond.org/download.html) installed.

**Command line:** needs [Bun](https://bun.sh/) and a copy of this repository.
Run `bun install` in it, then `bun run cli --help`.

## Features

- **A chord on any note.** Every note can have its own chord, including notes
  in the middle of a neume and each note of a repeated group such as a
  tristropha. Chords can be any text: `Am7`, `G/B`, `N.C.` or `Capo 2`.
  Typing `b` after a root or a number gives ♭ (`Bb7` → `B♭7`), and `#` gives ♯.
- **Automatic placement.** Chords are centered over their notes, sit side by
  side within a neume, and move up when they would collide. Drag a chord, or
  use Shift and the arrow keys, to place it by hand; Ctrl+R puts it back.
- **Keyboard first.** Type to add a chord, then Tab or the arrow keys to go to
  the next note. Undo and redo cover every change. Press F1 for every shortcut.
- **Notes after the score.** A field below the score holds a capo, the verses
  to sing, or other notes, and prints after the music.
- **Print to PDF.** Export the score with its chords as a PDF.
- **Work through a folder.** The desktop app lists its scores and every nested
  folder that directly contains `.gabc` or `.ly` files. Press **Cmd+K** (Mac)
  or **Ctrl+K** to fuzzy-find scores by name or relative path. Use ↑/↓ and
  Enter to open a match, or Esc to dismiss.
- **Never loses work.** Unsaved changes are kept as a draft until you save,
  and Neumes asks before saving over a file that another program changed.
- **Command line.** `bun run cli` lists a score's notes and adds or removes
  chords, with JSON output for scripts.

### Printing with Gregorio

Neumes saves each chord after its note as a short TeX command, such as
`[nv:\C{Am}]`. Gregorio passes it through unchanged, and the document that
prints the score defines what it means: add
[`tex/neumes-chords.tex`](tex/neumes-chords.tex) to its preamble (copy it, or
`\input{neumes-chords}`). Without it, LuaLaTeX stops at the undefined `\C`.
Chords take up no width, so they never change the spacing of the notes.

## Developing

Use [Bun](https://bun.sh/), not npm, for dependencies and scripts:

```sh
bun install
bun run dev          # browser app at http://localhost:5173
bun run test         # core, CLI and LilyPond tests
bun run build        # type-check and build the static site into dist/
bun run desktop      # build and open the desktop app (needs Rust)
```

What to know:

- **One core, three apps.** `src/core/` holds all the editing logic: reading
  and saving GABC (`document.ts`) and LilyPond (`lilypond.ts`), the preview
  and chord layout (`render.ts`), and editing and keys (`editor.ts`,
  `keys.ts`). The browser app (`src/main.ts`), the CLI (`src/cli.ts`) and the
  desktop app share it. The desktop app (`desktop/`, Rust and
  [Rune](https://github.com/anomalyco/rune)) bundles `src/desktop/engine.ts`
  with Bun at build time and runs it in QuickJS. Put new logic in `src/core/`,
  not in a UI.
- **Never rewrite the score.** Edits insert or remove chord text only. Opening
  and saving an unchanged file must give identical bytes, and chords must never
  move notes (no added spacing).
- **Notes are the targets.** Chords attach to single notes, including each
  note that `hvv` or `hsss` stands for; neumes are only context.
- **The preview is not Gregorio.** GABC scores are drawn by
  [Exsurge](https://github.com/frmatthew/exsurge) (`public/vendor/`), set up
  to match Gregorio's sizes (`src/core/engraving.ts`), and chords are placed
  with the same rule that `tex/neumes-chords.tex` uses in TeX. Keep the two in
  step: the punctum width in that file is `ENGRAVING.punctumWidth`.
- **LilyPond runs only at open and export.** Neumes reads note positions from
  LilyPond's point-and-click SVG and draws chords over it while you type.
  Read nothing in a `.ly` file beyond chords, the notes block and note tokens.
- **Local first.** The browser app is a static site: no uploads, analytics,
  remote fonts or servers.

More tests:

```sh
bun run test:browser   # Playwright; or set PLAYWRIGHT_CHROMIUM_EXECUTABLE
bun run test:desktop   # Rust tests for the desktop app
bun run test:gregorio  # real Gregorio in Docker (NEUMES_TEX_IMAGE picks the image)
```

`bun run release 1.2.3` bumps the version, tags it and publishes a GitHub
release (it needs a clean `main` and the `gh` CLI); a workflow then attaches the
Linux build that `install.sh` downloads. `bun run deploy` publishes the site to
Cloudflare.

## License

Neumes is [MIT-licensed](LICENSE).
