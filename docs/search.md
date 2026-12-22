# Searching

The syntax is the same in the app and on the command line. You never need FTS5
syntax.

- [1. Query syntax](#1-query-syntax)
- [2. What moves a page up](#2-what-moves-a-page-up)
- [3. Typing mistakes](#3-typing-mistakes)
- [4. Filters](#4-filters)
- [5. Reading a result](#5-reading-a-result)
- [6. The bench, in numbers](#6-the-bench-in-numbers)

---

## 1. Query syntax

| What you type | What it does |
|---|---|
| `nitrogen reduction` | both words (implicit AND), on the same page |
| `"ideal gas"` | exact phrase |
| `spectro*` | prefix, at least 4 letters before the `*` |
| `-biology` | exclusion, whole document: any document where the word appears is dropped |
| `near:5 nitrogen reduction` | the words within 5 words of each other |
| `folder:Thesis enthalpy` | restrict to one folder, by its label |
| `folder:"My courses" enthalpy` | the same when the label contains a space |
| `ext:pdf` | restrict to one extension |
| `name:report` | documents whose name contains "report" |
| `body:report` | "report" in the pages only; the file name does not count |
| `path:Offres` | the whole path contains this, folders included |
| `-ext:md` | exclude an extension |
| `-folder:Courses` | exclude a folder |
| `-name:draft` | exclude documents whose name matches |
| `-path:Archive` | exclude documents whose path contains this |
| `1512,50` | an amount: both spellings, with and without the thousands separator |

There are six filters, each with a French alias, because the app is available in
both languages:

| Filter | Alias | Example | What it does |
|---|---|---|---|
| `folder:` | `dossier:` | `folder:"My courses" enthalpy` | one folder, by its label |
| `ext:` | none | `ext:pdf nitrogen` | one extension; several add up. A type no document has is refused, with the ones the index holds |
| `near:` | `pres:` | `near:5 nitrogen reduction` | the words that follow, within 5 words |
| `name:` | `nom:` | `name:"analyse BP"` | the file name and its parent folder name only |
| `body:` | `texte:` | `body:report nitrogen` | an ordinary page word; the file name stops counting |
| `path:` | `chemin:` | `path:Offres nitrogen` | the whole path of the document |

Four of them also exist in the negative: `-folder:`, `-ext:`, `-name:` and
`-path:`, with the same aliases and the same quoting rules (`-folder:"My
courses"`). Like `-word`, they drop whole documents.

These four are the ones that select documents, and the other two have no
negative. Proximity is not a set of documents, and the negative of `body:word`
is `-word`. `-near:5` and `-body:report` are refused (exit 64), with a message
naming the four filters that can be excluded. Any other `-word:value` is
refused too, under the same rule as its positive form, so an unknown negative
filter never turns into a silent exclusion of a phrase.

`path:` searches the whole path; `name:` does not. The table of document names
holds the file name and the name of the folder that contains it, and nothing
more. `name:Offres` misses a document filed under `Stage/Offres/2025/…`,
because it sits one folder deeper. `path:`
matches anywhere in the path, ignoring case and accents, so `path:polymeres`
finds `Livres/Polymères/`. Several `path:` terms are all required, and `path:`
alone lists the matching documents, exactly like `name:` alone.

Accents can be typed or pasted. A path copied from the Finder or from `ls`
carries its accents in the *decomposed* form, while what you type carries them
composed. The two look identical but are different strings, so Fouine
recomposes what it receives, in the query language and in `fouine list` alike.

These prefixes belong to the query language: you type them, they are not
translated, and they are the same whatever language the app is in.

`name:` searches names, not pages. It queries the table of document names (the
file name without its extension, then the name of the folder that contains it)
with the singular and plural forms of the word, so `name:report` finds
"Reports.docx". A quoted value is a phrase, and since the tokenizer cuts on `_`
and `-`, `name:"analyse BP"` finds `RAPPORT2024__Analyse_BP_LIVRABLE`. Several
`name:` terms are all required.

- On its own (possibly with `folder:`, `ext:`, `-word` or the app's filters),
  `name:` returns the documents themselves: one line per document, opened at its
  first page that carries text. The snippet is the file name, the totals count
  documents, and the order is name relevance, then most recent. The name banner
  does not appear, since it would repeat the list.
- With words (`name:report nitrogen`), it restricts the documents the words are
  searched in: the pages that contain "nitrogen" among the documents whose name
  contains "report".

`body:` switches the file name off. Without it, a word that also appears in a
file's name pushes that file forward and shows the name banner. `body:report` is
an ordinary page word (same pages, same totals), but a single `body:` removes the name bonus and the banner for the whole query.
`body:"ideal gas"` is an exact phrase.

Curly quotes count as straight quotes. Many keyboards and editors replace typed
quotes with typographic ones, so `“ideal gas”` and `« catalysis »` would
otherwise be words surrounded by extra characters rather than exact phrases.
`“ ” „ ‟ « » ″` become `"` before any parsing, the curly apostrophe `’` becomes
`'`, and the French spaces inside the quotes are trimmed.

A word is searched without what the sentence sticks to it: the French elision
(`l'eau`, `d'hydrolyse`, `qu'une`), the English possessive (`Young's`), the
inverted pronoun (`produit-elle`) and the punctuation around it. A question can be
typed as you would write it: `rôle de l'eau dans l'hydrolyse du polyester`.
`aujourd'hui`, `presqu'île` and `Saint-Malo` stay whole, and quotes keep everything as
typed.

### French and English

A term Fouine knows is searched in the other language too: `transition vitreuse` also
finds "glass transition", and `amino acid` finds "acide aminé". The longest term wins,
so `masse molaire` is never cut into "masse" and "molaire". The first results alternate
between the two languages, starting with the one you typed; totals, filters and facets
count both.

- The terms come from a list of 42,000 French-English pairs built from Wikidata and
  shipped inside Fouine. Nothing is sent anywhere.
- A word with no known translation is still required, in both languages. A common word,
  or one with several meanings (`four`, `plomb`, `rate`, `solution`), is not translated:
  a gap is better than a wrong answer.
- A word typed with an accent is French: `adhésion` is not taken for the English
  "adhesion".
- Quotes, a `prefix*` and `near:` turn it off for the whole query: they ask for the
  words as typed. An exclusion and a filter apply to both languages, but `-word` is not
  translated.
- The tolerance for typing mistakes applies to what you typed, not to its translation.
- The command prints `also searched: glass transition`, and tags those pages
  `[translated: glass transition]`. `--no-bilingual` turns it off.

A filter that does not exist is refused with its name, rather than searched as
a word. `type:pdf` or `in:Livres` would otherwise return nothing, with no
explanation. The answer names the valid filters: exit 64 on the command line, a
tool error in the assistant server, a line under the field in the app.

```
$ fouine search 'type:pdf nitrogen' ; echo $?
Error: “type:” is not a filter — filters are dossier:/folder:, ext:, pres:/near:, nom:/name:, texte:/body:, chemin:/path:
64
```

The rule is narrow, so that it breaks nothing people actually type: it takes at
least two letters before the colon and a non-empty value that does not start
with `/`. A URL (`https://example.org`), a time (`10:30`), a one-letter notation
(`a:b`) and anything in quotes (`"Chapter:3"`) stay ordinary search terms. The
same rule applies to `-type:pdf`, with the same message: the leading `-` does
not change what the word is.

On the command line, a query that starts with a `-` has to come after `--`
(`fouine search -- '-ext:md nitrogen'`), because the argument parser reads it as
an option before Fouine sees the string. The error message shows that form.

A folder label that does not exist is refused too. Otherwise, `folder:Cour`
would filter on an unknown label and return nothing, which looks exactly like a
corpus that does not contain the term:

```
$ fouine search 'folder:Cour enthalpy' ; echo $?
fouine: unknown folder “Cour” — yours are: Cours, Livres
64
```

Case is the only tolerated difference: `folder:livres` does filter on "Livres". A
missing accent is refused, because a refusal that says what to type is more
useful than a filter on a folder you did not name. While no folder is
registered, nothing is refused, since there is nothing to compare with.

A folder's label is, by default, the last segment of its path, so "My courses"
or "Course notes" contain a space. The label then goes in quotes, after the
colon: `folder:"My courses"`. Without them, `folder:My courses` searches for
"courses" in the text and filters on a folder called "My". The app's Folders
facet never needs this syntax: it passes the label as it is.

There is no `OR` and no explicit `AND`: positive terms are always combined with
AND. An empty query, a prefix that is too short and an exclusion on its own are
refused with a message that says what to do, and, on the command line, with
exit 64, an argument error rather than a failure.

```
$ fouine search 'chr*'
Error: prefix too short, give at least 4 letters
```

`AND`, `OR` and `NOT` in capitals are refused the same way, and case matters.
They are FTS5 keywords: passed through, they would produce an SQL error and an
exit code that reads "database corrupted" for what is only a typo.

```
$ fouine search 'polymer OR catalysis' ; echo $?
Error: “OR” is a search operator, not a word: Fouine combines words with AND by
default; to exclude a word, write -word (put it in quotes to search for the word
itself)
64
```

In lower case they are ordinary words and stay searchable; `"OR"` in quotes
searches for the word itself. `NEAR` is an FTS5 operator only when followed by a
parenthesis, so `nitrogen NEAR carbon` searches for the word "near".

The exclusion covers the whole document rather than the page: `enthalpy
-biology` drops every document where "biology" appears anywhere, even a hundred
pages from the hit. That is what you expect from a thematic filter.

Accents are ignored when indexing and when searching: `polymere` and `polymère`
are the same query.

A word stands for its plural. A word typed in the singular also finds the plural,
and the other way round: `polymere` finds "polymères", `liaisons` finds
"liaison", `metal` finds "métaux". This is grammar applied to the query, not
fuzzy matching. Short words are protected: under five letters, a word ending in
-s keeps its s (`mois`, `fois`, `pays`, `sens`, `bras`), and a short list
protects `temps`, `corps`, `cours`, `fonds`. The cost is that at four letters
`lois` does not find `loi`: type the singular. A quoted phrase, a `*` prefix,
the words of a `near:` and a `--raw-fts` string are never inflected. In a
bilingual library, a French word whose plural is a common English word raises
the total, and the Languages facet separates them. `fouine search '<query>'
--no-morphology` turns this off.

An amount is found in both its spellings. French documents write "1 512,50 €"
with a narrow no-break space, which the tokenizer cuts into two tokens. A number
with a decimal part and at least four digits before the comma is therefore
searched under both forms. There is no variant for a three-digit number or a
year: `2003` would become `"2 003"`, and the year is the number people type most
often.

For the cases the simple syntax does not cover, `--raw-fts` passes the string
straight to FTS5:

```sh
fouine search 'NEAR(nitrogen reduction, 3)' --raw-fts
fouine search 'chemistry NOT organic' --raw-fts
```

Pagination on the command line is `--limit N` (10 by default) and `--offset N`;
the output ends with `more: --offset N` when more pages follow, and the JSON
carries `next_offset`.

A prefix needs four letters before the `*` because the database has no prefix
index: `prefix='2 3'` was removed because it cost 480 MB. A short prefix
therefore sweeps a disproportionate share of the vocabulary.

---

## 2. What moves a page up

Six rules change the order of the results. None of them changes which pages are
found: the announced totals, the facets and the pages themselves are the same
with or without them. Each has a command-line flag that disarms it, for
calibration.

| Rule | What it does | Flag |
|---|---|---|
| Exact phrase | on `free energy`, the page carrying the two words in a row goes ahead of the one that has them thirty words apart | `--no-proximity` |
| Nearby words | within about a dozen words of each other, the page moves up as well, a little less | `--no-proximity` |
| Name of the file or folder | from two words on, the pages of a "Polymers.pdf" (or of anything filed under a "Polymers" folder) go ahead of an isolated mention in an unrelated book. On a single word, nothing moves: one book would fill the screen | `--no-proximity` |
| The form you typed | a page carrying the word exactly as you typed it goes ahead of one carrying only an inflected form. Both stay findable | `--no-typed-form` |
| One document does not take the whole screen | the three best pages of each document compete at full strength, and the following ones count for half. They do not disappear, they come after the other documents. Measured on the reference corpus, this takes a screen from 5.5 to 6.4 distinct documents | `--no-diversity` |
| Tables of contents move down | the text of the first fifty results is read again, and the ones that are contents pages, indexes or keyword lists go behind the others. Nothing is removed | `--no-demote-toc` |

These rules stay out of the way when the query already says what you want: a
quoted phrase, a `near:` or a `spectro*` prefix keeps the ranking you asked for.

A page counts as a contents page when two of three signs are present: at least
30 % of its non-empty lines end in a page number, at least 5 % of its characters
are leader dots or tabs, or its shape is a list (40 % of lines under six words,
or very few distinct words per word). The verdict is based on the whole page,
never on the snippet. Known limitation: a glossary with short entries,
cross-references and trailing page numbers has the shape of an index, and gets
moved down.

**When few pages contain all your words, the search keeps those that contain
most of them.** Fouine requires every word on the same page, function words
included, and that costs recall: `how to measure the heat released by a
reaction` returns 0 pages where `the heat released by a reaction` returns 10,
and the difference is "how" and "measure", not the subject. So when the strict search
returns fewer than ten pages and the query has at least three bare words, the
search runs again, requiring only 60 % of the words longer than three letters.
Pages that contain every word keep the lead; the others follow, ranked as usual,
and a line explains it: *"Few pages carry all your words: here are also the
pages that carry most of them."*

Function words are never required, whatever their length: about eighty French
and English ones ("dans", "avec", "pour", "cette", "with", "that", "which"…)
are left out of the count, on top of the three-letter rule. And a question with
more than six remaining words keeps the six longest instead of giving up: a question in plain language often has seven or eight, and
that is exactly where the strict AND fails.

Some queries stay strict: a quoted phrase, a `near:`, a `*` prefix, a `-word`
exclusion, a `name:` filter and a query restricted to one origin. They are
applied as typed. A folder, an extension, a language or a date do not disarm
this rule: otherwise the same question could return 28 pages on its own and zero
under `folder:Livres`, which is exactly how an assistant writes its queries. A
filter narrows the set of documents; it has no bearing on how many words a page
must contain. When the strict search returns ten pages or more, nothing changes,
not even one extra query. There is no setting in the app; `--no-quorum` disarms
it.

A result that comes from the loosened pass is not presented as exact: its "why
this result" says *partial* and lists the words the excerpt shows, without
concluding that the others are missing, since an excerpt proves no absence.

A bench of 42 queries and 963 human relevance judgements settles which of these
rules earn their place. The quorum gains 0.031 nDCG@10 with no query made worse.
The contents-page demotion gains 0.021, and 0.101 on prefix queries. Diversity
costs 0.010 on pages and gains 0.065 on documents, which is the number the app
shows. Morphology is the clearest win, 0.744 against 0.703.
The typed-form rule is inside the noise, and is kept because it is defensible,
not because it was measured. Every figure, its paired test and the reservations
that go with it are in "the bench, in numbers", at the end of this page.

---

## 3. Typing mistakes

Fuzzy matching is not a second search: it widens the terms of the query. For each
word that can be substituted, Fouine looks up the vocabulary and keeps the
candidates within a bounded edit distance.

- Under 6 letters, there is no widening. Short words are too close to one
  another; `gibbs` and `mayer` stay exact.
- From 6 letters, at most 12 variants are kept, and the tolerated distance
  depends on where the search widens. On scanned pages it stays 2: "rn" read as
  "m" costs two edits on a short word, and those are recognition mistakes.
  Across every document (the fallback, and `--fuzzy-scope all`), two edits on a
  six-letter word change the word: with 2, `Kenvue` would return 125 pages
  carrying "kenne", "kene", "cevue". The limit there is 1 from 6 to 8 letters,
  and 2 from 9, where two edits are still a plausible typo (`Villeurbane` →
  "Villeurbanne", 11 letters, one edit, unchanged).
- Exact matches come first: at equal relevance the exact match wins, but a dense
  and relevant fuzzy variant beats a weak exact page.
- There are no duplicates: each page appears once, with its best score.

A result found through a variant carries the `≈1` (or `≈2`) badge in the app,
and the `fuzzy_distance` field in JSON.

There are three modes (`--fuzzy`, or the sidebar selector):

| Mode | Behaviour |
|---|---|
| `off` | no expansion |
| `auto` *(default)* | expansion only when the exact query returns fewer than 20 pages |
| `on` | expansion always |

And two scopes (`--fuzzy-scope`):

| Scope | Behaviour |
|---|---|
| `ocr` *(default)* | widens only pages read from scans, where machine mistakes come from |
| `all` | the whole index |

**When a search returns nothing, it runs once more, tolerating mistakes across
every document**, and each surface says so: `No exact match — showing close
spellings from every document.` on the command line (`fuzzy_fallback: true` in
JSON), "No exact match: here are the closest spellings, in every document."
under the field in the app, and the same sentence in the assistant server's
`note`.

Four conditions must all hold: the query matched no page at all, it has at least
one parsed word (`--raw-fts` has none), mistakes are not refused (`--fuzzy
off`), and the query was not already this fallback. It costs nothing on the
normal path: there is no extra query as soon as there is one result. Measured on
a copy of a real 2.15 GB index, the fallback adds about 4 ms, and only when the
first pass found nothing.

Widening also happens without the fallback. In `auto` mode (the default), the
ordinary pass widens as soon as the exact query matches fewer than 20 pages. The
JSON then carries `fuzzy_expanded: true` whenever a result shown carries a close
spelling, and the command line prints *"some results carry a close spelling of
your word, not the word itself — see why.found"*.

Results from the fallback all carry a distance, so they are close spellings
rather than the words you asked for.

---

## 4. Filters

The app computes five facets, plus Dated when results carry a date of their own,
and shows the first twelve values of each. Two of them, Modified in and Dated,
do not re-run the query, and their tooltips say so:

| Facet | Behaviour |
|---|---|
| Folders | a real filtered query on the folder |
| File types | a real filtered query on the extension |
| Languages | a real filtered query on the document's language |
| Text origin | a real filtered query on the origin of the page: typed text, scanned and read by Fouine, recognised before Fouine, transcribed from the audio |
| Dated | the year the document itself carries, when it carries one; filters the results already loaded |
| Modified in | filters the results already loaded |

Text origin is the only facet that applies to the page rather than the document:
origins are stored per page, and one book can mix typed pages and scanned
plates. The origins partition the pages: asking for one never returns another.

The Languages facet appears only when the results contain at least two
languages, since a monolingual corpus has no choice to offer. Codes are shown
under the name the system gives them in your language, and documents whose
language could not be determined form the "language not determined" value.

Dated is the year written in the document itself (PDF, Word, EPUB, email,
photo), as opposed to Modified in, which counts the last modification of the
file. A book from 2003 copied onto the disk in 2024 falls under 2024 in one and
2003 in the other. The date is read when the document is indexed, and only then:
a document already indexed without one gets one only if it is indexed again.

On the command line, `--facet doc_year|modified_year|folder|ext|source|lang`
adds the counts to the result (and to the `facets` key of the JSON); `--lang fr`
(repeatable, `und` for undetermined), `--since YYYY-MM-DD` and `--source
native|ocr|transcript` filter. The assistant server has `lang` and `source`.

`doc_year` comes first on purpose: it is the year the document carries, the one
people mean by "a book from 2003". `modified_year` is the year the file was last
modified, which on a real corpus puts most of the index in the year it was
copied onto the disk.

### Quick filters

Above the facets, four chips cover the filters people use most often:

| Chip | What it does |
|---|---|
| Modified this year | a real query: documents modified since 1 January |
| Modified in the last 5 years | a real query: since 1 January four years ago |
| PDF only | a real query on the extension |
| Scans only | a real query on the origin of the page |

Date windows are calendar years, like the Modified in facet: "this year" means
"since 1 January", not "the last twelve months". The two date chips exclude each
other, and an active chip turns off with a click.

The chips are not an extra filter: they drive the same state as the facets.
Unticking "pdf" in File types turns off the **PDF only** chip, and **Clear all**
removes them all.

---

## 5. Reading a result

The percentage in front of a line is relative. `fouine search` prints `100 %`,
`86 %`, `81 %`: each result's score as a share of the best one in that answer.
It means nothing absolute. 100 % means "nothing here scores higher", never "this
is the answer", and the same page can be 100 % for one query and 40 % for
another. The assistant server and `search --json` return the same number
(`relevance_pct`), from one shared computation. When the quorum has widened a
search, the pages that contain every word stay at the top of the list even if
another scores higher.

In the app, each result line shows:

- the snippet, with one colour per term of the query;
- the page number;
- an origin icon: typed text, read by Fouine from a scan, recognised before
  Fouine, or a sound wave for a page transcribed from a recording;
- the `≈1` / `≈2` badge if the result came from a fuzzy variant.

The preview on the right is a real PDF view positioned on the page found. On a
typed page, PDFKit selects the occurrences; on a scanned page, the boxes recorded
during recognition are drawn as highlights. Comic archives, `docx`, `pptx` and
`xlsx` are rendered as images.

Highlighting marks whole words, at the same boundaries as the tokenizer
(anything that is neither letter nor digit, the apostrophe included), so "or"
gets no colour inside "sort". A prefix (`spectro*`) covers the word to its end,
which is what it means.

Every other format (`txt`, `md`, `html`, `epub`, `rtf`, `djvu`…) shows the
indexed text of the page, terms highlighted in the same colours, selectable and
copyable, with arrows to move through the pages of the document that carry text.
That text comes from the database rather than from the file, so the preview
works when the volume is unplugged or the permission refused. "Preview not
available for this format" appears only when the database has nothing for that
page, typically a scanned page still waiting to be read.

### Why this result

Under the snippet of the selected result, and only that one, a grey line gives
the reason the page is there:

| What happened | What the line says |
|---|---|
| all your words are on the page | "Found because this page contains “kinetics” and “chemistry”." |
| only some of them | "Found because this page contains “energy”; “free” is not on it." |
| a close spelling | "Found with a close spelling: “converslon” → “conversion”." |

The line shows no number: "≈2" says no more than "a close spelling", and the
tooltips of the `≈` badge keep the figures
for anyone who wants them. The words quoted are yours, inside the quotation
marks of your language, and an excluded term is never named, since that would
show exactly what you asked to leave out.

A line on every result would make a wall of text, so the sentence is computed
when you select a result, on the indexed text of the page, off the main thread,
and it disappears before the next one is read. VoiceOver reads it in the line's
value, with the snippet.

The app is the only surface that reads the whole page, so it is the only one
that can say a word is not on it. `fouine search --json` and the assistant server
publish the same verdict in a `why` object, computed on the snippet: see
[the command line](cli.md) and [the assistant server](mcp.md).

**Search inside this document…** restricts the query to the current document
(`--in <doc_id>` on the command line).

The **Sort by** menu (relevance, modification date, name, path) reorders the
documents found, and the choice is remembered. How much of the result set a sort
covers is described in [the guide](app.md#sorting).

**File ▸ Export the results…** (⇧⌘E) writes the loaded results as CSV, JSON or
Markdown. The panel states how many lines will be exported, out of what total.

The global shortcut ⌥⌘F brings the cursor back to the search field from any app.
It needs no accessibility permission, and if the system refuses it, the app works
without it.

---

## 6. The bench, in numbers

None of the ranking rules above can be decided without human judgements. The
tooling lives in [`Tools/ranking/`](../Tools/ranking/README.md). `pool.py` runs a set of queries
against several configurations and pools the results into a sheet to annotate.
`annotate.py` collects the ratings at the terminal (one keystroke per page, with
the text of the page in front of you). `evaluate.py` computes nDCG@10, P@10 and
MRR, per page and per document, with a paired test against a reference system
that says whether a difference holds. Count two to three hours of annotation,
starting with the queries the configurations rank differently.

The bench has 42 queries (exact terms, phrases, prefixes, paraphrases,
multi-word questions, OCR typos, and five deliberately absurd ones), rated 0
(irrelevant), 1 (useful) or 2 (what I needed). There were 790 judgements on
09/09/2026, and 963 after the 149 new candidates raised by the quorum and the
contents-page demotion were read on 11/09/2026. **A candidate nobody has judged
counts as 0**, which is why a new ranking has to be pooled and judged again
before its figures can be trusted.

### The two ranking rules, judged then armed (11/09/2026)

| Rule | nDCG@10 | per document | won / equal / lost | p |
|---|---:|---:|---:|---:|
| quorum | **+0.031** | +0.032 | 6 / 43 / 0 | 0.040 |
| contents pages moved down | **+0.021** | +0.014 | 13 / 33 / 3 | 0.019 |
| both together | **+0.052** | n/a | n/a | < 0.001 |

The quorum never pushes down a page already found: it adds pages underneath, and
what it adds is mostly *useful* (rated 1) rather than *the answer*. That is a
recall gain, and ten mediocre results including one good one beat an empty page.
The demotion pays off most on prefix queries, +0.101, the clearest case being
`polymer*` at 0.312 → 0.806: six contents pages and two indexes leave the top
ten, and the four pages about the subject move up. Its one real loss is
`chromato*` (−0.103): the IUPAC Compendium glossary, with short entries,
cross-references and trailing page numbers, has the shape of an index.

### Speed (19/12/2026)

The 159 queries of the oracle (49 default, 49 without options, 15 second pages,
10 fuzzy, 36 facets) are the answers of the former macOS build on a 2.8 GB
index. `crates/fouine-core/examples/oracle.rs` replays them against a copy of
that index brought to the current schema (`--convert`): a measuring tool for
the ranking, not a format to keep. Release build, each query timed five times
in one process and its median kept, five passes alternated with the previous
build on a Ryzen 5 2600 shared with other work.

| Build | median | p95 | total |
|---|---:|---:|---:|
| macOS build, on its Mac | 45.8 ms | 319 ms | 13.9 s |
| Rust, first port | 17.0 ms | 109 ms | 4.6 s |
| Rust, 18/12 (schema v11, parallel scan) | 9.4 ms | 56 ms | 2.6 s |
| Rust, 19/12 | **8.7 ms** | 58 ms | **2.5 s** |

The last two rows come from the same five alternated passes. All 159 answers
stay identical (same pages in the same order, same totals and facets): the
ranking did not move, so the judged figures above still hold. The ratings were
not on the measuring machine and were not rerun.

**The ranking is kept.** `Store::search` keeps the whole ranking of its last
four queries (24 bytes a page), for as long as nothing is written to the index
(`PRAGMA data_version`). The same query with another `offset`, `limit` or
snippet length, `Store::counts` and `Store::facets` read it instead of
searching again: nothing to call, and nothing kept for a program that runs one
search and leaves (`Store::one_shot`, what `fouine search` does). The next 50
results of `the of` (350 000 pages): 62 → 7.5 ms; of two words on 37 000 pages:
69 → 3.8 ms; of six prefix queries: 5.7–33 → 2.3–9.7 ms (what is left is the
snippets, for which FTS5 plays a prefix again). A search followed by its six
facets: 188 → 118 ms and 175 → 82 ms.

**19/12, the rest.** The four probes behind the bonuses (phrase, proximity,
name, typed form) each run on their own reader: two frequent words on 37 000
pages, 75 → 49 ms. A lone phrase with no filter (a prefix above all) takes its
IDF from the number of pages read and FTS5's own totals instead of playing
itself a second time, and its snippets are cut in rowid ranges read in
parallel: six prefix queries, 8.4/22.4/10.7/32.4/28.6/16.9 →
7.0/18.5/9.7/25.8/24.2/13.0 ms. `the of` did not move (65 ms): every page found
must be scored. Not done: a prefix expanded into its words for the snippets
(slower, and other snippets).

What paid: one pass over FTS5, then score, document diversity and the slice
computed in Rust (SQLite ranked every matching page with a window function);
trigram neighbours read as a stream; no bm25 for the counts of a widened search;
snippets, contents-page detection and the neighbours of each fuzzy word spread
over pooled readers. Measured without gain and dropped: `mmap_size` and
`cache_size`, the two fuzzy branches scanned in parallel.

**Schema v11** keeps each word's length in the rowid of the trigram vocabulary
(`rank × 64 + length`), so a neighbour of the wrong length is set aside without
reading its text: the fuzzy queries went from 34 to 24 ms (median, six passes).

**Prefixes, and frequent words.** FTS5 has no prefix index worth having (one
serves a single prefix length and costs nearly a copy of the postings), so
`spectro*` reads the postings of every word it covers, 25 000 to 35 000 pages,
and bm25 costs 1 to 1.5 µs a page; a common word costs the same. That cost is
now split: the index is cut into sixteen ranges holding as many pages each; a
search that has found 2 000 pages stops there and its readers (one per core,
six at most: eight gained nothing) take what is left of those ranges one after
the other, a prefix one range per reader. A lighter search stays one read and
does not even look up the ranges, which costs a fresh `fouine search` 2 ms.
Before → after the first split: the twelve prefix queries of the oracle
38 → 27 ms (median), the heaviest plain queries 51 → 39 ms, light queries
unchanged (4.5 → 4.8 ms). Cutting by rowid quarters instead gained nothing:
93 % of the pages sit in the first quarter.

**bm25, redone.** FTS5's bm25 reads the length of each page with one SQL
lookup (0.8 µs, more than the rest of the formula) and builds a sorted list of
every occurrence. `fouine_bm25` (`store/bm25.rs`, an FTS5 function) does the
same arithmetic in the same order, so every score is equal to the bit
(`meme_score_que_fts5`), but reads the lengths with a cursor that walks
`page_fts_docsize` alongside the pages found, and counts each word's
occurrences on the bytes of its position list. A heavy search no longer waits
for the IDF (20 ms for two words found everywhere): its ranges store each
page's frequencies and length while one more reader computes the IDF, and the
scores are made after. Two words found on most pages (`the of`, 350 000 pages)
went from 215 to about 80 ms for the first 40 results, two words on 130 000
pages from 75 to 35 ms; light queries are unchanged. An exact ranking cannot
stop early: no bound on a page's score is known before its words are counted,
so every page found is scored.

**Counts.** Each facet sorted every page found in SQL and read its document
one page at a time, a third of a second per facet for `the of`. The pages are
now read without scores, in the same parallel ranges, and counted in Rust;
`Store::counts` serves several facets and the pages per document from one
read. The six facets and the pages per document of `the of`: 2.4 s → 81 ms.
Same results on the 159 oracle queries and the frequent words.
