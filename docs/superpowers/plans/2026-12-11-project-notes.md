# Project Notes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each project gets private, named plain-text notes, listed in a fourth sidebar group and edited in the detail pane.

**Architecture:** Note names and order live in `projects.json` (`ProjectConfig.notes`); each note's text is its own file under `notes/<project slug>/` next to `projects.json`. A `Notes` type in `mothership-core` owns both and never touches the daemon. The frontend keeps unsaved text in a small drafts module that saves on a delay and flushes before the app quits.

**Tech Stack:** Rust (`mothership-core`, Tauri 2 backend), TypeScript, `@preact/signals-core`, vitest + jsdom.

**Spec:** `docs/superpowers/specs/2026-12-11-project-notes-design.md`

## Global Constraints

- Work on a branch `project-notes`, not `main`. The working tree has an unrelated uncommitted change in `app/src/terminal/view.ts` and `view.test.ts` (link opening): never stage those two files.
- Note text never goes anywhere but `<settings folder>/notes/<project slug>/<note id>.txt` (UTF-8).
- Every note command works with no daemon: nothing in the note path may call `state.manager()`.
- A note's row id is `ms-<project slug>-note-<note id>`. Commands take the project slug and this row id.
- Save delay: 500 ms after the last change.
- Copy is fixed by the spec: group title `Notes`, add label `New note`, dialog title `New Note` / field `Name` / button `Create`; menu items `Rename…`, `Delete…`; delete dialog title `Delete <name>?`, detail `The note's text is deleted for good.`, button `Delete`; quit dialog title `Couldn't save <name>`, detail `<error>\n\nQuit anyway and lose the unsaved text?`, button `Quit Anyway`.
- Every TypeScript and Rust function has an explicit return type.
- Before each commit: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and in `app/`: `npx tsc --noEmit` and `npx vitest run`. All clean.

## Review Focus

1. **Typing while a save is in flight:** the newer text must still count as unsaved and be saved next. (Task 4)
2. **Switching A → B → A before A's load returns, or with A unsaved:** a stale load is dropped, and A's unsaved text is shown, not the older text on disk. (Task 5)
3. **The open note is renamed or the sidebar refreshes:** the editor keeps its text, cursor and focus; it does not reload. (Task 5)
4. **A hand-edited `projects.json` with a slug or note id like `../x`:** read and write fail with an error and touch nothing outside `notes/`. (Task 2)
5. **Clearing a note to empty, and text with CRLF or emoji:** the empty text is saved (not skipped) and text round-trips byte for byte. (Tasks 2 and 4)

---

### Task 1: Notes in the settings model and the sidebar model

**Files:**
- Modify: `crates/mothership-core/src/config.rs`, `crates/mothership-core/src/naming.rs`, `crates/mothership-core/src/sidebar.rs`, `crates/mothership-core/src/manager.rs` (the `ProjectConfig` literal in `add_project`, the `match kind` in `reorder`)
- Test: unit tests in the same files

**Interfaces:**
- Produces:
  - `config::NoteConfig { pub id: String, pub name: String }` (same derives and `camelCase` as `CommandConfig`)
  - `ProjectConfig.notes: Vec<NoteConfig>` with `#[serde(default)]`
  - `ItemKind::Note`, `label()` = `"note"`, serialized as `"note"`. `from_label("note")` stays `None`, so a daemon session can never be a note.
  - `sidebar::ProjectSection.notes: Vec<Row>`: one row per note in config order, `id = session_name(slug, ItemKind::Note, &note.id)`, `kind = Note`, `state = NotStarted`, `busy = false`, `command_slug = None`
  - `config::order_notes(project: &mut ProjectConfig, ids: &[String])`: stable sort of `project.notes` by position of each note's row id in `ids`; unlisted notes keep their order at the end. `SessionManager::reorder` calls it for `ItemKind::Note`.

