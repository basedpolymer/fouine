## Folders

The Folders tab lists what Fouine reads. For each folder: rename it (the name the results and the
`folder:` filter use), show it in Finder, remove it (your files stay where they are), read its scanned
pages first, and say what to skip: a file name, a kind of file (`*.log`) or a folder (`Archives/`). A
`.fouineignore` file in a folder is obeyed too.

macOS asks before Fouine reads Documents, Desktop, Downloads or an external disk. Refused by mistake?
Allow it in System Settings › Privacy & Security › Files and Folders › Fouine.

## Reading

Images, sound and video files, and what is said in them, are read if you wish. macOS reads scanned
pages by itself. Speech needs a recognition model: install it from the Reading tab, once; it is
downloaded from its publisher and its fingerprint is checked. Nothing else ever goes out on the network.

## Menu bar and quick search

With **Keep Fouine in the menu bar**, a small icon tells what the index is doing and lets you search or
open Fouine; closing the window then only hides it. **⌥⌘F** opens a small search window from any
application, and Return opens Fouine on all the results. General turns either of them off.

## Links and the command

A link `fouine://open?path=/a/b.pdf&page=3` opens a document at its page; `fouine://search?q=words`
runs a search. The `fouine` command does everything from Terminal: `fouine search`, `fouine status`,
`fouine doctor`, `fouine help`. It is inside the application; this makes it available everywhere:
`sudo ln -s /Applications/Fouine.app/Contents/Helpers/fouine /usr/local/bin/fouine`

## When something goes wrong

`/Applications/Fouine.app/Contents/MacOS/Fouine --self-test` checks, in Terminal, that the index opens,
that a search answers and that every program Fouine needs is there. `fouine doctor` says more about the
folders and the index.
