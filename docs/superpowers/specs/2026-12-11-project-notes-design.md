# Project notes: design

## Intent

Each project gets **notes**: a private scratchpad for the person using the app. Notes sit in the
sidebar as a fourth group, after Agents, Commands and Terminals. They are for the user only: agents,
commands and git never see them.

## Goals

- Several named notes per project, listed under a **Notes** group in the project's sidebar section.
- Selecting a note shows a plain-text editor in the detail pane, where the terminal normally is.
- Text is saved automatically. Typed text is never lost by switching rows, closing the window or
  quitting the app.
- Create, rename, delete and reorder notes the same way as the other groups.

## Non-goals

- Markdown rendering, rich text, images, links.
- Search across notes, export, sync between machines.
- Notes that belong to no project.
- Reaching notes from `msctl` or from a session.
- Remembering cursor or scroll position between visits to a note.
- The Swift app reading or writing notes.

## Anti-goals

- Losing text the user typed.
- Note text ending up in the project folder, in a session's environment, or anywhere an agent or git
  would pick it up.
- A damaged note making `projects.json` unreadable.
- A damaged `projects.json` destroying note text. Names and order live in `projects.json` and go
  with it, but the text files stay on disk, so they can be recovered by hand or by repairing the file.

## Approaches

Where the text is saved was the one real choice.

1. **One file per note in the app's settings folder (picked).** Text in
   `notes/<project slug>/<note id>.txt` next to `projects.json`; `projects.json` holds each note's id
   and name, in display order. Autosave rewrites one small file, and a broken note can't take the
   project settings with it. Cost: two places to keep in step on delete.
2. **Text inside `projects.json`.** Less code and one file. But every autosave rewrites the whole
   settings file, and an unreadable settings file loses the notes too.
3. **Files in the project folder.** Dropped: not private.

The user picked 1.

## Design

### Storage

`ProjectConfig` gains `notes: Vec<NoteConfig>`, with `#[serde(default)]` so existing files load
unchanged. `NoteConfig` is `{ id, name }`. The vector's order is the display order, as for commands.

- `id`: `random_id()` (six characters), unique within the project.
- Text: `<settings folder>/notes/<project slug>/<id>.txt`, UTF-8, where the settings folder is the one
  holding `projects.json`. A project's slug doesn't change when it is renamed, so files never move.
- A note with no file reads as empty text. The file is created on the first save.
- Text is written like `projects.json`: temp file in the same folder, then rename. Files and folders
  are created readable by the user only (as far as the platform allows; follow what the repo already
  does for private files).
- No size limit.

Order of operations, so a failure never leaves a listed note without its text:

| Action | Steps |
|---|---|
| New note | Commit `projects.json`. No file yet. |
| Rename | Commit `projects.json` only. |
| Delete note | Commit `projects.json`, then delete the file. A failed delete is ignored. |
| Remove project | Commit `projects.json`, then delete `notes/<slug>/`. A failed delete is ignored. |

Leftover files are harmless and are never cleaned up automatically: only notes listed in
`projects.json` are ever shown or read, and ids are random, so a new project that reuses a slug
doesn't pick them up. In particular, adding a project never deletes anything under `notes/`. When
`projects.json` was unreadable and the app started empty, the old text files must survive the user
adding their projects again.

When settings are read-only (`ConfigStore::open_read_only`), creating, renaming, deleting and
reordering notes fail like every other settings change. Saving a note's text still works, because it
doesn't touch `projects.json`.

### Rows and ids

A note is a sidebar row with kind `note` and id `ms-<project slug>-note-<note id>`, the same shape as
session names, so selection, drag order and keyboard navigation work unchanged. `ProjectSection`
gains `notes`. Reusing `Row` (with a fixed state and no busy flag) or adding a smaller row type is
left to the builder.

A note is never a daemon session. A session whose labels say `kind=note` must not appear in a Notes
group; treat it like any other session the app doesn't recognise.

### Backend commands

| Command | Does |
|---|---|
| `add_note(project, name) -> id` | Adds a note with that name, at the end. Same name rules as rename. Returns the row id. |
| `rename_note(project, note, name)` | Same name rules as other rows (`non_empty_name`). Duplicate names are allowed. |
| `delete_note(project, note)` | As in the table above. |
| `read_note(project, note) -> text` | Empty string when there is no file. Error when the note isn't in `projects.json`. |
| `write_note(project, note, text)` | Error when the note isn't in `projects.json`, so a late save can't bring back a deleted note. |
| `reorder(project, "note", ids)` | Existing command, new kind. Unlisted notes keep their order at the end, as for commands. |

