# Fouine Guide

Fouine reads the documents in the folders you choose, then finds any word in them, down to the page.
Everything stays on this computer, and none of your files is changed.

## First launch

Your home folder is ticked already; untick it to read only your documents, choose another folder, or
drop folders on the window. Hidden files, caches, project dependencies, keys and passwords are never
read, even inside a chosen folder.

## Searching

Type a few words in the field at the top. The list on the left gives the documents and the page where
each passage is; the page itself opens on the right, with the words highlighted,
each in its own colour. Above the page, each word shows how often it appears there; clicking it goes to the next one.

| Key | What it does |
|---|---|
| ↑ ↓ | previous or next document |
| Tab | next control; the list of documents is a single stop, the open document |
| Return | next passage (Shift Return: the previous one) |
| Page Up, Page Down | previous or next page |
| Alt ←, Alt → | back to what you were reading before a jump (a result, a chapter, the map, a link), and forward again; the side buttons of the mouse do the same |
| Ctrl G | next highlighted word in the page (Shift Ctrl G: the previous one) |
| Ctrl D | keep the selected sentence, or the passage, in the notebook |
| Ctrl B | show the notebook |
| Ctrl I | the reference of the page, to cite |
| Shift Ctrl C | copy the name, the page and a link that opens Fouine at this page |
| Ctrl O | open the document at this page in its application |
| Ctrl Return | show the document in its own window, to read another one next to it |
| Ctrl E | export the results |
| Ctrl F | back to the search field |
| Shift Ctrl F | search in the open document only; again, search everywhere |
| Ctrl + , Ctrl - , Ctrl 0 | zoom in, out, back to normal |
| Esc | clear the search; on an empty field, remove the filters |
| Ctrl , | settings |
| Ctrl W | close the window |
| Ctrl Q | quit Fouine |
| F1 | this guide |

Fouine searches as you type; in General, it can wait for Return instead.

Choose a document in the list and the pages that answer unfold under it; a click opens one, and **All …
pages** shows the rest. **Search inside** keeps the search to that document until you close the label in
the field. Each word of the search has its own colour, in the list and on the page.

Right-click a result or the page, or press the Menu key on a result, to open it in its application, show it in its folder,
search inside it, or copy its link or its path. You can also drag a result to another application.

Under the field, each folder shows what it holds for this search: a click keeps only that folder, a
second click brings the others back.

When Fouine knows a term in the other language, French or English, it searches for that one too and
says so under the field. A click on that line searches only your words; General turns it off for good.

A document opened without a search opens at the last page you read.

To read two documents side by side, double-click a result: it opens in its own window, at the same page
and with the same highlighted words, without the list. **Ctrl Return**, or the two sheets at the top of
the page, does it for the document you are reading. The arrows and Space scroll it, Esc closes it;
closing the main window closes them all.

A recording or a video plays above its transcript: ▶ starts it, the bar moves through it, and a click
on a time plays from there. The paragraph you hear is marked. What Fouine cannot play opens in your
player, at the same moment.

A web page (HTML) is laid out: headings, lists, tables, drawings, and its formulas as in a book. Its
pictures show too when they are stored in the page or next to it: Fouine fetches nothing from the web.
**Open** shows it in your browser.

Drop a folder that Fouine already reads on the window: the search narrows to it. Drop a folder it
does not read: Fouine asks before reading it.

## The notebook

Each passage you keep can carry a note and a topic: click **Add a note** or **Add a topic** under it.
Return saves, Shift Return starts a new line in a note, Esc cancels. Once a topic exists, the topics
appear at the top: a click shows only its passages, and what you copy (Markdown or bibliography) is
what is shown.

## The index

The bottom line speaks only when there is something to say: the index is being updated (with a bar
and Stop), or something needs you, such as a folder on a disk that is not plugged in. Click it to open
the Index tab of the settings, which says what Fouine is doing and what the index holds.

**Automatic updates.** Ticked, a small background service (`fouined`, started with your session)
follows your folders even when Fouine is closed, at the lowest priority. Unticked, the index is
updated when you ask and each time Fouine opens (General lets you turn that off).

**Scanned pages.** The service reads them while the computer is idle. **Read the scans now**, in the
Index tab, does not wait; it shows the pages read and the time left, and Stop puts the rest off.

## Folders

The Folders tab lists what Fouine reads. For each folder: rename it (the name the results and the
`folder:` filter use), show it in the file manager, remove it (your files stay where they are), read
its scanned pages first, and say what to skip: a file name, a kind of file (`*.log`) or a folder
(`Archives/`). A `.fouineignore` file in a folder is obeyed too.

## Reading

Images, sound and video files, and what is said in them, are read if you wish. Scanned pages and
speech need a recognition model: install it from the Reading tab, once; it is downloaded from its
publisher and its fingerprint is checked. Nothing else ever goes out on the network.

## System tray and quick search

With **Keep Fouine in the system tray**, a small icon tells what the index is doing and lets you
search or open Fouine; closing the window then only hides it. To search from anywhere, bind a key of
your desktop to the command `fouine-app --quick`: a small window opens, and Return opens Fouine on all
the results.

## Links and the command

A link `fouine://open?path=/a/b.pdf&page=3` opens a document at its page; `fouine://search?q=words`
runs a search. The `fouine` command does everything from a terminal: `fouine search`, `fouine status`,
`fouine doctor`, `fouine help`.

## Your AI assistant

The Assistant tab gives a request to paste into your assistant (Claude, Codex…): it installs Fouine's
MCP server, which only reads. It never changes the index and never hands over your files.

## When something goes wrong

`fouine-app --self-test` checks, in a terminal, that the index opens, that a search answers and that
every program Fouine needs is there. `fouine doctor` says more about the folders and the index.
