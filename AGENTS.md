# Micropop

A small native macOS menu bar app in Rust, built on AppKit through `objc2`. Features (dictation, prompts, translation) sit on top of three kinds of providers (audio, text, voice).

## Project Layout

- `src/controller.rs` & `src/controller/` — Decide what happens, one file per feature plus the flows they share. `platform.rs` has the traits for what is needed from macOS, and `src/app/platform.rs` carries them out.
- `src/dictation.rs`, `src/prompting.rs` & `src/translation.rs` — The states of each feature, without interface code.
- `src/audio/`, `src/text/` & `src/voice/` — Providers, behind `AudioService`, `TextService` and `VoiceService`.
- `src/speech/` — The microphone, and a recording from start to end.
- `src/settings_model/` — The decisions behind Settings. Its pages are in `src/ui/settings_window/`.
- `src/store/` — SQLite through Diesel. Used only from the thread in `worker.rs`.
- `src/config/` — Fixed values: names, addresses, limits, defaults.
- `src/ui/` — Windows, pop-ups and the menu, made of the parts in `src/ui/components/`.
- `tests/` — Providers against local fake servers, and windows with real AppKit objects.

## Commands

- Test: `make test`, or a part of it with `cargo test --lib shortcut`
- Test one window: `cargo test --test settings` (also `popup`, `prompting`, `translation`, `history`, `menu`; no filter)
- Lint and format: `make lint`, `make format`
- Check packages: `make packages`
- Build without installing: `make build`

Run `make lint` and `make test` before calling a change done.

## Code

- Never guess the APIs of `objc2`, AppKit or Diesel. Read the locked version's source in the Cargo registry.
- Match sibling files. A new Settings page also goes into `pages` in `src/ui/settings_window.rs` and into `sidebar.rs`.
- Build only what is needed now, without extra layers. A feature never names a provider.
- Keep decisions in plain code that tests reach without AppKit. The controller runs on the main thread and never waits, except to save when quitting.
- Put shared fixed values into `src/config/`. View sizes and protocol details stay beside their code.
- Put what the owner can choose into `Settings` with a default, saved as one key and a plain text, never JSON.
- Give a new kind of History entry its own `history_` table beside `history_entries`. Write SQL only in migrations and for `PRAGMA`.
- Name actions with verbs, and yes/no questions with `is_`, `has_`, `can_` or `should_`.
- Order a file from the main functions down to the private ones they call.
- Extract a function when its name makes the caller clearer, and split a file when it has two jobs. Length is no reason. Make no `helpers`, `common` or `utils`.
- Return a `Result` for what can go wrong in use. Use `expect("why this always holds")` for what only a bug can cause, and never catch a panic.
- Prefer a type that cannot hold a wrong value over a check, and a lint over a written rule.
- Comment only on *why*. Doc comments say what is true now, not how it came to be.

## UI Components

- Build windows from `src/ui/components/`. Only tables and the model search may use controls, fonts or colors of AppKit directly.
- Reuse before adding. A new look is a method such as `small`, not a copy, and bigger parts are made of smaller ones, as in `VoiceBar`.
- Add a part when a window would otherwise need AppKit, or a second place needs the same thing.
- A part knows no feature. It is named after what it is, and takes words, values and closures, never `Settings`, an `Action` or a provider.
- Every part has `new` with closures such as `on_click`, `set` to show a state, and `view` for the layout. `set` never reports anything.
- Sizes, spaces and colors (`Ink`) stay inside the part, in light and dark.
- Every part works with the keyboard and VoiceOver, and with reduced motion. A button with only a symbol has a tip.

## Product

- Choose defaults for the average user, and models for everyday writing, not the most expensive.
- Only shortcuts that open a feature are global.
- Insert by typing, with line breaks as spaces. Use the clipboard only when the user copies or pastes.
- Keep the design minimal and native, with the logo at the top left.
- Buttons have a symbol without color. Only what deletes something is red (`Face::danger`).
- Names are on the left and actions on the right, with deleting last.
- Show every state: loading, empty, failed, missing a key. Say what to do next in short, plain words.
- Use one name for a thing on screen, in the code and in the README.
- Keep the README short and for users, without what the app already shows.

## Tests

- Name a test after the behavior it checks, and update tests when a feature changes instead of adding more.
- Never test a list or constant from the code, macOS or a package.
- Check a change with a real test, not a throwaway script.
- Never contact a real service, or use the owner's Keychain, History or clipboard.
- Test the controller on the fake platform in `src/controller/tests.rs`.
- List window tests in `run_checks!` at the end of their file, or they never run. They must not show anything or take the keyboard.

## Do Not Break

- **Saved data:** never edit a released migration; add one, and change `schema.rs` and `models/` with it. Before the first release, edit the first migration and tell the owner, as it does not run again on their database. Never run `make reset`.
- **Privacy:** never put keys, or what was said, asked, answered or translated, in a log, an error or a panic. Types that hold them use `debug_name_only!`. Keys belong only in the Keychain.
- **Deleting:** delete what the owner made only after they agree.
- **Packages:** ask the owner before adding one. It must be well established, and every locked version at least 14 days old.