- [ ] **Step 1: Write the failing tests**
  - `config.rs`: `old_file_without_notes_loads` — a project JSON with no `notes` key deserializes with `notes == []`; `notes_round_trip` — serialize then deserialize keeps `[{id:"abc123",name:"Scratch"}]`.
  - `config.rs`: `order_notes_sorts_listed_and_keeps_the_rest` — notes `a,b,c`, ids `[ms-p-note-c, ms-p-note-a]` → `c,a,b`.
  - `naming.rs`: `note_label_is_not_a_session_kind` — `ItemKind::Note.label() == "note"`, `ItemKind::from_label("note") == None`, `session_name("p", ItemKind::Note, "abc123") == "ms-p-note-abc123"`.
  - `sidebar.rs`: `notes_are_listed_in_config_order` — two notes → `projects[0].notes` ids and names in order, state `NotStarted`; `a_session_labelled_note_is_not_a_note` — a session with labels `project=p, kind=note` leaves `projects[0].notes` empty.
- [ ] **Step 2: Run `cargo test -p mothership-core` and see them fail to compile**
- [ ] **Step 3: Implement the interfaces above.** Fix every `ProjectConfig { .. }` literal in the workspace (`grep -rn "terminal_order:"`), including test fixtures.
- [ ] **Step 4: Run the Global Constraints Rust checks; all pass**
- [ ] **Step 5: Commit** — `Add notes to the project settings and sidebar model`

---

### Task 2: The `Notes` store

**Files:**
- Create: `crates/mothership-core/src/notes.rs`
- Modify: `crates/mothership-core/src/lib.rs` (`pub mod notes;`)
- Test: unit tests in `notes.rs`, using `tempfile` (already a dev-dependency if `lib.rs` tests in `app/src-tauri` use it; otherwise add it to `mothership-core` dev-dependencies)

**Interfaces:**
- Consumes: `NoteConfig`, `ProjectConfig.notes`, `order_notes`, `ItemKind::Note`, `session_name`, `random_id`, `ConfigStore`, `AppError`. Make `manager.rs`'s `non_empty_name` `pub(crate)` and reuse it.
- Produces:

```rust
pub struct Notes { /* store: Arc<Mutex<ConfigStore>>, dir: PathBuf */ }
impl Notes {
    /// `dir` is the `notes` folder next to projects.json. Nothing is created until a write.
    pub fn new(store: Arc<Mutex<ConfigStore>>, dir: PathBuf) -> Self;
    /// Appends a note; returns its row id.
    pub fn add(&self, project: &str, name: &str) -> Result<String, AppError>;
    pub fn rename(&self, project: &str, note: &str, name: &str) -> Result<(), AppError>;
    /// Commits, then deletes the file; a failed file delete is ignored.
    pub fn delete(&self, project: &str, note: &str) -> Result<(), AppError>;
    /// "" when there is no file.
    pub fn read(&self, project: &str, note: &str) -> Result<String, AppError>;
    pub fn write(&self, project: &str, note: &str, text: &str) -> Result<(), AppError>;
    pub fn reorder(&self, project: &str, ids: &[String]) -> Result<(), AppError>;
    /// Deletes `dir/<slug>/`; errors are ignored. Call after the project left projects.json.
    pub fn remove_project_files(&self, slug: &str);
}
```

- `note` is always the row id. An unknown project or note is `AppError::NotFound`.
- Before building any path, the project slug and note id must each be non-empty and only `[a-z0-9-]`; otherwise `AppError::Invalid`.
- `write`: create `dir/<slug>/` if needed, write a temp file in it, `sync_all`, rename over `<id>.txt` (as `MothershipConfig::save` does). On Unix the folder is `0o700` and the file `0o600`.
- `add` picks `random_id()` again while the id is taken in that project.

