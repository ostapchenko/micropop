# Micropop

This is a small native macOS menu bar app in Rust, built on AppKit through `objc2`. Features (dictation, prompts, translation) sit on top of three kinds of providers (audio, text, voice). [README.md](README.md) says what it does for its owner.

## Project Layout

- `src/app.rs` — Starts the app. `src/app/platform.rs` carries out with macOS what the controller decides.
- `src/controller.rs` — Decides what each command, key press, callback and timer leads to.
- `src/controller/` — One file per feature (`dictation.rs`, `prompting.rs`, `translation.rs`), the flows they share (`audio.rs` listens, `text.rs` asks the AI, `voice.rs` reads aloud, `selection.rs` starts with the selected text, `inserting.rs` types into other apps), and `platform.rs`, the traits for what is needed from macOS.
- `src/dictation.rs`, `src/prompting.rs` & `src/translation.rs` — The states of each feature, without any interface code. `src/prompts.rs` has the prompts to choose from. `src/draft.rs` is the text box that two of them share, with its microphone.
- `src/audio/` — Audio providers, which turn speech into text, behind `AudioService`. `macos/speech.swift` is the only Swift in the app, for what Rust cannot reach; `build.rs` builds it.
- `src/text/` — Text providers, which write text, behind `TextService`.
- `src/voice/` — Voice providers, which read text aloud, behind `VoiceService` in `src/voice.rs`.
- `src/markdown.rs` — Reads the Markdown of answers with the parser of macOS. `src/ui/rich_text.rs` draws it.
- `src/speech/` — The microphone, and a recording from its start to the last word.
- `src/config/` — The fixed values, one file for each area: who the app is and its files, service addresses, limits, and what is chosen at first.
- `src/settings_model/` — The decisions behind Settings. Its pages are in `src/ui/settings_window/`.
- `src/store.rs` — Opens the SQLite database through Diesel and runs `migrations/`. In `src/store/`, `schema.rs` and `models/` follow the tables, `history.rs` and `settings.rs` read and write them, `entries.rs` saves what is still going on, and `worker.rs` is the only thread that uses the database.
- `src/ui/` — Windows, pop-ups and the menu. They show what they are given and report what the owner does.
- `src/ui/components/` — The parts they are made of: buttons, fields, labels, cards, menus, the sortable list, the `VoiceBar` at the lower left of everything that listens. Apart from tables and the model search, only these touch the controls, fonts and colors of AppKit.
- `tests/` — Providers against local fake servers, and windows with real AppKit objects.

## Commands

- Run tests: `make test` (filter by name, e.g. `cargo test --lib shortcut`)
- Run one window test file: `cargo test --test settings` (also `popup`, `prompting`, `translation`, `history`, `menu`; these take no filter)
- Lint: `make lint` (formatting and Clippy; every warning is an error)
- Format: `make format`
- Check packages: `make packages` (needs a network connection)
- Build the signed app: `make build` (puts it in `target/`, and installs nothing)

Run `make lint` and `make test` before calling a change done.

## Code

- Read the locked version's source first. Never guess the APIs of `objc2`, AppKit or Diesel. The `objc2` bindings in the Cargo registry say what exists and what is `unsafe`.
- Match sibling files. Add a provider, feature or Settings page beside the others. A page also goes into `pages` in `src/ui/settings_window.rs` and into `sidebar.rs`.
- Follow SOLID without extra layers. Each file has one job, and a feature never names a provider. Build nothing that is not needed yet.
- Build windows from `src/ui/components/`. If a part is missing, add it there, without naming a feature, and never make an `NSButton`, `NSTextField` or `NSColor` in a window.
- Fixed values that are shared or may change go into `src/config/`, also a provider's address and default model. View sizes and protocol details stay beside their code.
- What the owner can choose goes into `Settings` with a default. `src/store/settings.rs` saves it as one key and a plain text, never JSON.
- History tables start with `history_`. A new kind of entry gets a table of its own beside `history_entries`. Query with Diesel, and write SQL only in migrations and for `PRAGMA`.
- Keep decisions in plain code that tests can reach without AppKit. The controller runs on the main thread and never waits, except to save when quitting.
- Name actions with verbs, and yes/no questions with `is_`, `has_`, `can_` or `should_`. Avoid vague names like `process` or `handle_data`.
- Put the main functions first in a file, then the private ones they call, so it reads from top to bottom.
- Extract a function when its name makes the caller clearer, not to reach a length. Keep steps together when their order matters.
- Split a file when it has two jobs, not when it gets long. Make no `helpers`, `common` or `utils` files.
- Return a `Result` for what can go wrong in use: network, macOS, files, what the owner typed. What only a bug in Micropop can cause is a panic, with `expect("why this always holds")`, never `unwrap`. Rule it out with a type where that is simple, and never catch a panic to go on.
- Use types that cannot hold a wrong value. A type that stands for a checked value checks it when it is made.
- Every `unsafe` block does one unsafe thing and has a `// SAFETY:` comment. Public items have a short doc comment, which says what is true now and not how it came to be. Other comments only say *why*.
- Prefer a type or a lint over a written rule. Make an exception to a lint with `#[expect(..., reason = "...")]`, not `#[allow]`.

## Product

- Defaults are for the average user, not for the owner. Default models are for everyday writing, not the most expensive.
- Only shortcuts that open a feature are global. All other keys work only inside Micropop.
- Insert by typing, with line breaks as spaces. Use the clipboard only when the user copies or pastes.
- Design is minimal and native, in light and dark, with the logo at the top left. Add no package for looks.
- Buttons have a symbol. Symbols have no color (`Ink`), and only what deletes something is red (`Face::danger`).
- Titles and names are on the left. What can be done about them is on the right, and what deletes something is last.
- Every control shows its state: loading, empty, failed or missing a key. Say what to do next, in short and plain words.
- Use one name for a thing everywhere: on screen, in the code and in the README.
- The README is for users. Keep it short, and leave out what the app already shows and how it is released.

## Tests

- Name a test after the behavior it checks. Test features and units as they are now, never that a change was made.
- When a feature changes, update its tests instead of adding one. Never repeat a list or constant from the code, or test macOS or a package.
- Check a change with a real test, not a throwaway script.
- Never contact a real service, and never use the owner's Keychain, History or clipboard.
- Test the controller on the fake platform in `src/controller/tests.rs`.
- List window tests in `run_checks!` at the end of their file, or they never run. They must not show anything or take the keyboard.

## Do Not Break

- **Saved data:** never edit a released migration. Add one, and change `schema.rs` and `models/` with it. Before the first release, edit the first migration instead, without code or tests for old data, and tell the owner: it does not run again on a database that exists. Only the owner runs `make reset`, which deletes their data and keys.
- **Privacy:** never log keys or what was said, asked, answered or translated, or put them in an error or a panic. A type that holds them gets `debug_name_only!` or a `Debug` that leaves them out. Keys belong only in the Keychain.
- **Deleting:** delete what the owner made only after they agree.
- **Packages:** ask the owner before adding one. It must be well established, and every locked version at least 14 days old.
