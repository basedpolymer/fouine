# The `fouine` command line

`fouine` does everything the app does, plus JSON export and external
recognition. It works on the same database as the app.

This document describes `fouine` **2.0** as it is. Nothing here is a frozen
contract: Fouine keeps no backward compatibility, neither with the macOS
version it comes from nor with its own earlier builds (index schema, options,
JSON keys). What changed on purpose is listed in [`rust.md`](rust.md).

`fouine` is in English, the base language of the project: the help, the
messages, the lines of `doctor` and `status`, the log of `fouined`. There is no
French command line. An error message ends up in a bug report or a search
engine, so it stays in one language, like `git`. French is available
in the app, which follows the system language (see [`i18n.md`](i18n.md)).

**A read never creates an index.** `search`, `status`, `doctor` (without
`--deep`), `root list`, `config list` and `config get` open
the database read-only and refuse to run if it does not exist:

```
$ FOUINE_DB=/tmp/typo.db fouine search nitrogen ; echo $?
fouine: database: no Fouine index at /tmp/typo.db — index some folders first (`fouine root add <folder>` then `fouine index`)
3
```

The command exits with code 3 and leaves nothing on disk: no database, no
folder, no lock, no `-wal`. Only `root add`, `index`, `crawl`, `extract`, `ocr`,
`config set`, `maintain` and the app create an index. On a new machine,
`fouine status` therefore reports that there is no index and what to run,
instead of showing an empty one.