- [ ] **Step 1: Write the failing tests** (each on a temp dir with a `ConfigStore::open` holding one project `p`)
  - `add_appends_and_returns_the_row_id`: two adds → config notes named in order, returned ids are `ms-p-note-<id>`, no file exists yet.
  - `add_refuses_an_empty_name`: `add("p", "  ")` is `Invalid`; `add_to_unknown_project_is_not_found`.
  - `rename_changes_only_the_name`; `rename_refuses_an_empty_name`.
  - `read_without_a_file_is_empty`.
  - `write_then_read_round_trips`: text `"a\r\nb 🙂\n"` reads back identical; then `write(…, "")` reads back `""` and the file exists with length 0.
  - `write_to_an_unknown_note_fails_and_creates_nothing`: `NotFound`, and `dir` has no `p` folder.
  - `delete_removes_the_entry_and_the_file`; a later `write` to that id is `NotFound`.
  - `reorder_follows_the_ids`.
  - `remove_project_files_deletes_only_that_project`: folders `p` and `q` → only `p` goes.
  - `unsafe_slug_or_id_is_refused`: config edited so the project slug is `../x` (and separately a note id `../y`): `read` and `write` return `Invalid`, and nothing exists outside `dir`.
  - `read_only_settings_block_changes_but_not_text`: with `ConfigStore::open_read_only` holding a project with one note: `add`, `rename`, `delete`, `reorder` fail; `write` then `read` succeed.
  - (unix only) `files_are_private`: after a write, folder mode `0o700`, file mode `0o600`.
- [ ] **Step 2: Run `cargo test -p mothership-core notes` and see them fail**
- [ ] **Step 3: Implement `Notes`**
- [ ] **Step 4: Run the Global Constraints Rust checks; all pass**
- [ ] **Step 5: Commit** — `Add the notes store`

---

### Task 3: Backend commands

**Files:**
- Modify: `app/src-tauri/src/state.rs` (`AppState.notes`), `app/src-tauri/src/lib.rs` (build `Notes`, register commands), `app/src-tauri/src/commands.rs`

**Interfaces:**
- Consumes: `Notes` from Task 2.
- Produces (Tauri commands, all `Result<_, AppError>`; each one that changes `projects.json` calls `state.notify_refresh()`):
  - `add_note(project: String, name: String) -> String`
  - `rename_note(project: String, note: String, name: String) -> ()`
  - `delete_note(project: String, note: String) -> ()`
  - `read_note(project: String, note: String) -> String`
  - `write_note(project: String, note: String, text: String) -> ()`
  - `reorder`: when `kind == ItemKind::Note`, call `state.notes.reorder` and do not call `state.manager()`.
  - `remove_project`: after the manager call succeeds, `state.notes.remove_project_files(&slug)`.
  - `quit() -> ()`: `app.exit(0)`. (Used by Task 6.)

- [ ] **Step 1:** `AppState::new` takes the notes folder: `AppState::new(store, home, load_error, notes_dir: PathBuf)`, builds `notes: Notes` over the same `Arc<Mutex<ConfigStore>>`. In `lib.rs` pass `config_dir.join("notes")`. Update the existing `AppState::new` callers and tests.
- [ ] **Step 2:** Add the commands and register them in `generate_handler!`.
- [ ] **Step 3: Test** in `state.rs` tests: `notes_work_without_a_manager` — a fresh `AppState` (no manager set) on a temp dir with one project: `state.notes.add`, `write`, `read` succeed while `state.manager()` is `Err(Disconnected)`.
- [ ] **Step 4: Run the Global Constraints Rust checks; all pass**
- [ ] **Step 5: Commit** — `Add note commands to the app backend`

---

### Task 4: Frontend API and the drafts module

**Files:**
- Modify: `app/src/ipc.ts`
- Create: `app/src/notes/drafts.ts`, `app/src/notes/drafts.test.ts`

**Interfaces:**
- `ipc.ts`: `ItemKind` gains `"note"`; `ProjectSection.notes: Row[]`; `api.addNote(project, name): Promise<string>`, `renameNote(project, note, name)`, `deleteNote(project, note)`, `readNote(project, note): Promise<string>`, `writeNote(project, note, text)`, `quit(): Promise<void>`.
- `drafts.ts` (module-level state; unsaved text lives here, not in the view):

```ts
export interface NoteRef { id: string; project: string; name: string }
export interface SaveFailure { id: string; name: string; error: string }
export const SAVE_DELAY_MS = 500;
/** Ids of notes whose latest text is not on disk yet. */
export const unsaved: ReadonlySignal<ReadonlySet<string>>;
/** Records `text` as the note's latest text and (re)starts its save timer. */
export function edit(note: NoteRef, text: string): void;
/** The unsaved text of a note, if any. */
export function draftOf(id: string): string | undefined;
/** Saves every unsaved note now. Resolves with the ones that failed. */
export function flush(): Promise<SaveFailure[]>;
/** Forgets a note's unsaved text and timer (it was deleted). */
export function discard(id: string): void;
/** Test hook: forgets everything. */
export function resetDrafts(): void;
```