`project` and `note` are validated against `projects.json` before any path is built, so no argument
can point outside `notes/`.

Each change that touches `projects.json` sends the sidebar the same way the existing commands do.

**Notes don't need the daemon.** Every note command works while the daemon is disconnected, was
never reached, or has a version mismatch. So note logic must not sit behind `state.manager()`, which
fails until the first connect; it works on the shared `ConfigStore` and the notes folder directly.

### Sidebar

- A **Notes** group after Terminals, with a `+` button (label "New note"). The `+` stays enabled when
  the project folder is missing, since notes don't need the folder.
- `+` asks for the note's name first, in the same kind of dialog used to name a new agent: title
  "New Note", one required "Name" field, button "Create". Cancelling creates nothing. On Create the
  note is added, selected, and the cursor goes to the editor.
- A note row shows its name only: no status dot, no start/stop button.
- Right-click (and the keyboard menu key): **Rename…** and **Delete…**.
  - Rename uses the existing rename dialog.
  - Delete asks first: title `Delete <name>?`, detail "The note's text is deleted for good.", button
    "Delete". After deleting, nothing is selected.
- Drag to reorder within the group, like the other groups. Notes can't be dragged into another group
  or project.
- Removing a project that has notes adds a line to the existing confirmation: "Its N notes are
  deleted for good." (singular for one).

### Editor

The detail pane shows either the terminal or the note editor, never both. Selecting a note hides and
detaches the terminal exactly as selecting nothing does today; selecting a session hides the editor.

- A `<textarea>` filling the pane: the terminal's monospace font and size, colours that follow light
  and dark like the terminal theme, soft wrap, spellcheck off. No toolbar and no title; the name is in
  the sidebar.
- **Loading:** on selection the text is read with `read_note`. The editor is read-only until it
  arrives. A reply for a note that is no longer selected is dropped.
- **Saving:** 500 ms after the last change, and immediately when: another row is selected, the
  window loses focus, the window is closing, or the app is quitting (including "Stop All and Quit").
  Only changed text is saved.
- **Closing and quitting:** every unsaved note (the open one, and any kept in memory after a failed
  save) is saved before anything else happens. For "Stop All and Quit" that means before any session
  is stopped. If a save fails, the close or quit is paused and the user is asked: title
  `Couldn't save <name>`, detail the error plus "Quit anyway and lose the unsaved text?", buttons
  "Quit Anyway" and "Cancel". Cancel leaves the app open with nothing stopped.
- **Failed save:** an error banner, like other errors. The text stays in the editor, marked unsaved,
  and is saved again on the next trigger. Switching to another row still switches; the unsaved text is
  kept in memory and retried, and the banner says which note it was.
- **Failed load:** an error banner and an empty, read-only editor, so a save can't overwrite text
  that couldn't be read.
- The note being deleted or its project removed while it is open: the editor closes and any pending
  save for it is dropped.

Only the main window has an editor, so a note is never open twice.

### Docs

`README.md`: add notes to the feature list and a row for the notes folder in "Where settings live".

## Testing

- **Core (Rust):** note commands against a temp settings folder, with no daemon: create with a name, an empty name is refused, rename, delete removes the file, read of a missing file, write then read, write
  to an unknown note fails, reorder, remove project deletes the folder, add project leaves a leftover
  folder alone, read-only settings, an old `projects.json` without `notes` loads, a `kind=note` session isn't shown as a note.
- **App (vitest):** the Notes group renders and its menu and `+` call the right commands; the editor
  loads, saves after the delay, saves on switching away and on blur, drops a stale load, keeps text
  after a failed save, stays read-only after a failed load, and on quit saves first and asks when the
  save fails; the detail pane swaps between terminal
  and editor.
- **By hand:** add a line to `docs/app-check.md`: type in a note, quit at once, reopen, text is there.

## Left to the builder

- Row type for notes (reuse `Row` or a smaller one), and module layout.
- How the app waits for the last save on close and quit (the outcome is fixed above).
- Exact styling of the editor and the "unsaved" mark.