- [In a terminal](#in-a-terminal)
- [Installing](#installing)
- [Overview](#overview)
- [Folders and volumes](#folders-and-volumes)
- [Indexing](#indexing)
- [Settings](#settings)
- [Notes from other applications](#notes-from-other-applications)
- [Searching](#searching)
- [Diagnosis](#diagnosis)
- [Backup and maintenance](#backup-and-maintenance)
- [Licences](#licences)
- [Assistant](#assistant)
- [Exit codes](#exit-codes)
- [Environment variables](#environment-variables)
- [Examples](#examples)

---

## In a terminal

When its output is a terminal, `fouine` signs what it says. The sign of the
marten opens the summary line of a command, and tells its state at a glance:

| Sign | State | Where |
|---|---|---|
| `~~(__°>___` | she found something | `search`, `list`, `names` |
| `~~(__°>?` | nothing found | the same, with no result |
| `~~/\_°>` | at work | the progress line of `index`, `extract`, `crawl`, `ocr`, with a gauge: `[######::::....]  41 %` |
| `~~(__^>` | work done | the last line of `index`, `extract`, `ocr`, `maintain` |
| `~~(__-> z z` | nothing to do | `index` with no document to read, `ocr` with an empty queue, `status` on an index that is up to date |
| `~~(__°>` | at rest | `status` when documents or pages are waiting |
| `~~(__x>` | error | in front of every error message, in place of `fouine:` |

```
$ fouine search enthalpie --limit 2
~~(__°>___  3 pages, 2 documents, 5 ms
[5] /home/basedpolymer/Documents/Cours/chimie-organique.pdf (4 p.)
  p.3 100% …Grandeurs thermodynamiques L'enthalpie libre de Gibbs decide du sens
           spontane d'une reaction…
  p.1  93% …L'enthalpie de reaction ouvre le chapitre…
more: --offset 2

$ fouine search zzzz
~~(__°>?  no page found, 2 ms

$ fouine search 'chr*'
~~(__x>  prefix too short, give at least 4 letters

$ fouine index
[Cours] seen 45 · added 45 · updated 0 · removed 0 · skipped 0
~~/\_°>  [######::::....]  44 %  20/45 documents · 19 pages
~~(__^>  extracted 39 · pages 55 · queued for OCR 8 · skipped 4 · failed 2

$ fouine index
[Cours] seen 45 · added 0 · updated 0 · removed 0 · skipped 0
~~(__-> z z  no document to extract — the index is up to date
```

There is one ink, the gold of the app: the eye of the sign (and what follows
it: `___`, `?`, `z z`), the numbers in brackets and the filled cells of the
gauge take the accent, the rest of the sign is dimmed, and the words found are
highlighted (the marks `«…»` are then left out, unless `--mark` asks for some).
The accent is `#926c33` on a light background and `#cfae7a` on a dark one, in 24
bits when the terminal says it can (`COLORTERM=truecolor`), otherwise the
nearest colour of the 256-colour palette, otherwise yellow. The background is
read from `COLORFGBG` when it is set; otherwise `fouine` asks the terminal for
it (OSC 11), and takes it for dark when it does not answer. In a terminal a
snippet is also folded under itself at the width of the window, pages and
percentages are aligned, and paths are links (OSC 8).

**None of this reaches a script.** A redirected output, `--json`, `NO_COLOR` or
`TERM=dumb` give the plain text documented in the rest of this page: no sign, no
colour, no escape code, errors prefixed with `fouine:`. The assistant server
never writes any of it either.

`fouine --version` prints the name plate in a terminal, and the bare number
everywhere else; `fouine -V` prints the bare number even in a terminal.

```
$ fouine --version
.-----------------------------------.
|  F O U I N E      ~~(__°>         |
|  -------------------------------  |
|  Martes foina, version 2.0.0-dev  |
'-----------------------------------'

$ fouine --version | cat
2.0.0-dev
```

---

## Installing

The Linux package (`Packaging/linux/PKGBUILD`, or `Packaging/linux/install.sh`
under a prefix of your choice) installs `fouine` beside `fouined` and the app,
with the completions of bash, zsh and fish. From a clone of the repository,
`cargo build --release` leaves the program in `target/release/fouine`.

### `fouine completions <bash|zsh|fish|elvish|powershell>`

Prints the completion script of a shell, for a `fouine` installed by hand:

```sh
fouine completions fish > ~/.config/fish/completions/fouine.fish
```

---

## Overview

```
Full-text search in your documents, down to the page.

Usage: fouine <COMMAND>
```

| Command | What it does |
|---|---|
| `fouine root` | manage the indexed folders, and what Fouine skips in them |
| `fouine volume` | manage volumes (the external drive case) |
| `fouine crawl` | walk the folders and update the document table |
| `fouine extract` | extract the text of the documents found |
| `fouine ocr` | read the scans and listen to the recordings that are waiting |
| `fouine models` | the recognition models: list, install, remove |
| `fouine why` | say why a file is, or is not, in the index |
| `fouine index` | `crawl` then `extract` |
| `fouine search` | search the index |
| `fouine list` | browse the indexed documents, without searching |
| `fouine read` | read the indexed text of one page |
| `fouine names` | find any file of this computer by its name |
| `fouine open` | open a document at the right page |
| `fouine daemon` | the background service: state, installation |
| `fouine config` | read and write the settings shared by every Fouine program |
| `fouine status` | state of the index and of the folders |
| `fouine doctor` | diagnosis: volumes, effective read, recognition queue |
| `fouine sources` | index the flashcards of Anki |
| `fouine backup` | online snapshot backup |
| `fouine maintain` | database maintenance |
| `fouine licenses` | the licence of Fouine and of the components it ships |
| `fouine mcp` | serve the index to an assistant |
| `fouine completions` | print the completion script of a shell |

`--version` and `--help` are accepted at every level; what `--version` prints
is described [above](#in-a-terminal).

---

## Folders and volumes

### `fouine root add <path> [--label <label>]`

Adds a folder to index. It resolves the volume and the relative path, and tests
readability. The label is the folder's name in the "Folders" facet and in
`folder:…` queries; by default it is the last segment of the path.

The whole disk (`/`) and the system folders are refused: they hold no document,
only hundreds of thousands of entries. Your home folder is accepted: caches,
hidden folders, dependencies of projects and secrets are never read anyway. A
refusal exits with code 64, a usage error like a missing argument:

```
$ fouine root add /
fouine: The whole disk cannot be a root: Fouine would index the system and the caches. Choose your home folder or a folder of documents.
```

`root add` also reports an exclusion file already in the folder
(`.fouineignore`, below). Discovering it later, when a search misses a document
you know is there, costs far more than one line here.

### `fouine root list [--json]`

Lists the folders and their state (enabled, read denied, volume not mounted).
It is the default subcommand: `fouine root` alone does the same.

Each line also shows `ignore_rules=N`, the number of exclusion rules of the
folder, from its two sources together: the folder's `.fouineignore` file and the
rules kept by Fouine (`fouine root ignore`, or the app). A rule present in both counts once. When there is at least one, the
sources follow in parentheses. The file cannot be read when the volume is not
mounted, so it counts for nothing then; kept rules always count. The JSON output
carries the same number under `ignore_rules`, and the rules one by one, with
their source (`file` or `settings`), under `ignore_rule_list`.

```
$ fouine root list
[1] Livres  /home/basedpolymer/Livres
      enabled=yes mounted=yes readable=yes ignore_rules=0
[3] Cours  /home/basedpolymer/Documents/Cours
      enabled=yes mounted=yes readable=yes ignore_rules=2  (file 1, settings 1)
```

```json
[
  {
    "enabled" : true,
    "id" : 3,
    "ignore_rule_list" : [
      { "rule" : "*.md", "source" : "file" },
      { "rule" : "Brouillons/", "source" : "settings" }
    ],
    "ignore_rules" : 2,
    "label" : "Cours",
    "mounted" : true,
    "path" : "/home/basedpolymer/Documents/Cours",
    "readable" : true
  }
]
```

There are two ways to exclude a folder or a file type, and they add up: `fouine
root ignore add` ([below](#fouine-root-ignore-listaddremove-idlabel-rule---json)),
which keeps the rule in Fouine's index and writes nothing into the folder, or a
`.fouineignore` file you put at the top of a root yourself. Both are read at the
start of every pass, and a document that becomes excluded leaves the index, with
its pages and its OCR, at the next one. The three forms and what
they cover: [formats](formats.md#excluding-a-folder-or-a-file-type-fouineignore).

### `fouine root remove <id|label> [--purge]`

Disables a folder. Without `--purge`, the index of its documents is kept, which
is what you want for a drive that is unplugged for a while. With `--purge`, its
documents and pages are deleted from the database.

### `fouine root ignore <list|add|remove> <id|label> [<rule>] [--json]`

What Fouine skips in one root, the same list the app shows. The rules are kept by Fouine, in its index, and
nothing is ever written into the folder. A `.fouineignore` file in the folder
still works, and a pass applies both sources together.

- `fouine root ignore list <root>` lists the rules of that root with their
  source, `file` or `settings`, and how many documents still in the index they
  match (those leave it at the next pass). `fouine root ignore <root>` alone
  does the same.
- `fouine root ignore add <root> <rule>` keeps one rule. The three forms of the
  file apply: `Folder/` or `Folder/Sub/` (that folder and everything in it, from
  the top of the root), `'*.ext'` (every file of that kind), `name.ext` (every
  file of that name). Quote a pattern, or the shell expands `*.md` before Fouine
  sees it. The command prints how many documents of the index the rules now
  match. Adding a rule that is already kept (in any case, with or without
  accents) changes nothing and exits 0; so does a rule the `.fouineignore` file
  already contains, which is not kept a second time.
- `fouine root ignore remove <root> <rule>` stops skipping a kept rule; what it
  excluded comes back at the next pass.

The rule applies at the next pass: `fouine index`, or automatically within a
minute or so when `fouined` runs. `fouine root remove --purge` deletes the kept
rules with the root; disabling a root keeps them.

Refusals exit with code 64 and name the rule: a negation (`!file`), a rule
starting with `#` (a comment in a `.fouineignore` file), an empty rule, several
lines, a path with an empty, `.` or `..` part (`../Other/`). Removing a rule
that is not kept exits with 64 too, and a rule that comes from the
`.fouineignore` file is reported as such: Fouine never writes into your folders,
so you remove that line by editing the file.

```
$ fouine root ignore add Cours 'Brouillons/'
root 3 “Cours” now skips “Brouillons/” (kept in the settings; nothing written into the folder)
      41 documents of the index match these rules and leave it at the next pass (`fouine index`, or on its own when automatic updates are on) — your files are not touched

$ fouine root ignore add Cours '!Brouillons/plan.pdf'
fouine: “!Brouillons/plan.pdf”: negation (!) is not supported — a rule names what to skip
```

With `--json`, the three subcommands print the same object; `add` and `remove`
add `changed` (whether anything was written):

```json
{
  "changed" : true,
  "documents_matching" : 41,
  "id" : 3,
  "label" : "Cours",
  "mounted" : true,
  "path" : "/home/basedpolymer/Documents/Cours",
  "rules" : [
    { "rule" : "*.md", "source" : "file" },
    { "rule" : "Brouillons/", "source" : "settings" }
  ],
  "warnings" : [ ]
}
```

`warnings` lists what could not be read: a refused line of the file, or a kept
rule that no longer parses (written by hand in SQL). Each is also printed on
standard error.

### `fouine volume add --path <mount point> [--roots a,b]`

Registers a mounted volume and, optionally, the subfolders to index (separated
by commas).

### `fouine volume list`

Lists the known volumes and their mount point. Default subcommand of `fouine
volume`.

---

## Indexing

### `fouine crawl [--root <id|label>]`

Walks the folders and updates the document table: new files, changed files,
moved files, deletions. Without `--root`, every enabled folder is walked.

With no folder registered at all, the command exits with code 5 and says what to
do, rather than reporting an empty corpus.

```
$ fouine crawl
[Livres] seen 1329 · added 0 · updated 0 · removed 0 · skipped 2
```

The report line has a sixth term, `· moved N`, only when there is one: documents
found elsewhere, renamed or moved. Those are neither added nor removed, and
nothing attached to them (text, recognition, queue) is redone.

### `fouine extract [--jobs N] [--budget-minutes M] [--only <doc>]`

Extracts the text of the documents found. Without `--jobs`, the value comes
from the `extract.jobs` setting (4 by default, capped at 8: beyond 4, only
folders full of audio and video files go faster).
`--budget-minutes` stops cleanly after M minutes (exit 4, consistent queue,
exact resumption). `--only` handles one document, named by its absolute path or
by its path relative to the folder.

```sh
fouine extract --jobs 4 --budget-minutes 30
```

### `fouine index [--with-ocr] [--jobs N] [--budget-minutes M]`

`crawl` then `extract`. With `--with-ocr`, the recognition pass follows.

```sh
systemd-inhibit --what=sleep fouine index --with-ocr   # on a Mac: caffeinate -i fouine index --with-ocr
```

### `fouine ocr [--jobs N] [--budget-minutes M] [--prio-folder <folder>] [--only <doc>]`

Reads the pages that have no text (scans, pictures) and writes down the speech
of recordings, from the queue that `extract` filled. Each ten minutes of a
recording count as one page. The work runs on the graphics card, or on the
processor when there is none or it fails; it needs the models of `fouine models`.
On macOS, the text reader of the system (Vision) reads the scans: no model to
install for them, and `FOUINE_GPU` does not concern it.
Without `--jobs`, the number of pages prepared at the same time comes from
`ocr.jobs` (4 by default, capped at 4). `--prio-folder` handles one folder
first. Ctrl-C stops at once and loses only the page being read.

A page that fails is tried three times, then leaves the queue and its document
says why (`fouine why <path>`). `--only <doc>` tries the pages given up that way once
more, for a file repaired since, or a Fouine that reads it better. Without its model, a page stays in the
queue and nothing counts as a failure: exit 1 if nothing could be done, a
warning if the rest of the queue was.

When the lock is held by another program (the agent, the app, another command)
and the queue is not empty, the pass refuses at once: one line on stderr, exit
3, queue intact, no engine warm-up. So does a second recognition pass on the same index. Once
started, the pass takes the lock only to store each page: indexing and every other write go on
meanwhile, and a writer that holds it makes the pass wait its turn, which it says.

Like `fouined`, the pass slows down when the processor is throttled or hot: two pages prepared
at once under a 70 % speed limit or a "serious" temperature, a pause after two readings under 50 %
or "critical", every 30 s. When the queue is empty, the command
succeeds with 0, lock or no lock, because `fouined` and the app call the pass
in a loop, and refusing when there is no work would turn it into a failure. It
says nothing then, except in a terminal (`~~(__-> z z  nothing is waiting to be
read`).

### `fouine ocr export --out <file.jsonl> [--pending] [--no-lines] [--limit N] [--render-png <folder>]`

Exports pages as JSONL, to have them recognised by an external engine.
`--pending` exports the queue; `--no-lines` the scanned pages where no line was
recognised; with neither, the pages already recognised but doubtful (confidence
under the threshold). Pages transcribed from audio or video are never included,
since they have no image. `--limit` is 100 000 by default. `--render-png` also
writes the page images into a folder.

```sh
fouine ocr export --pending --limit 500 --render-png /tmp/renders --out /tmp/queue.jsonl
```

### `fouine ocr import <file.jsonl>`

Imports recognition produced elsewhere. The import gets no special treatment: it
goes through exactly the same confidence filtering as the built-in recognition.

### `fouine ocr requeue [--doubtful|--no-lines] [--limit N] [--json]`

Puts already recognised scanned pages of the chosen population back in the
queue (attempts reset, lowest priority), without touching the text already
indexed: the next `fouine ocr` pass reads them again and replaces it.

By default, or with `--doubtful`, it targets pages whose average confidence is
doubtful (`0 < conf < 0.60`). With `--no-lines`, it targets pages where no line
could be recognised. Pages already in the queue are left alone. `--limit` is
100 000 by default.

Only scanned pages qualify. A page transcribed from audio or video has no image
to read again: queued, it would fail three times and then mark the document as a
recognition failure. Reading a page again with the same settings gives the same
text, so this command is only useful after a change that affects recognition,
such as a language added.

```sh
fouine ocr requeue --no-lines --limit 500 --json
```

### `fouine models [list [--verify]] [--json]`

The recognition models: `ocr` (32 MB, not on macOS, which reads scans by itself),
`speech` (1.4 GB) and `speech-small`
(0.5 GB, for computers without a graphics card). `--verify` reads the files
again and compares their fingerprints. They live in `models`, next to the index,
or in `FOUINE_MODELS`.

### `fouine models install <name> [--from <folder>]`

Downloads a model. It is the only command that uses the network, and nothing
else ever downloads one. Each file is checked against its SHA-256 before it
takes its place; an interrupted download resumes. `--from` copies the files from
a folder instead, under the same check. `fouine models remove <name>` deletes
them.

```sh
fouine models install ocr
```

---

## Settings

Settings live in the index, and every program reads them: the app, the command
line and `fouined`, which has neither a window nor a configuration file of its
own.

There are three sources, in this order, and the first one wins:

1. the environment variable, when the key declares one. It comes first on
   purpose: it lets you rescue a service that will not start, and force a value
   in a test without writing into anyone's database;
2. the settings table, written by `fouine config set` and by the settings
   window;
3. the default, which is what the code did before these settings existed, so a
   new database behaves exactly as before.

`fouine config list` shows where each value comes from: `[default]`,
`[settings]`, `[environment]`. A value from `[environment]` cannot be changed by
`set` while the variable is set, and `set` prints a warning about it.

### `fouine config list [--json]`

Every key, its effective value, where it comes from, the default and the
matching environment variable.

```
$ fouine config list
ocr.languages                fr-FR,en-US  [default]
      Languages spoken in recordings, in order of preference (BCP-47 codes, separated by commas): those of the speech model, ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh.
      default fr-FR,en-US · variable FOUINE_OCR_LANGUAGES (takes priority over this table)
…
```

### `fouine config get <key> [--json]`

The effective value, alone on standard output (its origin goes to standard
error), so it can be used in a script: `$(fouine config get agent.pollSeconds)`.

### `fouine config set <key> <value>`

Validates, normalises, writes. An integer out of bounds is clamped, and the
value kept is shown, rather than refused; an unreadable value or an unknown key
exits with code 64 and the list of valid keys.

```
$ fouine config set ocr.jobs 99
ocr.jobs = 4 (99 is outside 1–4)
```

Two kinds of value are refused with 64, and nothing is written, because they
would name nothing on this machine: a `roots.pinned` whose identifier matches no
folder (the message lists the folders), and an `ocr.languages` that contains a
language the speech model does not know: Cohere Transcribe 2 hears ar, de, el,
en, es, fr, it, ja, ko, nl, pl, pt, vi and zh (scans do not depend on it); on
macOS, the languages Vision reads are accepted too (cs, da, id, ms, nb, ro, ru,
sv, th, tr, uk). The
language is checked at `set`, not at the next recognition pass, which may come
days later, and what is kept is the canonical form, so "fr-fr" typed by hand
becomes "fr-FR".

```
$ fouine config set ocr.languages ru-RU ; echo $?
fouine: language(s) unknown to the speech model: ru-RU — choose among ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh (nothing was written)
64
```

### `fouine config reset <key>`

Erases the row: the value goes back to the default (or to the environment).

### The keys

| Key | Type | Default | Environment variable |
|---|---|---:|---|
| `ocr.languages` | BCP-47 list | `fr-FR,en-US` | `FOUINE_OCR_LANGUAGES` |
| `ocr.jobs` | 1–4 | 4 | `FOUINE_OCR_JOBS` |
| `extract.jobs` | 1–8 | 4 | `FOUINE_EXTRACT_JOBS` |
| `extract.images` | boolean | `true` | `FOUINE_EXTRACT_IMAGES` |
| `extract.media` | boolean | `true` | `FOUINE_EXTRACT_MEDIA` |
| `extract.transcribe` | boolean | `true` | `FOUINE_EXTRACT_TRANSCRIBE` |
| `transcribe.max_minutes` | 1–600 | 120 | `FOUINE_TRANSCRIBE_MAX_MINUTES` |
| `agent.extractJobs` | 1–4 | 2 | `FOUINE_AGENT_JOBS` |
| `agent.ocrBudgetMinutes` | 1–120 | 10 | `FOUINE_AGENT_OCR_BUDGET_MINUTES` |
| `agent.pollSeconds` | 5–3600 | 60 | `FOUINE_AGENT_POLL_SECONDS` |
| `agent.requireAC` | boolean | `true` | `FOUINE_AGENT_REQUIRE_AC` |
| `agent.pauseOnLowPower` | boolean | `true` | `FOUINE_AGENT_PAUSE_LOW_POWER` |
| `agent.pauseOnThermal` | boolean | `true` | `FOUINE_AGENT_PAUSE_ON_THERMAL` |
| `agent.pauseWhileInUse` | boolean | `true` | `FOUINE_AGENT_PAUSE_IN_USE` |
| `agent.transcribe` | boolean | `true` | `FOUINE_AGENT_TRANSCRIBE` |
| `roots.pinned` | identifiers | *(empty)* | `FOUINE_PINNED_ROOTS` |
| `notifications.onQueueDrained` | boolean | `false` | `FOUINE_NOTIFY_QUEUE_DRAINED` |
| `sources.notes` | boolean | `false` | `FOUINE_SOURCE_NOTES` |
| `sources.bear` | boolean | `false` | `FOUINE_SOURCE_BEAR` |
| `sources.anki` | boolean | `false` | `FOUINE_SOURCE_ANKI` |

A boolean accepts `true`/`false`, `1`/`0`, `yes`/`no` and `on`/`off`, in any
case, and nothing else.

`sources.anki` turns on copying Anki flashcards into Fouine's folder
(`sources.notes` and `sources.bear` name two macOS applications, and cannot be
turned on elsewhere). They are off by default. Writing them by hand with `config
set` works but copies nothing right away: the copy happens at the start of the
next indexing pass, whereas the `enable` subcommand copies immediately.

`extract.images` turns on indexing standalone images: the nineteen extensions
listed in [formats](formats.md). It is on by default. When on, each
valid image counts as a page (a multi-page TIFF counts as many as it holds) and
enters the recognition queue. Two thresholds keep interface graphics out, with
two distinct reasons: files under 8 KiB (`image file below the OCR weight
floor`) and those whose shorter side is under 300 px (`image below the OCR size
floor`) are skipped cleanly. **`fouine config set extract.images false` removes
nothing from the index**: the next pass stops adding images, and the ones already
indexed stay with their recognised text.

`extract.media` turns on indexing audio and video, twelve audio extensions and
seven video ones. It is on by default; turn it off if a watched
folder holds a music library, since 20 000 tracks are not a set of documents.
When on, each recording gives one metadata page (title, artist, album, author,
description, comment, lyrics, date, duration, chapters) of origin `native`. A
recording with no tag at all and no transcription is skipped cleanly (`no
metadata`; with transcription on, the reason takes a parenthesised form: `(no
audio track)`, `(longer than N min)`, `(unknown duration)`, `(no speech)` for less than three seconds). The
`mkv`, `avi`, `wmv` and `webm` containers that Fouine cannot describe itself go through `ffprobe` when it is
installed (`/usr/bin`, `/usr/local/bin`, `/bin`, or `FOUINE_FFPROBE`);
without it, `docs.err` says `ffmpeg is missing`, and the crawl
retries as soon as the tool is there.

`extract.transcribe` writes down the speech of media files on this machine;
nothing is sent anywhere. It is on by default, and does nothing without `extract.media`. Music is never written
down: files in the Music folder (`XDG_MUSIC_DIR`, else `~/Music`), and tracks
whose tags name an album or an artist, unless their genre says podcast,
audiobook or speech (an `.m4b` is an audiobook); their note says `not
transcribed: music…`. Each ten-minute window
becomes a page of origin `transcript`, in paragraphs headed by their `[mm:ss]`
timestamp. The speech model (`fouine models install speech`) recognises the
language of each recording by itself. Count roughly a fortieth of the length of
the recording on a graphics card.

`transcribe.max_minutes` (1 to 600, 120 by default) limits that effort: beyond
it, only the metadata is indexed.

`ocr.languages` concerns recordings only: the reader of scans knows every
script at once. On macOS it is the other way round: Vision reads a scan in the
languages of this list, the first ones first, and only those (`fr` and `fr-CA`
stand for `fr-FR`; a language this version of macOS does not read is left out,
and French and English serve when none is left).

`ocr.jobs` and `extract.jobs` are the default of `--jobs` when the option is
absent; the command-line option takes precedence.

`roots.pinned` puts the pages of the named folders at priority 0, ahead of the
rest of the queue. `set` and `reset` also re-prioritise the pages already
queued, under the write lock (measured: 21 730 pages in 0.18 s). It is the only
`config` subcommand that can fail with code 3 because another program is writing; the
setting itself is already recorded, and the next indexing pass applies it.

`agent.pauseOnThermal` covers both thermal conditions, since they mean the same
thing: the machine is hot.

`agent.pauseWhileInUse` (on by default) keeps the recognition of `fouined` for when nobody
uses the computer, as the compositor tells it (two minutes without keyboard or mouse, no video
playing), and when the machine is not busy (load under one per processor). `agent.transcribe` (on
by default) lets `fouined` write down recordings too, music aside. `fouine ocr` does both whatever
these say.

```sh
fouine config set agent.ocrBudgetMinutes 30
```

---

## Notes from other applications

`fouine sources` copies the flashcards of Anki as Markdown files into `sources/<App>/`, next to the index. That
folder becomes an ordinary indexed folder ("Anki"), walked and
indexed by the usual pass: there is no second indexing path, and nothing special
at search time. The applications' own databases are never written.

Anki keeps its newest cards in its write-ahead log for as long as it stays open,
so Fouine first copies the collection and its log into a private temporary
folder, then reads the copy. Nothing is ever written next to the collection, and
Anki can stay open. Every profile of the `Anki2` folder is read: `$ANKI_BASE`
when it is set, otherwise `~/.local/share/Anki2`, or the Flatpak one
(`~/.var/app/net.ankiweb.Anki/data/Anki2`), whichever was used last. A deck becomes one Markdown file, and
each note one page of it, so a search result points at a card. Decks nested
with `::` become folders (`Chimie::Organique` → `Anki/Chimie/Organique.md`), and
a deck of more than 2 000 notes is split into `Deck.md`, `Deck (2).md`, and so
on. The text of each field is copied, with cloze deletions resolved to their
answer. Hints, field names, tags, sounds and image-occlusion masks are not.
Pictures are named in the file, one `<!-- fouine-image: name -->` line each, so
that a preview can show them from Anki's `collection.media`. Those lines are
removed from the indexed text, and no text recognition runs on the pictures. A
note with no text (a picture alone) has nothing to search and is left out.

Apple Notes and Bear are macOS applications: here they are listed as not
available, and cannot be turned on.

Notion and Craft cannot be read locally in a reliable way: export your pages as
Markdown or HTML and add the export folder with `fouine root add`.

### `fouine sources list [--json]`

Each source: available on this system or not, installed or not, on or off,
access denied where that applies, and the number of notes currently copied
(counted on disk, since a marker in the database could be wrong). For Anki,
`notes` counts the notes across all deck files, and `store` is the `Anki2`
folder that holds the profiles. `fouine sources` alone is the same list.

```json
{ "sources": [ { "id": "anki", "name": "Anki", "enabled": true, "available": true,
                 "present": true, "access_denied": false, "notes": 128,
                 "store": "/home/basedpolymer/.local/share/Anki2" } ] }
```

### `fouine sources enable <notes|bear|anki>`

Checks access, then writes the key (`sources.notes`, `sources.bear`,
`sources.anki`) and copies the notes straight away, so the effect is visible at
once. Run an indexing pass afterwards so that the written files enter the index
(`fouined` does it by itself when it runs).

The order matters. An application that is absent, unavailable on this system,
or that cannot be read, leaves the setting unchanged, and the command says so:

```
$ fouine sources enable anki ; echo $?
fouine: Anki: not installed on this computer (nothing to read). Setting left unchanged.
1
```

### `fouine sources disable <notes|bear|anki>`

Turns the key off, removes the folder with its index and deletes the copies, so
nothing of the notes is left behind.

### `fouine sources sync`

Copies the notes of the enabled sources again. The indexing pass already does
this before it walks the folders; this subcommand forces it without waiting. It
prints one line per source; Anki counts decks rather than notes:

```
Anki: 42 deck(s) copied (3 written, 0 removed, 0 skipped)
```

It exits with 0 when everything went well, and with 1 when a source could not be
read (access denied, unknown schema), with a message that says what to do. An
unknown source name exits with 64.

```sh
fouine sources enable anki && fouine index
```

---

## Searching

### `fouine search <query> [options]`

```
$ fouine search electrolyse --limit 3 | cat
196 pages in 52 documents (17 ms)
[851] /home/basedpolymer/Documents/Cours/Électrochimie — notes de cours.pdf (324 p.)
  p.28 100% …«Électrolyse» de la saumure / «électrolyse» de l'eau en milieu acide…
[782] /home/basedpolymer/Livres/Chimie/Traité de chimie générale.pdf (1053 p.)
  p.390 95% …Sous quelle forme le métal se dépose-t-il en fin d'«électrolyse» ?… [ocr]
[780] /home/basedpolymer/Livres/Chimie/Précis d'électrochimie.pdf (800 p.)
  p.340 73% …la voie électrochimique est alors la seule possible. • «Électrolyse»…
more: --offset 3
```

This is the plain form, the one a script or an assistant reads. In a terminal
the first line carries the sign (`~~(__°>___  196 pages, 52 documents, 17 ms`),
the words found are highlighted instead of marked, and snippets are folded:
see [in a terminal](#in-a-terminal).

Pages come grouped under their document: `[doc_id] path (N p.)`, then one line
per page with its relevance and its snippet. The page line says `(slide 12)`,
`(picture 117 in the file)` or `(at 12:40)` when that is what to cite rather
than the page, and `[ocr]`, `[transcript]`, `[partial]` or `[close spelling:
…]` when the text is not native or not an exact match. `fouine read <doc_id>
<page>` reads a page.

**For an AI agent, this text is the most compact form**: each path is written
once, and nothing is repeated. `--json` is meant for programs; it is compact
(one line) when the output is not a terminal, and indented otherwise.

| Option | Effect |
|---|---|
| `--limit N` | pages returned (10 by default) |
| `--offset N` | pages skipped (0 by default) |
| `--facet <doc_year\|modified_year\|folder\|ext\|source\|lang>` | compute a facet and its counts |
| `--in <doc_id>` | restrict to this document; repeatable |
| `--lang <code>` | restrict to documents in this language (ISO 639-1, `und` = undetermined); repeatable |
| `--since <YYYY-MM-DD>` | restrict to documents modified on or after this date |
| `--source <native\|ocr\|transcript>` | restrict to pages whose text has this origin |
| `--names N` | also return up to N files found by their name, that Fouine does not read (`files` in the JSON) |
| `--json` | JSON output, for programs (compact when not printed to a terminal) |
| `--snippet-words N` | words in each snippet, 8 to 64 (24 by default) |
| `--raw-fts` | bypass the query parser: the string goes to FTS5 as it is, with no morphology and in bm25 order |
| `--fuzzy <off\|auto\|on>` | fuzzy search (`auto` by default) |
| `--fuzzy-scope <ocr\|all>` | scope of fuzzy search (`ocr` by default) |
| `--mark <guillemets\|brackets\|asterisks\|none>` | what surrounds the matched words in a snippet (`guillemets` by default; in a terminal, the highlight alone unless you ask for marks) |
| `--no-rerank` | keep the order bm25 gives: do not read the best pages again ([what moves a page up](search.md#2-what-moves-a-page-up), calibration) |
| `--no-bilingual` | only the words as typed: do not also search known terms in the other language, French or English ([searching](search.md#french-and-english)) |
| `--no-morphology` | search the words as typed, without singular and plural (calibration) |
| `--no-diversity` | do not demote the fourth and later pages of the same document (calibration) |
| `--no-quorum` | require every word even when few pages carry them all (calibration) |

The query syntax is described in [searching](search.md). The `dossier:`, `ext:`,
`pres:`, `nom:`, `texte:` and `chemin:` prefixes belong to the query language:
they are typed as they are, not translated, and `folder:`, `near:`, `name:`,
`body:` and `path:` are their English names. Both spellings are part of the
language, whatever language the system is in.

| Filter | What it does |
|---|---|
| `chemin:Offres` / `path:Offers` | the whole path of the document contains this, folders included, case and accents ignored; alone, it lists the matching documents |
| `-ext:md` | exclude an extension |
| `-dossier:Cours` / `-folder:Courses` | exclude a folder, by its label |
| `-nom:draft` / `-name:draft` | exclude documents whose **name** matches |
| `-chemin:Archive` / `-path:Archive` | exclude documents whose path contains this |

Every filter that selects documents can be excluded, and nothing else can. The
four above drop whole documents, like `-word`, and an unknown label in
`-dossier:` is refused (exit 64) with the same message as `dossier:`. `pres:`
and `texte:` have no negative form: proximity is not a set of documents, and the
negative of `texte:word` is `-word`. Writing one is refused (exit 64) with the
list of filters that can be excluded, and so is any other `-word:value`, exactly
like its positive form. An unknown negative filter therefore never becomes a
silent exclusion of a phrase such as "type pdf".

A query that starts with a `-` has to come after `--`, as with any command-line
tool: `fouine search -- '-ext:md nitrogen'`, or simply put a word first. Options
go before the `--` (`fouine search --json -- '-ext:md nitrogen'`); everything
after it is the query. Without it, the argument parser reads the query as an
unknown option and refuses it (exit 64), and the error message prints the form
that works:

```
$ fouine search -type:pdf reactor
error: unexpected argument '-t' found
…
fouine: hint — a query that starts with “-” is read as an option; put it after “--” (options before it): fouine search -- '-type:pdf reactor'
```

Accents can be typed or pasted: a path copied from `ls` carries them decomposed,
and both forms count the same, in `--path-contains` and in the query language.

```sh
fouine search 'enthalpy' --lang en --since 2024-01-01 --facet lang
```

`--lang` and `--since` are real filters, like `folder:` and `ext:`: they enter
the query and the announced totals follow them. The language is the one detected at indexing; documents too short or
too mixed have none, and you select them with `--lang und`. The date of
`--since` means the start of the day, in local time, and a malformed date is an
argument error (exit 64) rather than an unbounded search.

`--source` is a real filter too, and the only one that applies to the page
rather than the document: origins are stored per page, and a PDF whose text
layer is missing on a few plates is common. It takes one value only, since
asking for all three filters nothing. A page with no recorded origin counts as
typed text.

**`--facet doc_year` is the year the document carries, and it comes first
because it is the one people want.** `--facet modified_year` counts the years of
the file's last modification, so a book from 2003 copied onto the disk in 2024
falls under 2024. `doc_year` counts the date read from the document's own
metadata: PDF `CreationDate`, EPUB `dc:date`, office `dcterms:created`, EXIF
`DateTimeOriginal`, an email's `Date:` header. Documents that have none are left
out of the line.

```
$ fouine search 'energy' --facet doc_year --limit 1 | tail -2
facet doc_year: 2013 3490 · 2011 2803 · 2016 2008
more: --offset 1
```

The date written in the file name ("… crystallography (2003).pdf") is not read.
It is not metadata, and reading it would mean guessing what a number in brackets
means.

The ranking bonuses are disarmed automatically when a query matches at least
50 000 pages (the approximate-count threshold): the exact-phrase check would cost
seconds there, and nobody could judge the order of the top ten anyway. The
typed-form bonus also exists only where morphology actually inflected a word, so
`--no-morphology` and `--raw-fts` turn it off too.

A query the parser refuses (a prefix under four letters, an exclusion alone, an
empty query, a bare FTS5 keyword, a filter that does not exist, a folder label
that does not exist) is an argument error: exit 64, with the usage, like a
missing argument.

```
$ fouine search 'type:pdf nitrogen' ; echo $?
error: “type:” is not a filter — filters are dossier:/folder:, ext:, pres:/near:, nom:/name:, texte:/body:, chemin:/path:

Usage: fouine search [OPTIONS] <QUERY>

For more information, try '--help'.
64

$ fouine search 'folder:Cour enthalpy' ; echo $?
fouine: unknown folder “Cour” — yours are: Cours, Livres
64
```

The other filters follow the same rule. An unknown value in `--lang` or `--in`
is refused with exit 64 and the list of what exists, in the same words as the
assistant server, because a model often reads them; otherwise the search would
return zero results, which looks exactly like a corpus with nothing on the
subject. One unknown value is enough, even next to a valid one; `und` is always
accepted; and an index with no detected language at all refuses nothing.

```
$ fouine search nitrogen --lang xx ; echo $?
fouine: unknown language “xx” — languages in this index: en, fr, und
64
```

`--mark` chooses what surrounds the matched words in a snippet: `«…»` by default
(in a terminal the words are highlighted, and marked only on request),
`[ … ]`, `** … **` or nothing. Pick another one when the documents themselves
use `«…»`: a French corpus quotes that way, and the highlight then cannot be told
apart from a quotation. The four values are those of the assistant server's
`marks`.

When the exact search returns nothing, the query runs once more, tolerating typos
across all documents, and the output says so in a `note:` line (the `note` key
in JSON): `No exact match — showing close spellings from every document.` The
JSON then carries `fuzzy_fallback: true` (absent otherwise), and each result keeps its
`fuzzy_distance`. The normal path pays nothing. The fallback does not happen with
`--fuzzy off`, with `--raw-fts`, or beyond the first slice.

**The quorum loosens the AND on all the words** when fewer than 50 pages carry them
all: with at least three words that matter, 60 % of them are enough, and the output
notes: `Few pages carry every word — also showing pages that carry most of them.` The
JSON then carries `quorum: true`. A phrase, a `pres:`, a `*` prefix, an exclusion, a
`nom:` filter and a query restricted to one origin stay strict; a folder, an extension,
a language or a date do not disarm it. Linking words ("of", "how", "dans") are never
required, quorum or not. `--no-quorum` disarms it; the details are in
[searching](search.md#2-what-moves-a-page-up).
The `why` of a result from the loosened pass reads `partial`, never `exact`: the
page does not contain every word.

Some results carry a close spelling without any fallback. In `auto` mode, the
query is widened inside the ordinary pass as soon as the exact search matches
fewer than 20 pages, and `fuzzy_fallback` does not cover that, since it only
reports the second run. The JSON carries `fuzzy_expanded: true` whenever a result
shown has a `fuzzy_distance` above zero, and the output notes: `some results
carry a close spelling of your word, not the word itself — see why.found`. Each
result's `why` names the spelling that was found, and its line in the text
output says `[close spelling: …]`. Across
every document, the tolerated distance is 1 from 6 to 8 letters and 2 from 9; on
scanned pages it stays 2, where the mistakes come from recognition.

**Known terms are searched in the other language too**, French or English. The
output says so (`also searched: glass transition`), and so does the JSON:
`also_searched` lists each term (`typed`) and its translations (`also`); a page found
that way has a `why` of kind `translated`, with `typed` and `found`. `--no-bilingual`
disarms it. See [French and English](search.md#french-and-english).

A page that is a table of contents, an index or a keyword list carries
`table_of_contents: true` in its `why` object. The ranking moves such pages down.

Documents found by their file name come out on their own line. `fouine search
RAPPORT2024` would otherwise return seven unrelated pages while three files are
called `RAPPORT2024__Analyse_BP_LIVRABLE_…`. They are documents rather than
pages, so they change neither `total_pages`, nor `total_docs`, nor the order of
the results. There are five at most, only when a word of the query has at least
three characters, and the `folder:`, `ext:` and `--in` filters apply to them.

```
$ fouine search RAPPORT2024 --limit 5
7 pages in 7 documents (12 ms)
file names that match:
[412] /home/basedpolymer/Projets/RAPPORT2024__Analyse_BP_LIVRABLE.brut.md (3 p.)
[413] /home/basedpolymer/Projets/RAPPORT2024__Analyse_BP_LIVRABLE.md (3 p.)
[414] /home/basedpolymer/Projets/RAPPORT2024__Analyse_BP_LIVRABLE.pdf (12 p.)
pages:
…
```

**The JSON** is the same object as the assistant server's `fouine_search`
returns, with `next_offset` instead of a cursor and `elapsed_ms`. An absent
field has its ordinary value:

```json
{"total_pages": 196, "total_docs": 52, "elapsed_ms": 17.27,
 "hits": [{"doc_id": 851, "page": 28, "relevance_pct": 100, "snippet": "…"},
          {"doc_id": 782, "page": 390, "relevance_pct": 95, "snippet": "…",
           "source": "ocr"}],
 "documents": {"851": {"path": "/home/basedpolymer/Documents/Cours/Électrochimie — notes de cours.pdf", "pages": 324},
               "782": {"path": "/home/basedpolymer/Livres/Chimie/Traité de chimie générale.pdf", "pages": 1053}},
 "next_offset": 2}
```

- Each hit carries `doc_id`, `page`, `snippet` and `relevance_pct`, and, only
  when they apply, `page_label`, `chapter`, `slide`, `embedded_image`,
  `time_seconds`, `source` (`ocr` or `transcript`), `fuzzy_distance` and `why`.
- `documents` gives each document once, keyed by `doc_id`: its absolute `path`
  and its number of `pages`, and `copies` (the documents with the same text,
  whose pages are not repeated). When its volume is not mounted, `path` is the path
  inside the volume and `unmounted: true` says so.
- At the top level, only when they apply: `note` (advice, notes separated by
  "·"), `quorum`, `fuzzy_fallback`, `fuzzy_expanded`, `also_searched`, `name_matches` (the ids of
  the documents whose file name matches; their paths are in `documents`),
  `totals_approximate`, `facets` (with `--facet`) and `next_offset`.
- Beyond 50 000 matched pages, the totals are capped and `totals_approximate:
  true` is present; the text output then says "more than …" and adds the note
  `very common word — add a second word to narrow the search`.

`relevance_pct` is the percentage the text output prints: this hit's score as a
share of the best-scoring hit of this reply, 0 to 100. It is relative, never
absolute, and it cannot be compared from one query to the next: 100 means
"nothing here scores higher", not "the answer".

Three keys say what a page really is. `slide` is the slide number for a `.pptx`
or `.odp`: cite the slide, not the page, because the pictures embedded in the
file are pages too, and they come after the slides. `embedded_image` is the rank
of the picture when the page *is* one of them. `time_seconds` is where the
excerpt sits in a recording, in seconds from the start, for a transcribed page
only: a page covers ten minutes of speech, so "page 1" of a two-hour video is
useless as a reference. The moment is read from the timestamp that precedes the
matched word, or else from the start of the page.

`why` appears when the page does not carry the exact words: `kind` is `partial`
(the page contains only some of them, as every result of a quorum pass;
`terms_found` lists what the snippet shows) or `fuzzy` (a close spelling:
`typed`, `found`, `distance`). It is computed on the snippet rather than on the
page read again: it costs nothing, and the snippet is what the caller has in
front of them. Hence one rule: it never concludes that a word is missing.
`terms_missing` comes only from the app, which reads the whole page.

### `fouine list [options]`

Browses the index without searching for a word. It answers "what exactly is in
the index?": `fouine search ""` answers "empty query", and no other command
returns the list of documents.

| Option | Effect |
|---|---|
| `--folder <label>` | one folder, by its label (`fouine root list`); an unknown label is refused with 64 and the list of the real ones |
| `--ext <ext>` | extension, without the dot |
| `--path-contains <fragment>` | a path fragment, matched literally (`%` and `_` are not wildcards) |
| `--state <indexed\|failed\|skipped\|pending>` | keep only these states; repeatable (`--state failed --state skipped` returns exactly what `status --unreadable` returns). Without the option: every state |
| `--order <path\|pages\|recent>` | `recent` = most recently modified first (default), `path` = alphabetical, `pages` = longest first |
| `--limit N` | documents per page (20 by default, 500 at most; beyond that, 64) |
| `--offset N` | skip the first N (paging) |
| `--json` | JSON output, for programs (compact when not printed to a terminal) |

`fouine list` is read-only: it never opens the database for writing, never
creates a missing index (it refuses with 3) and never takes the write lock, so it
works during an indexing pass.

```
$ fouine list --folder Livres --order pages --limit 3
[1290] /home/basedpolymer/Livres/Chimie/Traité de chimie minérale.pdf · 1376 p. · modified 2024-11-03
[1301] /home/basedpolymer/Livres/Physique/Cours de mécanique.pdf · 224 p. · modified 2025-02-14 · dated 1976-01-01
[1488] /home/basedpolymer/Livres/Notes/notes.txt · 3 p. · modified 2026-09-01 · pending
3 of 1527 documents — more: --offset 3
```

The lines are those of the assistant server's `fouine_list_documents`. The date
after the page count is the file's. When the document carries a date of its own,
it is added (`dated 2003-04-12`), and nothing appears otherwise, because most
formats carry no date. The state is written only when it is not `indexed`, the
normal case, so that the few lines that differ stand out, and a failure is
followed by its reason: `failed: encrypted PDF`.

In `--json`, the keys are those of `fouine_list_documents`, so a script written
for the assistant reads the CLI without changes: `documents` and `total`, plus
`next_offset` when more documents follow. Each document carries `doc_id`,
`path` (absolute), `pages` and `modified` (`YYYY-MM-DD`, UTC), and, only when
they apply, `unmounted`, `doc_date`, `ocr_pages`, `state` and `error`.
`ocr_pages` counts the pages whose text was read from the image, which is what
tells a scan from a typed document; a page transcribed from speech does not
count there, since it has its own origin.

### `fouine read <doc_id> <page> [options]`

Prints the indexed text of one page: what Fouine extracted or recognised, not the
original file. After a search, it answers "now what does this page say?": the
`doc_id` is the number in brackets in `fouine search` or `fouine list`, and the
page follows `p.` on the line of the hit.

| Option | Effect |
|---|---|
| `--max-chars N` | characters read from this page and from each context page (**4000** by default, 200 to 40000) |
| `--offset N` | start reading this many characters in (paging inside a long page) |
| `--context N` | also read N pages before and after (0 to **2**) |
| `--json` | JSON output |

Like `list`, it is read-only: it never creates an index and never takes the write
lock. It shares its implementation with the assistant's `fouine_read_page`, so
the two cannot diverge: same header line, same keys in `--json` (`doc_id`,
`page`, `page_count`, `text`, and, only when they apply, `page_label`, `slide`,
`embedded_image`, `time_seconds`, `source`, `ocr_confidence`, `note`,
`next_offset` and `total_chars` for a page cut short, and `context` when
requested).

**Read the header before citing a page**: it gives the real meaning of "page
N". Page 170 of a slide deck is often the 117th picture embedded in it; page 12
of a book is printed "xi"; page 2 of a recording starts ten minutes in. The
header then says `picture 117 in the file`, `printed "xi"` or `at 10:02`.

`page_label` is the number printed on the page when it differs from its rank:
`"xi"` for page 12 of a book with roman front matter. It is absent when the two
agree, for anything but a PDF, and for a book whose number appears only in the
running head (no `/PageLabels` in the file), so the rank is never passed off as
a printed number. It is stored when the PDF is read, so `fouine search` carries
it too, and `fouine read` never opens the file.

```
$ fouine read 1259 12
[1259] catalyse — partie 3.pptx · p.12/202 · slide 12
Heterogeneous catalysis: the reaction takes place at the surface…
(3180 characters left: --offset 4000)
```

A page that exists but has no indexed text is a success with an empty text and a
`note`: it is an image waiting for recognition, not a missing page. A page the
document does not have, or an unknown `doc_id`, is a usage error (exit 64), and
the message gives the real number of pages of the document.

### `fouine names <words> [--limit N] [--json]`

Finds files and folders by their name, on the whole computer, whether Fouine reads
them or not. Words come in any order, case and accents do not matter, `foo bar` finds
`foo_bar`, and a word may come from a folder that contains the file. Under three answers,
close spellings are added, marked `approximate`. Keys and passwords are never listed: neither
the files (`id_rsa`, `.pem`, `.kdbx`, a `.key` that is not a Keynote presentation…) nor what
folders of keys, passwords and browser profiles hold.

```json
{"files": [{"path": "/home/basedpolymer/Papiers/Facture_gaz 2025.pdf", "name": "Facture_gaz 2025.pdf", "folder": "/home/basedpolymer/Papiers",
            "is_dir": false, "size": 81234, "modified": "2025-03-02"}],
 "entries": 705000, "age_seconds": 120, "elapsed_ms": 2.4}
```

`approximate: true` is present only when it
applies. `--limit` goes from 1 to 1000 (20 by default).

The list is a file next to the index (`fouine.names`, mode 0600). `fouined` keeps it up to date;
without it, `fouine names --update` walks the disks again, in one to a few seconds (1.5
million entries: 1.2 s, 7 s while the machine is busy; 340 MB at most, given back). A file deleted
since the last walk is never returned; a new one waits for the next walk. With no list yet:
exit 3.

`fouine search --names N` adds to a search up to N of these files, those the index does not
hold: `files`, same shape, in the JSON.

### `fouine open <doc_id|path|link> [--page N] [--time S] [--folder] [--print]`

Opens a document and returns at once. `--page` and `--time` are honoured when the default
program for this file can start there: Okular, Evince, Papers, Xreader, Atril, Zathura, Sioyek, the
browsers for a PDF, mpv and VLC for a recording. The program is started the way its `.desktop`
file says, so a reader installed with Flatpak gets the page too. Any other program opens the
document at its beginning. `--folder` shows the document in the file manager
(`org.freedesktop.FileManager1`), or opens its folder when none answers; `--print` shows the
command, one word a line, and opens nothing.

A `fouine://open?path=…&page=…` link opens its document the same way (the options win over the
link); a `fouine://search?q=…` link starts the application with that search. The package registers
`fouine open` as the handler of these links.

### `fouine daemon [status [--json] | stop | install [--print] | uninstall]`

`fouined` keeps the index up to date on its own ([`demon.md`](demon.md), in French). While it runs,
`index`, `crawl`, `extract`, `root add`, `root remove` and `root ignore` hand it the work and
report what it did, with the same output and the same exit codes; `--jobs` and
`--budget-minutes` are then ignored, and the command says so.

`install` writes `~/.config/systemd/user/fouined.service` for the `fouined` that sits next to
`fouine`, and starts it with your session; `FOUINE_DB` and `FOUINE_PDFIUM`, when set, are written into
it. When the package already installed that unit for the same program, `install` only enables it.
`--print` only shows the file. `stop` ends the pass under way, not the service. Its log is
`~/.local/state/fouine/fouine.log`.

On a Mac, the service is a launchd agent, `~/Library/LaunchAgents/io.github.basedpolymer.fouined.plist`, started
at once and with your session, and again if it crashes; the file also carries `HOME` and
`XDG_RUNTIME_DIR` when set. The log is `~/Library/Logs/io.github.basedpolymer.fouine/fouine.log`. To start it by
hand: `launchctl kickstart gui/$(id -u)/io.github.basedpolymer.fouined` (`-k` restarts it).

`status --json` is `{"running": …, "installed": …, "state": {…}}`; `state`, present when it runs,
is described in `demon.md`. `status`, `fouine status` and `doctor` give it half a second to answer:
past that, `"answering": false`, and `fouine status` shows what it last wrote in the index.

## Diagnosis

### `fouine status [--json] [--unreadable]`

State of the index: documents, pages, size of the database, length of the
recognition queue, folders and their state. Folders whose scanned pages are read
first are marked with a `★`.

It also gives:

- the state of the background service: what `fouined` answers when it runs,
  otherwise what it last left in the index:
  phase (`idle`, `walking the folders`, `extracting text`, `text recognition
  (OCR)`, `waiting`, `stopped`), current document or waiting condition,
  progress, pid, and how long the status has not changed. A status whose
  process has disappeared, or which has not changed for five minutes, is marked
  **PROCESS GONE** or **STALE STATUS**, because a progress bar frozen for two
  days would mislead more than it informs. In JSON, `agent.alive` says whether
  the process still exists;
- the list of the computer's file names (`fouine names`), and its date;
- the effective settings and where they come from (see `fouine config`).

```
$ fouine status | cat
documents   total 1 · extracted 1 · failed 0 · skipped 0 · waiting 0 · language unknown 0
pages       indexed 1 · native 1 · ocr 0 · transcript 0
OCR pages   doubtful 0 (0 < conf < 0.6) · no recognised line 0
OCR queue   0 page(s)
database    274992 bytes (275 kB · 5.0 KiB/page) — /home/basedpolymer/.local/share/fouine/fouine.db
agent       no report published yet — run `fouine doctor` to check background agent status
names       705000 · listed on 2026-12-18
roots:
  [1] Cours  /home/basedpolymer/Documents/Cours
        enabled=true mounted=true readable=true
effective settings (`fouine config list` for the details):
  ocr.languages                fr-FR,en-US  [default]
  …
```

In a terminal a first line gives the state in one sign: `~~(__-> z z  the index
is up to date`, `~~(__°>  8 page(s) in the OCR queue`, or `~~/\_°>` with the
gauge while `fouined` is working.

In JSON, the agent and the settings are the keys `agent` and `settings`; every
other key is unchanged, and the `phase` key carries the stable identifier
(`idle`, `crawl`, `extract`, `ocr`, `waiting`, `stopped`) rather than the
sentence. The agent reports what it is doing as a language-neutral token
(`starting`, `queue-drained`, `pages-queued(20226)`, `pages-left(315)`,
`signal-received(SIGTERM)`, `document(Course.pdf)`): the text output renders it
in English, and the JSON keeps the token in `agent.detail`, which is what a
script compares, and adds `agent.detail_text`, its English reading. An unknown
token, written by an agent of another version, is passed through in both.

JSON also carries `db_bytes`, `bytes_per_page`, `db_path` (the index actually
read) and `docs_without_language`, the number of documents whose language is
still to be determined. The text output shows that number at the end of the
`documents` line ("language unknown 3"). It goes down by itself, 300 documents
per indexing pass, and `fouine maintain --detect-languages` brings it to zero at
once.

`write_lock` has exactly the shape `doctor --json` uses: `status`
(`free`/`held`/`stale`), `held`, `probe` (the fact, `free` or `held`) and, when a
holder is known, `role`, `pid`, `since`. `status`, `doctor` and the assistant
server's `fouine_status` describe the write lock the same way because they share
one constructor. It is a probe: `status` never takes the lock.

#### The `database` line, and the disk it lives on

The `database` line gives the size of the index, in bytes and in decimal units, and what one page costs on THIS index (about
5 KiB on a collection of books, 8 KiB on a collection of letters). There is no
size limit: an index grows with what you give it.

What can get in the way is a disk filling up. When the disk that holds the
index has less than 5 GB free, a `disk` line follows, with the same thresholds
as the app:

```
database    2833777480 bytes (2.83 GB · 5.8 KiB/page) — /home/basedpolymer/.local/share/fouine/fouine.db
disk        3.2 GB left on the index's disk; the index uses 2.83 GB
```

Under 1 GB, the sentence says what to do: free up some space, remove folders
you no longer need, or run `fouine maintain --vacuum` to give back the space
the index no longer uses. Nothing stops either way.

In JSON, the object `disk_space` is always present (`null` when the volume does
not answer):

| key | value |
|---|---|
| `free_bytes` | free space on the index's disk |
| `level` | `ok` (5 GB or more), `low` (under 5 GB), `tight` (under 1 GB) |

#### `--unreadable`: which documents were not read

`status` shows counts such as `failed 2 · skipped 2`; `--unreadable` lists the
documents behind them, one line per document, `path · extension · reason`, 500 at
most, then "… and N more".

```
$ fouine status --unreadable
…
documents not read (3):
  Livres/scan-abîmé.pdf · pdf · PDF is encrypted (password protected)
  Notes/notes.xyz · xyz · skipped (no extractor for this format)
  … and 1 more (`fouine status --unreadable --json` lists them all)
```

In JSON, two keys are present only with the option: `unreadable`, an array of
`{path, ext, reason, status, doc_id}` (`status` uses the same vocabulary as
`fouine_list_documents`: `failed`, `skipped`), every document and not only the
first 500, and `unreadable_total`, the real count. Without the option, the
output of `status` is unchanged.

### `fouine doctor [--json] [--deep]`

Run it first when in doubt. It returns:

- the context tested: the CLI reads with the permissions of the user who runs
  it, like `fouined` (`context` in JSON);
- the path and size of the database, and the length of the recognition queue;
- the state of the write lock, probed without waiting: `free`, `held by <role>
  pid N since <date>` or `stale (…)`. A name left by a killed process answers
  `free`, and the file is cleaned up along the way; otherwise a recycled pid
  could keep "the index is being written" on screen forever. In JSON: the
  `write_lock` object. A `stale` lock does not invalidate `ok`;
- the PDF reader (PDFium), and the external tools whose absence leaves
  documents `skipped` without a word elsewhere: `bsdtar` (archives other than
  ZIP), `ffprobe` (audio and video), `ffmpeg` (speech, HEIC/AVIF/PSD pictures).
  They are looked for in `/usr/bin`, `/usr/local/bin` and `/bin`, then in
  `FOUINE_<TOOL>`, never in the inherited `PATH`. In JSON: `external_tools`
  (a path or `null` each) and `external_tools_guidance` when one is missing;
- the recognition programs and their models (`recognition`);
- the background service `fouined` ([`demon.md`](demon.md)): `running` with
  what it does, `installed, not running`, or `not installed`, with the command
  to type, and the last line it wrote in the journal (`journalctl --user -u
  fouined`; its log file on a Mac). When it runs but may not read a folder,
  `doctor` names it: on a Mac, the permissions of `fouined` are not those of
  your terminal. In JSON: `background_agent.unreadable_roots`. When it is not running and its last report in the index is more
  than an hour old, the line says for how long it has been silent: `— has not
  run since 2026-09-05T23:13:07+02:00 (3 d 10 h)`. In JSON: `background_agent`,
  with `registered`, `status` (`running`, `not_running`, `not_registered`),
  `guidance`, `last_run` and `idle_seconds` when silent, and `log_last_line`
  (always present, `null` with no journal). None of this sets `ok` to `false`:
  a computer where the service is off is not broken;
- on a Mac, whether this terminal has Full Disk Access (`full_disk_access` in
  JSON: `true`, `false`, or `null` when unknown). Asking shows no prompt;
- for each folder: mounted or not, and the effective read of a file. It
  opens a file rather than doing a `stat`.

`--deep` adds a thorough check of the database. It runs `PRAGMA quick_check`,
verifies the integrity of the FTS5 tables, reports the number and size of pages,
the fragmentation of the free list, the size of the write-ahead log, the
journalling mode, and the integrity of the document names. `--deep` publishes
`database.doc_names` (`docs`, `names`, `consistent`), the gap between the
documents and the table of their names. A gap deprives documents of their name
ranking bonus; it corrupts no result, so it does not set `ok` to `false`. The
fix is `fouine maintain --repair`.

`--deep` takes several minutes on a large index: 86 s measured on 2.2 GB with the
machine idle, 177 s on 2.15 GB with a compilation running alongside. The command
announces the expected duration before starting, each step announces itself, and
the final report gives its duration:

```
  step quick_check   : 79592.8 ms
  step docs_fts      : 8.9 ms
  step fts5_integrity: 91962.2 ms
  check duration     : 171565.7 ms
```

The two big steps take about the same time, `quick_check` reading the whole
database and the FTS5 check reading it again. In JSON, `database.steps` is the
list `{name, elapsed_ms}` in order of execution, and no progress line is written
in `--json` mode.

During the FTS5 check, `--deep` holds the write lock (role `cli`): the FTS5
integrity check is an `INSERT`, and SQLite opens a write transaction for its
whole duration; without the named lock, the agent or the app would hit
`SQLITE_BUSY` without knowing what was blocking them. If another process is
already writing, `--deep` exits with code 3 and names the holder, like `fouine
index`. Without `--deep`, `doctor` takes no lock at all.

```
$ fouine doctor
context tested : CLI — reads with the permissions of the user who runs it, like fouined
database       : /home/basedpolymer/.local/share/fouine/fouine.db (200808 bytes)
write lock     : free
OCR queue      : 0 page(s)
PDF reader     : available
bsdtar         : /usr/bin/bsdtar
ffprobe        : /usr/bin/ffprobe
ffmpeg         : /usr/bin/ffmpeg
scans          : available
speech         : no model installed (see `fouine models`)
background agent : not installed — `fouine daemon install` keeps the index up to date on its own

root [1] Cours
  path    /home/basedpolymer/Documents/Cours
  volume  75f6e680-… — mounted
  effective read of a file: OK
```

A `disk space` line is added after `database` only when the disk that holds the
index has less than 5 GB free:

```
disk space     : only 800 MB left on the index's disk and the index uses 2.83 GB: Fouine may run out of room. Free up some space, or remove folders you no longer need (`fouine maintain --vacuum` gives back the space the index no longer uses)
```

With more room, `doctor` prints nothing about it. That line never sets `ok` to
`false` and does not change the exit code. In JSON, `disk_space` (the same
object as `status --json`) is always present, and `disk_space_guidance` carries
the sentence when there is one.

The command exits with code 5 if an enabled folder is unreadable, naming it and
giving what to do: "effective read of a file: FAILED — read denied (file
permissions)", followed by "what to do: give your user the right to read this
folder" (`permission_guidance` in JSON). That advice comes only with a read
refusal: a folder that has disappeared gives "folder not found (moved, renamed
or deleted)". A disabled folder is not a failure. When `--deep` finds damage,
the command exits with 1, after the folders have had their say.

---

## Backup and maintenance

### `fouine backup <destination> [--force] [--json]`

Hot online backup through the SQLite backup API.

- No named lock: it never takes `fouine.lock`, so the app and the agent can keep
  writing during the copy.
- Consistent snapshot: in WAL mode, the backup API picks up the pages changed by
  concurrent writes until the snapshot is consistent.
- Guards: it refuses if the destination is the source or is under the database's
  directory; if the destination file already exists (unless `--force`); if the
  free space on the destination volume is less than 1.2 times the size of the
  database. After the copy it checks the integrity of the copy (`PRAGMA
  quick_check`, FTS5 integrity check on each table); on failure the corrupt copy
  is deleted at once and the command fails (code 1), as does every refusal. The
  copy is written under a temporary name and takes its own only once checked,
  so `--force` never replaces a good backup with a bad one. The file it creates
  is restricted to `0600`.
- The notebook of kept passages (`carnet.db`, next to the index) is copied next
  to the backup (`<name>.carnet.db`), under the same guards.
- Output: destination path, size, duration, results of the two checks. In
  `--json`: `{ "destination", "bytes", "elapsed_ms", "quick_check",
  "fts_integrity" }`, and `notebook` when there is one.

```
$ fouine backup /run/media/basedpolymer/Sauvegarde/fouine.db
backup completed successfully:
  destination   : /run/media/basedpolymer/Sauvegarde/fouine.db
  size          : 1845493760 bytes (1760.00 MB)
  duration      : 2341.2 ms
  quick_check   : ok
  fts_integrity : ok
```

### `fouine maintain [--vacuum] [--force] [--repair] [--detect-languages] [--redetect-languages] [--json]`

Periodic maintenance and optimisation of the database. It takes the write lock
under the role `cli`, with the same message and the same exit code 3 as `fouine
index` when another process is writing.

The operations, in order: optimise the two FTS5 tables, `PRAGMA optimize`, then
`PRAGMA wal_checkpoint(TRUNCATE)`. With `--vacuum`, a second checkpoint runs
after the compaction, before the size is measured. Measured right after the
`VACUUM`, the sum of the three files would count the rewritten database twice,
and the command would report a growth instead of the space reclaimed.

**There is no migration.** An index written under another schema (by an older
build) is refused by every reading command, which says so. The first command
that writes (`index`, `root add`, `config set`, `maintain`, or `fouined`) empties
it, keeps the folders, the volumes and the settings, and warns; the next pass
reads every document again. An index written by a NEWER build is refused by
everything and left alone: update `fouine`.

- `--repair` rebuilds the table of document names from the documents (a few
  thousand rows, instantaneous), and clears the recognition failure mark of
  documents that have no scanned page and nothing queued; an earlier full
  re-reading could set that mark on pages transcribed from audio. A scanned page
  that really is unreadable keeps its mark. Output: the line `OCR failure marks
  cleared`; in JSON, the integer `ocr_failures_cleared`. **Without the option,
  `maintain` changes no data.**
- `--detect-languages` determines the language of documents that have none. A
  document's language is written at extraction, and a scanned document has no
  text then: its language only comes after recognition. Nothing is extracted
  again, since the text is already in the index, and only the first 4 000
  characters of each document are read. A document whose language cannot be
  determined gets the `und` token rather than nothing, otherwise it would be read
  again at every pass for the same answer. Output: documents read, what is left,
  the breakdown by code; in JSON, the `language_backfill` object. The same
  catch-up also happens by itself, 300 documents per indexing pass: this option
  saves you the wait.
- `--redetect-languages` determines the language of every document again,
  including those that already have one. It is the only way to update a corpus
  indexed before a fix to detection. Measured on a copy of a real index: 1 504
  documents in 26.6 s.
- `--vacuum` compacts the database to reclaim free space. It refuses if the free
  disk space is less than twice the size of the database (`VACUUM` rebuilds a
  full temporary copy), announces the expected duration and the estimated gain
  before starting, and is skipped when there is nothing to reclaim, unless
  `--force` is given.

```
$ fouine maintain --vacuum
running VACUUM: estimated gain 450560 bytes, reading 1760 MB, this can take ~3 s...
maintenance completed in 2840.1 ms:
  - page_fts optimize          : 120.4 ms
  - vocab_tri optimize         : 42.1 ms
  - PRAGMA optimize            : 15.2 ms
  - wal_checkpoint(TRUNCATE)   : 85.0 ms
  - VACUUM                     : 2577.4 ms
  reclaimed                    : 450560 bytes (0.43 MB)
  freelist pages               : 110 -> 0
  database size                : 1845493760 -> 1845043200 bytes
```

---

## Licences

### `fouine licenses [--full]`

Shows who owns what, without leaving the terminal. It prints the version, the
holder (basedpolymer), Fouine's source-available licence, the address of the
sources, then the components shipped beside the programs or downloaded on
request (SQLite, PDFium, ONNX Runtime and Dawn, transcribe.cpp, the fonts of
the app, the models) and the number of Rust crates linked into them.

`--full` prints the complete texts: Fouine's licence, then
`Packaging/linux/THIRD_PARTY_LICENSES.md`, built into the binary, so that
someone who only has the program has the notices too. That file covers
everything `Packaging/linux/install.sh` installs: every crate linked into
`fouine`, `fouined`, `fouine-app`, `fouine-ocr` and `fouine-speech`, with its
licence and each notice text once, and the native code built outside Cargo
(ONNX Runtime, Dawn, PDFium and their parts, whose texts are kept in
`Packaging/linux/licenses`). `Tools/rust-licences.py` writes it again from
`Cargo.lock` after a dependency changes; a test fails until it does.

This command does not open the database, so it works even when the index is
locked or absent.

---

## Assistant

### `fouine mcp --stdio [--db <path>] [--folders <labels>...] [--links] [--page-images]`

Serves the index to an MCP client (Claude Code, Cursor, Codex…), speaking
JSON-RPC on standard input and output. The server is read-only: it cannot write
to the index, start an indexing pass or return the original files.

`--stdio` is required even though there is no other transport, so that adding
one later cannot change the meaning of an existing invocation. Without it, the
command exits with code 64.

The log goes to standard error only, one line per request, never with the text
of a query or of a snippet; `FOUINE_MCP_LOG` is `quiet`, `info` (default) or
`debug`.

There are six tools: `fouine_search` (returns pages), `fouine_read_page` (the
indexed text of a page, in slices), `fouine_table_of_contents`,
`fouine_read_pages` (a whole chapter, or a run of pages), `fouine_list_documents` (what is indexed,
and why a document is not) and `fouine_status` (health and coverage). Each
answers with a text form for the model and short JSON for programs.

`--page-images` adds a seventh, `fouine_page_image`: the picture of a page. An
online assistant sends it to its provider, so the tool does not exist without
the option.

`--links` gives each document its `fouine://` address, for a client that shows
links as clickable. Without it, no answer carries a link: in a
client that shows plain text, an address costs about 150 characters per
document for nothing.

`--folders` restricts the server to some of the indexed roots, by label,
separated by commas (`--folders Livres,Cours`); the option can be repeated.
What is outside that list does not exist for this server: it is absent from
`fouine_status.roots`, from every search, and from `fouine_read_page` even by
`doc_id`, since an out-of-scope document gets exactly the refusal an unknown one
gets. A `folder` outside the scope is refused with a message naming only the
served roots. `fouine_status` then carries a `scope` object (absent without the
option); `documents` counts what is inside the scope, while `pages_indexed`
still describes the whole index, as its text form states.

A label that names no root exits with code 64, before the server answers
anything:

```
$ fouine mcp --stdio --folders Livre
fouine: unknown folder “Livre” — folders in this index: Cours, Livres, Projets
```

`--folders` decides what an assistant may read; the exclusion rules (`fouine
root ignore`, or a `.fouineignore` file) decide what is indexed at all (`fouine
root list`, above). A folder that must never be searched, quoted or counted
belongs in the second.

```sh
claude mcp add --scope user fouine -- ~/.local/bin/fouine mcp --stdio
```

Everything else (installation client by client, one example call and answer per
tool, measurements and troubleshooting) is in [the assistant server](mcp.md).

### `fouine mcp install [--client all|claude-desktop|claude-code|cursor|codex|antigravity] [--folders <labels>...] [--page-images|--no-page-images] [--dry-run] [--print] [--json]`

Configures the local clients to use Fouine as an MCP server. It registers the
`fouine` found on the `PATH` when it is this same program (the configuration
then survives updates), and the path of the program itself otherwise.

- Claude Code: if the `claude` command is on the `PATH`, it runs `claude mcp add
  --scope user fouine -- <path> mcp --stdio`; an entry that points elsewhere, or
  serves other folders, is replaced. Otherwise it prints the command to copy.
- Cursor: configures `~/.cursor/mcp.json` (`mcpServers`), only if `~/.cursor`
  exists.
- Codex: adds a `[mcp_servers.fouine]` table to `$CODEX_HOME/config.toml`
  (`~/.codex` by default), replacing the table if it is already there and
  leaving every other line, sub-tables of `fouine` included, untouched. An
  `mcp_servers` written as an inline table is refused with a message, since TOML
  cannot extend it.
- Antigravity: configures `~/.gemini/config/mcp_config.json`.
- Claude Desktop: `~/Library/Application Support/Claude` on a Mac. It has no
  official Linux version: it is looked for in `~/.config/Claude`, and usually
  skipped. When it is there, its
  `claude_desktop_config.json` gets the entry with `--links`, after a backup as
  `.fouine-bak`.

A configuration file is written atomically, keeps its rights, and a symbolic
link is followed. See [the assistant server](mcp.md#installing).

A client that is not installed is reported as `skipped` ("Codex is not
installed"); an entry already written keeps its other keys (an `env` block,
Antigravity's `disabled`). The report always lists Claude Desktop, Claude Code,
Cursor, Codex, Antigravity, in that order, and an unknown `--client` is a usage
error (exit 64) that lists the six accepted values.

`--print` is for a client the command does not know: it writes nothing, needs no
client to be installed, and prints the resolved binary, the command line
(`<path> mcp --stdio`), the entry for an `mcpServers`-style JSON configuration
and the `[mcp_servers.fouine]` table for a TOML one. With `--json`, it prints a
single object `{"command": "<path>", "args": ["mcp", "--stdio"]}`; `--folders` is
carried into `args`.

`--dry-run` writes nothing and shows, per client, the target path and the only
entry Fouine would write:

```
$ fouine mcp install --dry-run
binary: /home/basedpolymer/.local/bin/fouine (on your PATH, survives updates)
claude-desktop: skipped (Claude Desktop is not installed)
claude-code: would run: claude mcp add --scope user fouine -- /home/basedpolymer/.local/bin/fouine mcp --stdio
cursor: would write: /home/basedpolymer/.cursor/mcp.json
{
  "mcpServers": {
    "fouine": {
      "command": "/home/basedpolymer/.local/bin/fouine",
      "args": [
        "mcp",
        "--stdio"
      ]
    }
  }
}
codex: skipped (Codex is not installed)
antigravity: skipped (Antigravity is not installed)
```

`--folders` writes the scope into each client's arguments (`"args": [ "mcp",
"--stdio", "--folders", "Livres,Cours" ]`), the only way it survives the client
restarting the server on its own. Running `install` again without `--folders`
keeps the scope already written, so that an update or a new binary path
cannot widen a server the user had restricted.

`--page-images` writes that option, `--no-page-images` removes it; without either,
what the configuration already says is kept.

The merged configuration file is never printed: `mcpServers` is where other MCP
servers keep their API tokens, and the output of a `--dry-run` may end up in a
bug report.

The first line gives the binary that will be registered and the reason:
`binary: <path> (<reason>)`. The two are separate fields, here as in the JSON.

`--json` returns an array of `{client, status, path, reason}` objects, with the
possible states `installed`, `already`, `skipped`, `dry_run`, `failed`, and
nothing of the files' content. The command exits with 0 if at least one client
was configured, was already configured, or was a dry run, and with 1 if all of
them failed or were skipped.

### `fouine mcp status [--json]`

Shows where Fouine is plugged in, client by client, and changes nothing:

```
$ fouine mcp status
claude-desktop: not installed
claude-desktop-extension: not installed
claude-code: configured · Scope: User config (available in all your projects) · Command: /home/basedpolymer/.local/bin/fouine · Args: mcp --stdio
cursor: not installed
codex: not installed
antigravity: configured (/home/basedpolymer/.local/bin/fouine mcp --stdio)
```

A client update or a reset of its settings can remove the entry without a word;
this is the command that tells. `--json` returns an array of `{client, state,
command, detail}` objects, with the states `configured`, `not_configured`,
`not_installed` and `unreadable`.

---

## Exit codes

| Code | Meaning |
|---:|---|
| 0 | success |
| 1 | generic error |
| 2 | volume not mounted |
| 3 | database failure, including locked by another process, index missing (a read command refuses rather than creating one), `FOUINE_DB` pointing at a folder, and an index of another schema |
| 4 | budget exhausted: the queue is consistent, run again to resume |
| 5 | folder unreadable, missing, or no folder registered at all |
| 64 | usage error: missing argument, folder refused by policy, query refused by the parser, unknown setting key, filter value the index contradicts (`--lang`, `--in`, `--only`, `roots.pinned`, `ocr.languages`), exclusion rule refused or not kept (`root ignore add`, `root ignore remove`) |

---

## Environment variables

| Variable | Effect |
|---|---|
| `FOUINE_DB` | full path of the `.db` file to open. The lock is named after the database: `fouine.db` → `fouine.lock`, `copy.db` → `copy.lock` |
| `FOUINE_MCP_LOG` | verbosity of the assistant server on stderr: `quiet`, `info` (default), `debug` |
| `FOUINE_OCR_TIMEOUT`, `FOUINE_SPEECH_TIMEOUT` | seconds granted to one scanned page, to one piece of a recording |
| `FOUINE_READ_TIMEOUT`, `FOUINE_PDF_TIMEOUT`, `FOUINE_RENDER_TIMEOUT` | guard on reading one document, one PDF, on drawing one page, in seconds (default: two minutes plus two seconds per MiB, thirty minutes at most) |
| `FOUINE_PDFIUM` | path of `libpdfium.so`, when it is not beside the program |
| `FOUINE_FFMPEG`, `FOUINE_FFPROBE`, `FOUINE_BSDTAR`, `FOUINE_DDJVU` | path of the tool to use instead of the one in `/usr/bin`, `/usr/local/bin` or `/bin` |
| `FOUINE_MODELS` | folder of the recognition models (otherwise `models`, next to the index) |
| `FOUINE_ENGINES` | folder of `fouine-ocr` and `fouine-speech` |
| `FOUINE_GPU=0` | do not use the graphics card |
| `FOUINE_AGENT_LOG` | path of the log of `fouined` |
| `FOUINE_AGENT_GRACE_SECONDS` | grace period when `fouined` stops (1 to 19) |
| `FOUINE_DISABLE_THERMAL_GOVERNOR` | benches only: do not slow recognition down when the machine is hot |
| `NO_COLOR` | no colour and no sign, even in a terminal |
| `COLORFGBG`, `COLORTERM` | what the terminal says of its background and of its colours ([in a terminal](#in-a-terminal)) |

Every variable listed in the settings table above overrides a `fouine config`
key: it takes precedence over the database, and `fouine config list` marks it
`[environment]`.

`FOUINE_DB` is also how you work on a throwaway database without touching the
real one. Two points can cost you time:

- the write lock is named after the database, next to it (`copy.db` →
  `copy.lock`), so two copies in one folder do not block each other;
- a copy of the `.db` alone, without its `-wal` and `-shm`, is read as it is and
  nothing is created beside it; `fouine backup <destination>` is still the way
  to copy an index that is being written.

---

## Examples

```sh
# Add a folder, with a label that becomes a facet
fouine root add ~/Documents/Thesis --label Thesis
fouine root add /run/media/basedpolymer/Archives/Scans --label Archives

# See what is registered, and whether it can be read
fouine root list
fouine doctor              # “effective read of a file: OK” for each folder

# First indexing pass, without letting the computer fall asleep
systemd-inhibit --what=sleep fouine index

# Resume extraction in half-hour slices
fouine extract --jobs 4 --budget-minutes 30

# Extract one document again after fixing it
fouine extract --only ~/Documents/Thesis/Chapter3.pdf

# Where are we
fouine status
```

Searching:

```sh
fouine search 'enthalpy -biology'                       # document-level exclusion
fouine search '"ideal gas"' --limit 20                  # exact phrase
fouine search 'near:10 free energy gibbs'               # proximity
fouine search 'name:report'                             # documents whose name matches
fouine search 'text:report nitrogen'                    # pages only, no name bonus
fouine search 'folder:Thesis spectro*'                  # folder plus prefix
fouine search 'polymer' --facet ext                     # with a facet
fouine search 'conversron' --fuzzy on --fuzzy-scope ocr # catch a recognition typo
fouine search 'nitrogen' --in 109 --in 174 --json       # two documents, JSON output
fouine search 'NEAR(nitrogen reduction, 3)' --raw-fts   # raw FTS5 syntax
```

Browsing, without searching:

```sh
fouine list                                             # the 20 most recently modified
fouine list --folder Livres --order pages               # the longest of one folder
fouine list --path-contains RAPPORT2024                 # by a piece of the name
fouine list --state failed --state skipped              # what could not be read
fouine list --limit 200 --offset 200 --json             # the second slice, for a script
```

Recognition:

```sh
# Full pass, one folder first, two hours maximum
systemd-inhibit --what=sleep fouine ocr --prio-folder Thesis --budget-minutes 120

# One fixture, to check
fouine ocr --only ~/Documents/Thesis/Scan.pdf

# External engine: export the queue with the PNG renders, then reimport
fouine ocr export --pending --limit 500 \
       --render-png /tmp/renders --out /tmp/queue.jsonl
fouine ocr import /tmp/result.jsonl
```