- A timer-driven save that fails sets `banner.value = { kind: "error", text: "Couldn't save <name>: <error>" }` and leaves the note unsaved; it is tried again by the next `edit` timer or `flush`. `flush` itself does not set the banner; the caller decides. Callers that flush on switching rows, hiding or window blur (Task 5) put each failure in the banner with the same text; the quit path (Task 6) asks instead.
- One save per note at a time. A note is marked saved only if its text is still the text that save sent; otherwise it stays unsaved and is saved again.

- [ ] **Step 1: Write the failing tests** (`vi.mock("../ipc")` with `writeNote` as a `vi.fn`, fake timers, `resetDrafts()` in `beforeEach`)
  - `saves 500 ms after the last change`: `edit(n,"a")`, advance 300, `edit(n,"ab")`, advance 499 → no call; advance 1 → `writeNote("p", n.id, "ab")` once; `unsaved` then empty.
  - `saves cleared text`: after a saved `"x"`, `edit(n,"")` → `writeNote(…, "")`.
  - `flush saves at once and reports nothing on success`.
  - `flush reports failures and keeps the text`: `writeNote` rejects `"disk full"` → result `[{id, name, error: "disk full"}]`, `draftOf(id) === text`, `unsaved` has the id.
  - `a failed timed save shows the banner and is retried by the next flush`.
  - `text typed during a save stays unsaved`: `writeNote` returns a pending promise; `edit(n,"a")`, fire the timer, `edit(n,"ab")`, resolve the first save → `unsaved` still has the id; the next timer writes `"ab"`.
  - `discard drops the text and the pending save`: `edit`, `discard`, advance 500 → no `writeNote`; `flush()` → `[]`.
  - `flush saves several notes`: two notes edited → both written.
- [ ] **Step 2: Run `npx vitest run src/notes/drafts.test.ts`; fail**
- [ ] **Step 3: Implement `ipc.ts` additions and `drafts.ts`**
- [ ] **Step 4: `npx tsc --noEmit && npx vitest run`; pass.** `tsc` will flag every `ProjectSection` literal missing `notes` in existing tests: add `notes: []`.
- [ ] **Step 5: Commit** — `Add the note API and unsaved-text handling to the app`

---

### Task 5: The Notes group and the editor

**Files:**
- Modify: `app/src/sidebar/render.ts`, `app/src/sidebar/menus.ts`, `app/src/sidebar/actions.ts`, `app/src/main.ts`, `app/src/menu.ts` (`showProject` includes notes), `app/src/styles.css`
- Create: `app/src/notes/view.ts`, `app/src/notes/view.test.ts`
- Test: also `render.test.ts`, `menus.test.ts`, `actions.test.ts`

**Interfaces:**
- Consumes: Task 4's `api.*Note`, `edit`, `draftOf`, `flush`, `discard`, `unsaved`.
- Produces:
  - `menus.ts`: `noteMenu(): MenuEntry[]` → items `rename` (`Rename…`) and `delete` (`Delete…`).
  - `actions.ts`: `newNote(section: ProjectSection): Promise<void>`, `renameNote(section, row): Promise<void>`, `deleteNote(section, row): Promise<void>`, `runNoteAction(id: string, section, row): Promise<void>`.
  - `notes/view.ts`: `mountNotes(root: HTMLElement): NotesView` with `show(note: NoteRef): void`, `hide(): void`, `focus(): void`, `dispose(): void`.

