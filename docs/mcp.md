# The assistant server

`fouine mcp --stdio` lets an assistant (Claude Code, Cursor, Codex,
Antigravity…) read the index Fouine keeps of your documents, on your
machine, with nothing going out on the network. The server is read-only: it
cannot modify the index, start an indexing pass or hand over your original
files. The assistant itself may be online: what it reads here, it sends to its
provider.

- [Installing](#installing)
- [The tools](#the-tools)
- [Citing a page](#citing-a-page)
- [What the server does not do](#what-the-server-does-not-do)
- [What it costs](#what-it-costs)
- [The log](#the-log)
- [Troubleshooting](#troubleshooting)
- [The protocol, for the curious](#the-protocol-for-the-curious)

---

## Installing

```sh
fouine mcp install
```

configures every client found on this computer, and skips the others. The
command is `fouine`, wherever it was installed (`~/.local/bin`, for instance),
and the index is `~/.local/share/fouine/fouine.db` unless `FOUINE_DB` or `--db
<path>` says otherwise. The entry written names the `fouine` found on your
`PATH` when it is this same program, so that the configuration survives
updates, and the program's own path otherwise. No `sudo`, no download, no manual
edit; restart the client afterwards.

| Client | What `install` does |
|---|---|
| Claude Code | runs `claude mcp add --scope user fouine -- <path> mcp --stdio` when `claude` is on the `PATH`. A user entry that points elsewhere, or serves other folders, is replaced |
| Cursor | writes `~/.cursor/mcp.json` (`mcpServers`) |
| Codex (CLI, app, VS Code extension) | adds a `[mcp_servers.fouine]` table to `$CODEX_HOME/config.toml` (`~/.codex` by default), replacing it if it is there and leaving every other line untouched |
| Antigravity (2.0, IDE, CLI) | writes `~/.gemini/config/mcp_config.json` |
| Claude Desktop | on a Mac, writes `~/Library/Application Support/Claude/claude_desktop_config.json`; quit and reopen it afterwards. It has no official Linux version: looked for in `~/.config/Claude`, where unofficial builds keep `claude_desktop_config.json`, and usually reported as not installed. When it is there, the entry carries `--links` |

A client whose folder does not exist is reported as skipped ("Codex is not
installed"). An entry that Fouine already wrote keeps the other keys you may
have added to it, such as an `env` block. A configuration file is backed up as
`.fouine-bak`, written atomically, keeps its rights, and a symbolic link is
followed.

Useful options: `--client claude-code` (or `cursor`, `codex`, `antigravity`,
`claude-desktop`) targets one client; `--folders <labels>` serves only some
roots (see [restricting what an assistant can see](#restricting-what-an-assistant-can-see));
`--page-images` lets the assistant ask for [the picture of a
page](#fouine_page_image-only-with---page-images), `--no-page-images` takes it back;
`--dry-run` shows what would be written without touching a file; `--json` prints
a machine-readable result.

`fouine mcp status` shows where Fouine is plugged in, client by client, without
changing anything:

```
$ fouine mcp status
claude-desktop: not installed
claude-desktop-extension: not installed
claude-code: configured · Scope: User config (available in all your projects) · Command: /home/basedpolymer/.local/bin/fouine · Args: mcp --stdio
cursor: not installed
codex: not installed
antigravity: configured (/home/basedpolymer/.local/bin/fouine mcp --stdio)
```

Run it when an assistant no longer finds Fouine: a client update or a reset
of its settings can remove the entry, and nothing else says so.

### By hand

Claude Code:

```sh
claude mcp add --scope user fouine -- ~/.local/bin/fouine mcp --stdio
```

The `--` is required. It separates the options of `claude mcp add` from the
command to run; without it, `mcp` and `--stdio` are read as options of the
client, and the command either fails or registers a server that does not start.
Check with `claude mcp list`.

Codex, in `~/.codex/config.toml` (or `codex mcp add fouine -- ~/.local/bin/fouine
mcp --stdio`):

```toml
[mcp_servers.fouine]
command = "/home/basedpolymer/.local/bin/fouine"
args = ["mcp", "--stdio"]
```

The one shape `install` refuses is `mcp_servers` written as an inline table
(`mcp_servers = { … }`), because TOML forbids extending it afterwards: the
command then reports the problem and leaves the file alone.

Cursor (`~/.cursor/mcp.json`), Antigravity (agent panel ▸ **…** ▸ **MCP
Servers** ▸ **Manage MCP Servers** ▸ **View raw config**) and most other clients
share one shape:

```json
{
  "mcpServers": {
    "fouine": {
      "command": "/home/basedpolymer/.local/bin/fouine",
      "args": ["mcp", "--stdio"]
    }
  }
}
```

### Another client

Any client that speaks MCP over standard input and output can run the server;
nothing in Fouine is specific to the ones above. `fouine mcp install --print`
prints what to copy, with the binary resolved for this machine:

```
$ fouine mcp install --print
binary: /home/basedpolymer/.local/bin/fouine (on your PATH, survives updates)
command line: /home/basedpolymer/.local/bin/fouine mcp --stdio
entry for an mcpServers-style configuration (Claude Desktop, Cursor, Antigravity, Gemini CLI, Windsurf…):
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
table for a TOML configuration (Codex):
[mcp_servers.fouine]
command = "/home/basedpolymer/.local/bin/fouine"
args = ["mcp", "--stdio"]
```

`--print --json` gives `{"command": …, "args": […]}` alone, for a script. Known
locations, as of September 2026: Gemini CLI reads `mcpServers` in
`~/.gemini/settings.json`; Windsurf in `~/.codeium/windsurf/mcp_config.json`;
VS Code reads a `servers` object in its `mcp.json` (User ▸ MCP: add server),
with `"type": "stdio"` next to `command` and `args`. A client with no MCP
support at all can still call the command line: `fouine search <query> --json`,
`fouine read <doc_id> <page>`, `fouine list --json`, `fouine status --json`.

### If you are an assistant asked to "install the Fouine MCP"

Run `fouine mcp install`. It configures every supported client in one go and
skips the ones that are not installed, keeping the other servers and settings
of each configuration file. `--dry-run` previews what would be written,
`--json` gives a machine-readable report, `--client <name>` restricts the run to
one client and `--folders <labels>` restricts what the server will serve.
Restart the client afterwards. If your client is not one of those,
`fouine mcp install --print` gives the server entry to add to its configuration
by hand.

### What the answers carry

`fouine_status.agent` describes `fouined` (see [the daemon](demon.md)):
`registered` means its service (systemd user unit, or launchd agent on a Mac) is installed (`fouine daemon
install`). Search hits carry `page_label` and `chapter`, read from the index
rather than from the PDF, and a document can list its `copies`: documents with
the same text, whose pages are not repeated.

The server keeps the ranking of its last queries: the next page of a search
(`cursor`) and its facets are read from it, without searching again, as long as
nothing has been written to the index in between.

### Restricting what an assistant can see

`--folders Livres,Cours` serves only those roots, by label. The option can be
repeated and accepts commas. `fouine mcp install --folders Livres,Cours` writes
it into the client configurations, and running `install` again without it keeps
the scope already written.

What is outside the scope does not exist for that server:

- `fouine_status.roots` lists only the served roots, and `scope` carries them
  (absent without the option);
- `fouine_search` never returns a page from elsewhere. A `folder` outside the
  scope is refused with a message naming only the served roots, the same refusal
  an invented label gets. A `lang` outside the scope is refused the same way, and
  the refusal names only the languages of the served documents, so it reveals
  nothing about the documents outside the scope;
- `fouine_read_page`, `fouine_read_pages`, `fouine_table_of_contents` and
  `fouine_page_image` give the same answer for a `doc_id` outside the scope as
  for a `doc_id` that does not exist, so the refusal cannot be used to learn that the document is there;
- `fouine_list_documents` lists and counts the scope only.

`documents` in `fouine_status` is the count inside the scope; `pages_indexed`
still describes the whole index, and the text form says so. A label that names no root does not stop the
server: it starts, and every tool returns an error naming the roots that exist.
`fouine mcp` on a readable index, however, exits with code 64 before answering
anything. The labels are read again at every call: rename a served root in the
app, and the tools say which roots exist now, until the configuration follows.

```json
"scope": {"folders": ["Livres", "Cours"]}
```

This is a reading scope: the documents stay indexed, searched by the app and
counted by `fouine status`. To keep a folder out of the index altogether, so that
nothing can search it, quote it or count it, exclude it instead: **What Fouine
skips…** in the app's settings, `fouine root ignore add`, or a `.fouineignore`
file at the top of the root. See
[excluding a folder](formats.md#excluding-a-folder-or-a-file-type-fouineignore).

---

## The tools

| Tool | What it answers |
|---|---|
| `fouine_search` | which pages talk about this? (and, per hit, what the page really is: a slide, a moment in a recording, a picture inside a file) |
| `fouine_read_page` | what does this page say, exactly, and what does "page N" actually mean here? |
| `fouine_table_of_contents` | what are the chapters of this book, and on which pages? |
| `fouine_read_pages` | what does this whole chapter say? |
| `fouine_page_image` | what does this page look like? Only with `--page-images` |
| `fouine_list_documents` | what is in a folder, what changed recently, and why is this document missing? |
| `fouine_status` | is anything missing from the index right now? |

An assistant starts with `fouine_search`, reads with `fouine_read_page`, and
calls `fouine_status` only when a search finds less than expected.

Each tool returns its result in two forms with the same content. The `content`
block carries a text form written for a model: one line per document, one line
per page, nothing repeated. `structuredContent` carries short JSON, validated by
the tool's `outputSchema`, for programs: scripts, and agents that call tools from
code ("code mode"). Claude Code and Claude Desktop give the model the text form.

The JSON follows one rule: **an absent field has its ordinary value**. A hit
with no `slide` is not a slide, a page with no `source` is native text, a reply
with no `quorum` means every page, or the name of its file, carries every word that
matters (linking words such as "of" are not required). The `outputSchema` states
this once, so no reply has to spell out `null`, `false` or `0`.

All carry the same annotations: `readOnlyHint: true`, `destructiveHint:
false`, `idempotentHint: true`, `openWorldHint: false`. A client reads them
before calling, and they let it skip a confirmation prompt on every call: none of
these tools can modify anything, and they only reach your index.

### An example, end to end

```json
{"jsonrpc":"2.0","id":4,"method":"tools/call",
 "params":{"name":"fouine_search",
           "arguments":{"query":"electrolyse","limit":3}}}
```

The text form:

```
196 pages in 52 documents
[851] /home/basedpolymer/Documents/Cours/Électrochimie — notes de cours.pdf (324 p.)
  p.28 100% …«Électrolyse» de la saumure / «électrolyse» de l'eau en milieu acide…
[782] /home/basedpolymer/Livres/Chimie/Traité de chimie générale.pdf (1053 p.)
  p.390 95% …Sous quelle forme le métal se dépose-t-il en fin d'«électrolyse» ?… [ocr]
[780] /home/basedpolymer/Livres/Chimie/Précis d'électrochimie.pdf (800 p.)
  p.340 73% …la voie électrochimique est alors la seule possible. • «Électrolyse»…
more: cursor="eyJmIjoiNWQzN2FmMDY4ZjlmZDZhYTI2NTQ3YTliIiwibyI6MywidiI6MX0"
```

The JSON:

```json
{
  "total_pages": 196, "total_docs": 52,
  "hits": [
    {"doc_id": 851, "page": 28, "relevance_pct": 100,
     "snippet": "…«Électrolyse» de la saumure / «électrolyse» de l'eau en milieu acide…"},
    {"doc_id": 782, "page": 390, "relevance_pct": 95, "source": "ocr",
     "snippet": "…Sous quelle forme le métal se dépose-t-il en fin d'«électrolyse» ?…"},
    {"doc_id": 780, "page": 340, "relevance_pct": 73,
     "snippet": "…la voie électrochimique est alors la seule possible. • «Électrolyse»…"}
  ],
  "documents": {
    "851": {"path": "/home/basedpolymer/Documents/Cours/Électrochimie — notes de cours.pdf", "pages": 324},
    "782": {"path": "/home/basedpolymer/Livres/Chimie/Traité de chimie générale.pdf", "pages": 1053},
    "780": {"path": "/home/basedpolymer/Livres/Chimie/Précis d'électrochimie.pdf", "pages": 800}
  },
  "next_cursor": "eyJmIjoiNWQzN2FmMDY4ZjlmZDZhYTI2NTQ3YTliIiwibyI6MywidiI6MX0"
}
```

### `fouine_search`

Full-text search, with typing mistakes tolerated. It returns pages, grouped
under their document: the `(doc_id, page)` pair is what `fouine_read_page` takes.

| Parameter | Default | Effect |
|---|---|---|
| `query` | *required* | bare words = AND, `"phrase"` = exact, `term*` = prefix (4 letters minimum), `-term` = exclude the whole document, `near:5 a b` = within 5 words. Filters: `folder:X`, `ext:pdf`, `name:X` (file names only; on its own, one line per document), `body:X` (page text only), `path:X`, and `-folder:`, `-ext:`, `-name:`, `-path:` to exclude. The French forms (`dossier:`, `nom:`, `texte:`, `chemin:`, `pres:`) work too. Never `AND`, `OR` or `NOT`: words are already combined with AND. Any other `word:value` is refused, with the list of filters. Curly quotes count as straight quotes |
| `limit` | `10` | 1 to 50 pages |
| `cursor` | none | the `next_cursor` of a previous result |
| `folder` | none | one root label (see `fouine_status`); an unknown label is refused by name |
| `ext` | none | one extension, without the dot |
| `lang` | none | documents written in that language (ISO 639-1); `und` = undetermined |
| `source` | none | pages whose text has that origin: `native`, `ocr` or `transcript` |
| `doc_ids` | none | "search within the results": at most 50 documents; an id that names no document is refused |
| `since` | none | only documents modified on or after that date, `YYYY-MM-DD`. A date written any other way is a tool error naming the format, never a filter silently dropped |
| `fuzzy` | `auto` | `off`, `auto` (widen only when the exact search finds fewer than 20 pages) or `on` |
| `facet` | none | also count the results by `doc_year`, `modified_year`, `folder`, `ext`, `source` or `lang`, returned in `facets`. First page only |
| `snippet_words` | `24` | words in each snippet, 8 to 64. More words give more context per hit; fewer, a shorter reply |
| `marks` | `guillemets` | what surrounds the matched words in a snippet: `«…»`, `brackets`, `asterisks` or `none` |

`folder`, `ext` and `lang` are real filters: they enter the query, and the
totals follow them.

A filter value that does not exist is refused with the list of values that do,
for `folder`, `lang` and `doc_ids`. Zero results would read exactly like "your
corpus does not cover this subject", and an assistant would read it that way.
The refusal is an `isError` that carries the list, which the model reads and
uses to correct the call:

```
fouine_search: unknown language “xx” — languages in this index: cs, da, de, en,
es, fi, fr, hu, id, is, it, nb, nl, pl, pt, ro, sv, tr, und, vi
fouine_search: unknown document id(s): 999999 — use fouine_list_documents to
find the right ones
```

`source` is the only filter that applies to the page rather than the document:
one PDF can contain typed pages and scanned pages, and `"source": "ocr"` returns
only the second kind, in the totals, the facets and `name_matches` too. A
document without a single page of that origin does not match a query restricted
to it. The three values partition the pages.

The two years answer two different questions. `facet: "doc_year"` counts the
year each document carries (its own date, present on most of them);
`facet: "modified_year"` counts the year its file was last changed. On a corpus
of course material the second says 2026 for handouts written in 2024, because
that is when the files were last touched. Facets are computed on the first page
of results only: they describe the whole search, not the slice, and a cursor
would recompute the same numbers at the cost of a full scan.

Reading the output. A hit always carries `doc_id`, `page`, `snippet` and
`relevance_pct`; `documents` gives each document once, keyed by its `doc_id`,
with its absolute `path` and its number of `pages`. Everything else appears only
when it says something:

- `relevance_pct` is this hit's score as a share of the best-scoring hit of this
  reply, 0 to 100, the number the command line prints. It is relative: 100 means
  "nothing here scores higher", never "the answer", and two queries cannot be
  compared through it.
- `slide`, `embedded_image` and `time_seconds` say what the page really is, and
  the text form puts them on the page's line: `p.2 (slide 2)`, `p.170 (picture
  117 in the file)`, `p.1 (at 12:40)`. A page of a recording covers about ten
  minutes of speech, so the moment of the excerpt is what to cite. In a
  slideshow (`.pptx`, `.odp`), the pictures embedded in the file are pages too,
  numbered after the slides: a 53-slide deck has 202 pages.
- `source` is `ocr` (text read from the image) or `transcript` (speech); a page
  of native text has none. The text form says `[ocr]` or `[transcript]`.
- `fuzzy_distance` and `why` appear when the page does not carry the exact words
  asked for. `why.kind` is `partial` (some of the words, under `quorum`),
  `fuzzy` (`typed`, `found`, `distance`) or `translated` (`typed`, `found`); an exact hit has its words highlighted
  in the snippet and needs no explanation. The text form says `[partial]`,
  `[close spelling: …]` or `[translated: …]`.
- `also_searched` lists the terms also searched in the other language, French or
  English: `typed` and its translations in `also`. The text form says `also searched:
  …`. The argument `bilingual: false` turns it off; quotes, a prefix and `near:` do too.
- `name_matches` lists the documents whose file name matches, five at most, by
  `doc_id`; their paths are in `documents`. They are not pages, so they are
  counted in neither `hits` nor `total_pages`.
- `note` carries advice when the results have a limit worth knowing ("very
  common word — add a second word to narrow the search", the fallback below).
  Notes accumulate, separated by "·".
- `fuzzy_expanded: true`: a hit contains a spelling close to a word asked for
  rather than the word itself. `fuzzy_fallback: true`: the exact search returned
  nothing and the query was run once more, tolerating typos across every
  document. Either way, what comes back is not the literal answer to the
  question asked.
- `quorum: true`: few pages contained all the words, and the search also took the
  pages that contain most of them, ranked with the others. `why` says `partial`.
- `totals_approximate: true` appears beyond 50 000 pages found: the totals are
  then capped, and the real ones are *at least* that.
- `total_pages` counts plurals with singulars, so `polymer` also counts the pages
  that only say "polymers".
- `next_cursor` is there when more pages follow. The cursor is opaque and
  carries a fingerprint of the arguments: pass it back with the same arguments.
  A cursor taken from another query is refused, which is better than
  silently returning page 2 of a different search.
- A refused query is a tool error (`isError: true`), not a JSON-RPC error, and so
  is any refused argument (wrong type, out of range, unknown name, foreign
  cursor), as MCP asks since revision 2025-11-25. Only an unknown tool or
  `arguments` that is not an object is a `-32602`.
  A `-32602` breaks out of the tool loop in several clients, while an
  `isError` puts the sentence where the model reads it and tries again. The
  command line makes the same choice: exit 64 (usage), never 1.

### `fouine_read_page`

The indexed text of a page: what Fouine extracted or recognised, not the
original file. Parameters: `doc_id` and `page` (required, `page` is 1-indexed),
`max_chars` (8 000 by default, 200 to 40 000, per page), `offset` (0), and
`context_pages` (0 to 2 pages before and after).

The text form is one header line, then the page:

```
[780] Précis d'électrochimie.pdf · p.340/800 · printed "338"
…the text of the page…
```

- The header says what to cite when it is not the rank of the page: `printed
  "xi"` (the number printed on the page), `slide 12`, `picture 117 in the file`,
  `at 12:40`, and `ocr 93%` for a page read from the image. The JSON carries the
  same as `page_label`, `slide`, `embedded_image`, `time_seconds`, `source` and
  `ocr_confidence`, each only when it applies.
- An average page is about 2 500 characters, so the 8 000 default covers almost
  every page in one call. A longer page ends with `(N characters left: offset=…)`;
  the JSON then carries `next_offset` and `total_chars`. Pass `next_offset` back
  as `offset` until it is no longer there.
- Context pages come back closest first (p−1, p+1, p−2, p+2), which is what
  survives if the answer has to be shortened.
- A page that exists but whose text was never indexed, such as an image still
  waiting for recognition, comes back as a success, with empty text and a
  `note`. Asking for a page the document does not have is a tool error instead:
  `no page 340 in document 780 (it has 312 pages)`.
- `page_label` is read from the PDF itself, which no other page read does.
  Measured against the same index: a page of a 428-page book goes from 12 ms to
  142 ms, a 1 173-page one from 11 ms to 238 ms (medians of three, interleaved).
  That is fine for one read and far too much per hit, which is why
  `fouine_search` does not carry it.
- `page_label` has one limit: a book whose printed number appears only in the
  running head, with no `/PageLabels` dictionary in the file. PDFKit then returns
  the rank, and nothing is said rather than a wrong number. This was measured on
  a real book where page 233 of the index prints "234". A book with roman front
  matter, on the other hand, is handled: rank 12 comes back as `xi` or `3`. Of 25
  books of more than twelve pages, 11 (44 %) have such a shift.

This tool shares its whole implementation with `fouine read` on the command
line: same reading, same slicing, same two forms.

### `fouine_table_of_contents`

The chapters and sections of a document, numbered, each with its level, its page
and the number printed on that page when it differs. Parameters: `doc_id`,
`levels` (`1` = main chapters only), `cursor` (a table of several hundred lines
comes in parts).

```
[780] Précis d'électrochimie.pdf · 800 pages
#1 Introduction · p.13 (printed "1")
#2 1 Les électrodes · p.29 (printed "17")
  #3 1.1 Double couche · p.31 (printed "19")
```

- `#2` is the rank of the line, which `fouine_read_pages` takes as `chapter: 2`;
  what follows is the title as the book numbers it. It counts the lines of the whole table, whatever `levels` is.
- `rebuilt: true` (and a line of the text) says the file has no table of its own:
  Fouine found this one in the contents page printed in the book. See
  [rebuilt tables of contents](formats.md#rebuilt-tables-of-contents).
- A document without any table is a success with an empty list and a `note`.

### `fouine_read_pages`

A whole chapter, sections included, or a run of pages. Parameters: `doc_id`, then
either `chapter`, or `first_page` and `last_page` (the end of the document by
default), and `cursor`.

- A chapter ends where the next one of the same level starts. When that one
  starts in the middle of a page, the page belongs to both.
- An answer holds about ten pages. A longer run ends with `(not the end: pages
  352–371 left, cursor="…")`, and the JSON carries `next_page` and `next_cursor`.
  Nothing is dropped in between: a page too long for one answer is cut and
  resumed at the same character.
- Pages without text (blank, or waiting for OCR) are listed in `without_text`.

### `fouine_page_image` (only with `--page-images`)

The picture of one page (`doc_id`, `page`), for what the text loses: a figure, a
formula, a table, a misread scan. It is a WebP image of at most 1 568 pixels a
side, drawn by the same isolated process that reads files during indexing.

**With an online assistant, that picture is sent to its provider**, like the text
of the other answers, but with everything the page shows: signatures, photos,
handwriting. That is why the tool does not exist unless you ask for it:

```sh
fouine mcp install --page-images      # allow it
fouine mcp install --no-page-images   # take it back
```

A later `install` without either option keeps what the configuration says. A PDF,
a DjVu, a comic book archive, an image and a picture inside an office file have a picture; a text
file, a web page or an e-book does not, and the refusal says so.

### `fouine_list_documents`

The contents of the index, with filters. With `state: "failed"`, it answers "why
is this document not showing up?" in one call. Parameters: `folder`, `ext`,
`path_contains` (a path fragment, matched literally), `state` (`indexed` by
default, or `failed`, `skipped`, `pending`, `any`), `limit` (20, up to 200),
`cursor`, `order` (`path`, `pages`, `recent`).

```
37 documents
[2408] /home/basedpolymer/Documents/Cours/Vidéos/séance 4 — polymères.srt · 0 p. · modified 2026-09-28 · failed: extraction: empty subtitle file
```

- Each document carries `doc_id`, `path`, `pages` and `modified` (the day the
  file was last changed, `YYYY-MM-DD` in UTC, what `order: "recent"` sorts on).
- The four states: `indexed` (the text is in the index, and the field is then
  absent), `failed` (the extraction failed, and `error` gives the reason),
  `skipped` (too big, or a format not supported), `pending` (seen by the
  crawler, not extracted yet).
- `total` is the number of documents the filter keeps, not the number returned.
- An `ext` no served document has is refused, here and in `fouine_search`, with
  the types the index does hold: an empty list would read as "nothing on that".
- `ocr_pages` gives how many pages come from text recognition. A page
  transcribed from a recording does not count in it.
- `doc_date` is the date the document carries (`YYYY-MM-DD`), read from its
  metadata at extraction: PDF `CreationDate`, EPUB `dc:date`, office
  `dcterms:created`, EXIF `DateTimeOriginal`, an email's `Date:` header. It has
  nothing to do with the file's date. On a real corpus of 1 883 documents, 1 390
  (74 %) have one. `fouine_search`'s `facet: "doc_year"` counts them.

`fouine list` on the command line prints the same lines and the same keys.

### `fouine_status`

Health and coverage of the index: the number of documents and pages, how many
scanned pages are still waiting to be read, which folders are served and whether
their volume is mounted. It has two optional parameters, `include_roots` and
`include_agent`, both `true` by default.

```
5851 documents · 476895 pages · 0 pages waiting for OCR
index /home/basedpolymer/.local/share/fouine/fouine.db: 2.83 GB
roots: Livres /home/basedpolymer/Livres · Cours /home/basedpolymer/Documents/Cours
agent: registered, running (pid 812, last report 40 s ago) — idle: OCR queue empty
```

- `ocr_queue` is the number of scanned pages still waiting for text
  recognition. Their text is not searchable yet, so read it before concluding
  that a folder has nothing to say.
- `database_bytes` is the size of the index. `disk_space` appears only when
  the disk that holds it runs low: `free_bytes`, and `level` `low` (under 5 GB)
  or `tight` (under 1 GB), with a sentence in the text. **Read it before
  advising to add folders**: on a disk that is running out of room, every new
  folder makes the index larger still.
- `roots[]` gives each served root, its `label` and `path`, with `unmounted:
  true` when its volume is not mounted, which answers "why have my archives
  disappeared?".
- `agent` says, in one sentence, whether the background agent that keeps the
  index up to date is healthy (`healthy`, `summary`). `healthy` is false when
  the agent has published a report but its service is no longer installed: it
  ran and it is gone. It stays true when no report exists at all, because nobody
  ever turned automatic updates on, which is a setting and not a fault.
- `write_lock` appears while another Fouine process (the app, the agent, a
  command) is writing to the index. That blocks no read, because SQLite's WAL
  allows concurrent readers. It explains why a count can change between two
  calls.
- `scope` appears when the server serves only some roots (`fouine mcp
  --folders`). `documents` is then the count inside that scope, while
  `pages_indexed` stays index-wide. See
  [restricting what an assistant can see](#restricting-what-an-assistant-can-see).

`write_lock` is read on every call. Everything else is cached for 60 s, and the
agent report has its own 60 s cache, because asking the service can take up to
500 ms; `include_agent: false` skips it.

---

## Citing a page

The citation to write is the file name and the page, or what the hit shows
instead of the page:

| The hit carries | Cite | Rather than |
|---|---|---|
| `slide: 12` | "slide 12" | page 12: a slideshow's embedded pictures are pages too, after the slides |
| `time_seconds: 760` | "at 12 min 40" | page 2: a page of a recording is ten minutes of speech |
| `embedded_image: 117` | "a picture inside the file" | page 170, which the reader will never find by flipping through slides |
| `page_label: "xi"` (read page only) | "page xi" | page 12: the rank in the file, not what is printed on the paper |

For a book with front matter, use `fouine_read_page`, whose header gives the
number printed on the page when it differs from its rank (`printed "xi"` for
rank 12). It is deliberately absent from `fouine_search`, because it requires
opening the PDF, which is fine once and not ten times.

**Links.** A `fouine://` address reopens Fouine on exactly the cited page, which
makes an answer verifiable in one click. It is only worth its length where the
client turns it into a link, so the server writes links only when started with
`--links`. Under `--links`, each document of a search carries its
link, without a page; the citation appends `&page=N` (or `&t=<time_seconds>` for
a recording):

```
Chimie organique — tome 2.pdf, page 87
fouine://open?path=/home/basedpolymer/Livres/Chimie%20organique%20%E2%80%94%20tome%202.pdf&page=87
```

The file name, the page, then the link alone on its line (Mail, Notes and word
processors only make an address clickable when nothing follows it).
`fouine_read_page` gives the link of the page itself, and
`fouine_list_documents` the link of each document.

There are two forms, in order of preference:

| Form | When | What it is worth |
|---|---|---|
| `fouine://open?path=<absolute path>&page=<n>` | the document's volume is mounted | survives reindexing, a restored database, a change of machine |
| `fouine://open?doc=<id>&page=<n>` | the volume is not mounted (`unmounted: true`) | valid only on this machine and this index: `doc_id` is a row identifier, reassigned by an index rebuilt from scratch |

The server picks the form automatically. A link can also carry the query
(`&q=…`), and the app then highlights the words of the citation again. On a
machine without the app, the link does nothing: the app declares the
scheme, not the server.

---

## What the server does not do

- The server never writes. The database is opened read-only at the SQLite level
  (`SQLITE_OPEN_READONLY`), the internal store exposes no write method, and no
  write tool is declared. These are three independent barriers, and a test checks
  that after two hundred calls the `.db` file is identical, byte for byte.
- It does not index. There is no "add this folder" tool and no "run recognition"
  tool: an assistant able to start an indexing pass would use your battery and
  your disk without being asked. `fouine_status` shows what is missing, and you
  act in the app.
- It does not hand over your original files. The tools return the *text* Fouine
  extracted or recognised, plus the absolute path of the file, and the picture of
  a page if you started the server with `--page-images`.
  Opening the PDF is up to you. A search server that returned whole documents
  would leak context and raise copyright issues.
- It never returns an unlimited answer. Each answer stays under about 60 000
  characters (~20 000 tokens) for its two forms together. Beyond that, snippets
  are shortened first, then items are dropped, and the answer says so
  (`truncated: true`, "(shortened to fit the size limit)") with a cursor when the
  tool paginates. The picture of a page comes on top, under 1 MB. A truncation is never silent, and the JSON is never cut in half.
- It does not go out on the network, ever. The connections Fouine can make are
  listed in [privacy](privacy.md), and none of them comes from the server.

---

## What it costs

Measured on a real 2.15 GB index (408 951 pages), release build, first call
then the median of four:

| Call | Cold | Warm |
|---|---:|---:|
| `initialize` | 29.6 ms | n/a |
| `tools/list` | 15.5 ms | n/a |
| `fouine_status` | 800 ms | 2.6 ms (60 s cache) |
| `fouine_search` | 354 ms | **214 ms** |
| `fouine_read_page` (2 context pages) | 36.7 ms | 35.2 ms |
| `fouine_list_documents` | 102.7 ms | 64.8 ms |

Resident memory is 5.8 MiB at startup and 15.7 MiB after the first search.

What an assistant reads, measured on an index of 5 851 documents (476 895
pages). The text form is what Claude Code and Claude Desktop pass to the model;
a token is about three to four characters.

| What | Text form | JSON |
|---|---:|---:|
| the six tool definitions (`tools/list`, read once per session) | n/a | 16 087 characters, 6 762 without the output schemas; about 1 000 and 500 more with `--page-images` |
| `fouine_search`, 10 hits | 2 612 | 3 232 |
| `fouine_read_page`, one page | 2 744 | 2 798 |
| `fouine_list_documents`, 10 documents | 1 853 | 2 133 |
| `fouine_status` | 503 | 666 |

Two parameters trade size for context: `limit` on `fouine_search` (10 by
default) and `snippet_words` (24 by default; 12 halves the snippets).

---

## The log

Everything goes to standard error, never to standard output, which carries
protocol messages only, as the specification requires. There is one line per
request:

```
2026-12-19T09:41:11Z info start fouine/2.0.0-dev "/home/basedpolymer/.local/share/fouine/fouine.db" schema=v11
2026-12-19T09:41:23Z info initialize - 4.4 437
2026-12-19T09:41:32Z info tools/call fouine_search 473.3 3147
2026-12-19T09:43:56Z info stdin-closed - - 0
```

The columns are the timestamp, the level, the method, the tool, the duration in
milliseconds and the size of the answer in bytes. The log never contains the
text of a query, a snippet or a document path, not even in `debug`, which only
adds ignored notifications and the protocol epoch. Claude Desktop archives this
stream in a file, and writing your searches there would keep a history of them
without your knowledge.

| `FOUINE_MCP_LOG` | Effect |
|---|---|
| `quiet` | nothing at all |
| `info` | the default: start, stop, one line per request |
| `debug` | plus ignored notifications and the protocol epoch retained |

---

## Troubleshooting

### "The server does not appear"

1. Check that the binary exists and answers: `fouine --version` (or the full
   path written in the client's configuration; `fouine mcp status` shows it).
2. Check that the `--` is there in `claude mcp add`.
3. Run the server by hand. It must answer one line of JSON:
   ```sh
   printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}' \
     | fouine mcp --stdio
   ```
4. Read the log your client keeps of the server's standard error. Its first
   line gives the version, the database and the schema.

### "this Fouine index was written by a newer version"

The index was written by a newer Fouine than the binary serving MCP: the client
still starts an old `fouine`. Update it, or run `fouine mcp install` again from
the new one.

An index that is too OLD gets the mirror sentence ("this Fouine index is too
old…"): there is no migration, and the next indexing pass (`fouine index`, or
`fouined`) builds it again.

The server refuses to read such an index, and the refusal is clean: the
connection holds, `initialize` and `tools/list` answer, the tools return that
sentence as a tool error, and nothing is modified. This holds whether the index
changed version while the server was running (the check runs again every minute)
or was already in that state at startup: the server opens the index at the first
read, and a failed open is retried. The server therefore never exits silently,
which your client would only show as "server disconnected".

### "no Fouine index at …"

There is no database there yet. Add a folder and index it:

```sh
fouine root add ~/Documents/Thesis --label Thesis
fouine index
```

Here too the connection holds: the server answers, the tools return that
sentence, and as soon as the index exists it is served, without restarting the
client. This is what happens when someone configures a client before indexing
anything.

### "the index has a write-ahead log that only a writer can recover"

A Fouine index comes with two companion files, `fouine.db-wal` and
`fouine.db-shm`. A `.db` copied alone is read as it is. A `.db` copied with its
`-wal` but without its `-shm`, or left by a process killed while writing, cannot
be opened by a read command: not the assistant server, not `fouine search`, not
`fouine status`.

The fix is one command allowed to write, run once:

```sh
FOUINE_DB=/path/to/the/copy.db fouine maintain
```

then restart the client. To avoid the situation, `fouine backup <destination>`
makes a copy that is already clean, whereas `cp` copies one file out of three.

### A path does not start with `/`, and the document says `unmounted: true`

The document is on a volume that is not mounted: an unplugged external drive, a
disconnected network share. Fouine stores paths relative to their volume so that
an index survives a change of mount point; without the volume, the absolute path
cannot be rebuilt, and the path shown is the one inside the volume.

Results still come back, since the text is in the index, readable and citable.
`fouine_status` shows which root is concerned: look for `roots[].unmounted:
true`. Plug the volume back in and the absolute path returns, with no
reindexing.

### "cursor does not match these arguments"

You passed a `next_cursor` with arguments different from the ones that produced
it. The cursor carries a fingerprint of the arguments, and the refusal is
deliberate: without it you would get page 2 of a search applied to another
search's results, with gaps and duplicates, and no warning. Pass exactly the same
arguments plus `cursor`. To change a filter or a limit, start again with no
cursor.

---

## The protocol, for the curious

The server speaks two revisions of MCP in the same process, and the first
request decides which. A client that sends `initialize` gets the legacy mode
(2024-11-05 through 2025-11-25, plus `ping`); one that sends `server/discover`,
or a `_meta` carrying `io.modelcontextprotocol/protocolVersion`, gets the modern
one (2026-07-28, stateless, with `resultType`, `ttlMs` and `cacheScope`). Both
are needed: Claude Code negotiates the current revision only when
`MCP_PROTOCOL_NEGOTIATION=auto` is set, and nothing documents that Claude
Desktop negotiates it at all. A server speaking only the current revision would
work with neither client today, and one speaking only the old revision would
need rewriting in six months.

Framing is line-by-line JSON-RPC, with no header. *Request* errors (unknown
tool, argument of the wrong type) are JSON-RPC errors; *tool* errors
(incompatible schema, unmounted volume) are `isError: true` results, the form a
model can read and correct. Messages are handled one at a time, so a `ping`
received during a search waits for its answer: that is the simplest stdio
model, and it is correct. `resources/list` and `prompts/list`
answer with an empty list rather than `-32601`, so that strict clients do not
warn about an incomplete protocol.

The protocol code lives in `Sources/FouineMCPKit/`, under the MIT licence and
with no dependency, so another project can reuse it as it is. The server itself
(`Sources/FouineMCP/`) links Fouine's core and falls under the source-available
licence, as does the shipped binary. See [`LICENSING.md`](../LICENSING.md).