**Behaviour to build:**
- `GROUPS` gains `{ kind: "note", key: "notes", title: "Notes", add: "New note" }`, last. A note row has no status dot and no action button. The Notes `+` is not disabled by `folderMissing`. Rows whose id is in `unsaved` get class `row-unsaved` (a small dot after the name; `aria-label` gains ", unsaved").
- `newNote`: `promptText({ title: "New Note", label: "Name", confirm: "Create" })`; on a name, `api.addNote`, set `selected.value` to the returned id, then focus the editor (a `focusNote` signal or callback from `main.ts`; builder's choice). Cancel does nothing.
- `renameNote`: the existing rename prompt with the current name → `api.renameNote`.
- `deleteNote`: `confirmAction("Delete <name>?", "The note's text is deleted for good.", "Delete")`; on yes: `discard(row.id)`, clear `selected` if it is this row, `api.deleteNote`.
- `removeProject`: when `section.notes.length > 0`, append `Its N notes are deleted for good.` (`Its note is deleted for good.` for one) to the detail; on confirm, `discard` every note id of the section before `api.removeProject`.
- `render.ts` `openMenu`: a `note` row gets `noteMenu()` / `runNoteAction`. `openAddMenu`: kind `note` → `newNote(section)`. `allRows` and `main.ts`'s `rowsOf` include notes.
- `main.ts`: `#detail` holds two children, the terminal root and the notes root. In the selection effect: a note row → `terminal.hide()`, `notes.show({ id, project: <slug of its section>, name })`; a session row → `notes.hide()`, `terminal.show(row)`; nothing → both hidden. `window` `blur` → `void flush()`.
- `notes/view.ts`: one `<textarea class="note-editor" spellcheck="false">` filling the root, `aria-label` = the note's name.
  - `show(note)` for a different id: `flush()` the previous note (don't wait), then if `draftOf(note.id)` exists show it, editable; else show empty + `readOnly`, call `api.readNote`, and on reply set the text and make it editable **only if this id is still shown** (use a counter).
  - `show(note)` for the id already shown: update `aria-label` only; never touch the value, selection or focus.
  - `input` → `edit(note, textarea.value)`.
  - Failed load: banner `Couldn't open <name>: <error>`, textarea stays empty and `readOnly`.
  - `hide()`: `flush()`, hide the root, forget the shown id.
- `styles.css`: `.note-editor` uses the terminal's font stack and 13px, `light-dark()` colours matching `themeFor` in `terminal/view.ts`, no border, no resize handle, soft wrap, 4px+ padding.

- [ ] **Step 1: Write the failing tests**
  - `menus.test.ts`: `noteMenu` has exactly `rename`, `delete` with the labels above.
  - `actions.test.ts`: `newNote` — prompt returns `"Ideas"` → `addNote("p","Ideas")`, `selected` is the returned id; prompt returns `null` → no call. `deleteNote` — confirm called with the exact title/detail/button; on yes `discard` then `deleteNote`; on no neither. `removeProject` — detail contains `Its 2 notes are deleted for good.` for two notes, `Its note is deleted for good.` for one, neither sentence for none.
  - `render.test.ts`: a project with one note renders a `Notes` group after `Terminals` with the row name, no `.status` element and no `.row-action`; the Notes `+` stays enabled when `folderMissing`; a row in `unsaved` has `row-unsaved`.
  - `notes/view.test.ts` (mock `../ipc`, fake timers where needed):
    - `loads the note and becomes editable`: `readOnly` until `readNote` resolves with `"hi"`, then value `"hi"`, editable.
    - `typing records the text`: an `input` event → `draftOf(id)` is the value.
    - `drops a stale load`: `show(A)`, `show(B)`, resolve A's read with `"old"` → the textarea never shows `"old"`.
    - `shows unsaved text instead of loading`: `edit(A,"draft")` with `writeNote` rejecting, `show(B)`, `show(A)` → value `"draft"`, editable, `readNote` not called again for A.
    - `showing the same note again keeps the text and cursor`: type, set `selectionStart = 2`, `show({ ...A, name: "Renamed" })` → value and `selectionStart` unchanged, no second `readNote`, `aria-label` is `Renamed`.
    - `a failed load stays read-only and shows the banner`.
    - `switching away and hiding save at once`: type, `show(B)` → `writeNote` for A without advancing timers; same for `hide()`.
- [ ] **Step 2: Run `npx vitest run`; the new tests fail**
- [ ] **Step 3: Implement**
- [ ] **Step 4: `npx tsc --noEmit && npx vitest run`; pass**
- [ ] **Step 5: Commit** — `Show project notes in the sidebar with an editor`

---

### Task 6: Save before closing or quitting

**Files:**
- Modify: `app/src-tauri/src/lib.rs` (`close_action`, `CloseRequested`, `ExitRequested`), `app/src-tauri/src/menu.rs` (`should_prevent_exit`), `app/src/ipc.ts` (`EventMap["quit-requested"]: null`), `app/src/main.ts`, `app/src/menu.ts`
- Create: `app/src/notes/quit.ts`, `app/src/notes/quit.test.ts`
- Modify docs: `README.md`, `docs/app-check.md`

**Interfaces:**
- Consumes: `flush`, `SaveFailure`, `api.quit`, `confirmAction`.
- Produces: `quit.ts`: `saveBeforeQuit(): Promise<boolean>` — `flush()`; with no failures → `true`; otherwise for the first failure `confirmAction("Couldn't save <name>", "<error>\n\nQuit anyway and lose the unsaved text?", "Quit Anyway")` and return its answer.

**Behaviour to build:**
- Backend: a quit the user asked for (`ExitRequested` with `code: None`, and on non-macOS the main window's `CloseRequested`, which today closes the app) is prevented and the backend emits `quit-requested` to the main window instead. If the main window is hidden (macOS), show it first so a dialog can appear. If there is no main webview, exit at once. `app.exit(0)` (which carries a code) is never prevented, as today. macOS `CloseRequested` still only hides the window. While `stopping` is set, behaviour is unchanged.
  - `should_prevent_exit(stopping: bool, code: Option<i32>) -> bool` becomes true for every `code == None`; update its tests and doc comment.
  - `close_action(stopping, macos)` gains a variant `AskToQuit` returned where it returns `Close` today; its handler does `api.prevent_close()` and emits `quit-requested`. The Settings-window cleanup that `Close` did is no longer needed there, since `app.exit(0)` ends everything; remove the `Close` variant if nothing else uses it.
- Frontend `main.ts`: `on("quit-requested", …)` → `if (await saveBeforeQuit()) await api.quit();`. Ignore a second event while one is being handled.
- Frontend `menu.ts` `stopAllAndQuit`: after the existing confirmation and **before** `api.stopAllAndQuit()`, `if (!(await saveBeforeQuit())) return;`.
- `README.md`: add notes to the feature list; in "Where settings live" add a row for the notes folder on macOS and Windows (`…/app.mothership.desktop/notes/`); one sentence that notes are private to the app and never written to the project folder.
- `docs/app-check.md`: a step — create a note, type a line, quit immediately (Cmd/Ctrl+Q, and on Windows also by closing the window), reopen: the line is there.

- [ ] **Step 1: Write the failing tests**
  - `quit.test.ts`: `quits when everything saved` (flush `[]` → `true`, no dialog); `asks when a save failed` (flush `[{id,name:"Ideas",error:"disk full"}]` → `confirmAction("Couldn't save Ideas", "disk full\n\nQuit anyway and lose the unsaved text?", "Quit Anyway")`; returns the dialog's answer for both `true` and `false`).
  - `menu.test.ts`: `testStopAllSavesNotesBeforeStopping` — call order is confirm → `saveBeforeQuit` → `stopAllAndQuit`; `testStopAllIsCancelledWhenNotesCannotBeSaved` — `saveBeforeQuit` resolves `false` → `stopAllAndQuit` not called.
  - `menu.rs`: `a_plain_quit_is_always_prevented` (`should_prevent_exit(false, None)` and `(true, None)` are true; `(false, Some(0))` false).
  - `lib.rs`: update `closing_keeps_the_window_while_stopping_and_hides_only_on_macos` for `AskToQuit` on non-macOS.
- [ ] **Step 2: Run both test suites; the new tests fail**
- [ ] **Step 3: Implement, and update the docs**
- [ ] **Step 4: Run every Global Constraints check; all pass**
- [ ] **Step 5: Try it by hand** (needs a person at the keyboard; if you can't, say so in the hand-back instead of claiming it) with `cd app && npm run app:dev` (a separate daemon and settings, so the installed app is untouched): add a project, create a note, type, press Cmd+Q within half a second, reopen, confirm the text is there. Also: rename, reorder by drag, delete, and remove the project; check `…/app.mothership.desktop*/notes/` each time.
- [ ] **Step 6: Commit** — `Save notes before the app closes or quits`
