# Micropop

This is a small native macOS menu bar app in Rust, built on AppKit through `objc2`. Features (dictation, conversations, translation) sit on top of three kinds of providers (audio, text, voice). [README.md](README.md) says what it does for its owner.

## Project Layout

- `src/app.rs` — Starts the app. `src/app/platform.rs` carries out with macOS what the controller decides.
- `src/controller.rs` — Decides what each command, key press, callback and timer leads to.
- `src/controller/` — One file per feature (`dictation.rs`, `conversation.rs`, `translation.rs`), the flows they share (`audio.rs` listens, `text.rs` asks the AI, `voice.rs` reads aloud, `selection.rs` starts with the selected text, `inserting.rs` types into other apps), and `platform.rs`, the traits for what is needed from macOS.
- `src/dictation.rs`, `src/conversation.rs` & `src/translation.rs` — The states of each feature, without any interface code. `src/draft.rs` is the text box that two of them share, with its microphone.
- `src/audio/` — Audio providers, which turn speech into text, behind `AudioService`.
- `src/text/` — Text providers, which write text, behind `TextService`.
- `src/voice/` — Voice providers, which read text aloud, behind `VoiceService` in `src/voice.rs`.
- `src/markdown.rs` — Reads the Markdown of answers with the parser of macOS. `src/ui/rich_text.rs` draws it.
- `src/speech/` — The microphone, and a recording from its start to the last word.
- `src/settings_model/` — The decisions behind Settings. Its pages are in `src/ui/settings_window/`.
- `src/store.rs` — History and settings in SQLite, with the migrations.
- `src/ui/` — Windows, pop-ups and the menu. They show what they are given and report what the owner does.
- `tests/` — Providers against local fake servers, and windows with real AppKit objects.

## Commands

- Run tests: `make test` (filter by name, e.g. `cargo test --lib shortcut`)
- Run one window test file: `cargo test --test settings` (also `popup`, `conversation`, `translation`, `history`; these take no filter)
- Lint: `make lint` (formatting and Clippy; every warning is an error)
- Format: `make format`
- Check packages: `make packages` (needs a network connection)
- Build the signed app: `make build` (puts it in `target/`, and installs nothing)

Run `make lint` and `make test` before calling a change done.

## Conventions

- Check the source of the locked version first. Never guess `objc2` or AppKit APIs from Swift, Objective-C or another version; the generated bindings in the Cargo registry say what exists and what is `unsafe`.
- Check sibling files before adding code, and match their patterns. Add a provider, feature or Settings page beside the others instead of extending one. A Settings page also goes into `pages` in `src/ui/settings_window.rs` and into the list in `sidebar.rs`.
- Follow SOLID without adding layers for it. Each file has one job, a feature sees only the traits it needs, and a feature never names a provider. Write nothing for needs that do not exist yet.
- Keep decisions in plain code that can be tested without AppKit. The controller runs on the main thread and must not wait, except to save when quitting; what takes time answers later.
- Write direct, idiomatic Rust with clear names and short functions. No `unwrap`, `expect` or `panic` outside tests. Every `unsafe` block has a `// SAFETY:` comment, and public items a short doc comment. Other comments are only for a non-obvious *why*.
- Keep text on screen short and plain. When something fails, say what to do next.

## Tests

- Name a test after the behavior it checks, such as `a_refused_shortcut_is_not_stored`. Do not test what macOS or a package does.
- Never contact a real service, and never use the owner's Keychain, History or clipboard.
- Test the controller on the fake platform in `src/controller/tests.rs`.
- List each new window test in `run_checks!` at the end of its file, or it never runs. AppKit works only on the main thread, so these files have a runner of their own. They must show nothing on the screen and must not take the keyboard.

## Do Not Break

- **Saved names:** audio providers are saved as `stt` and text providers as `chat`, in the settings and in the Keychain. Renaming them loses the owner's keys and settings.
- **Migrations:** never edit a released step of `MIGRATIONS` in `src/store.rs`. Add a new one.
- **Privacy:** never log a key, dictated text or a conversation, or put one in an error. Keys belong only in the Keychain.
- **Deleting:** what the owner made is deleted only after they agree to it.
- **Packages:** ask the owner before adding a direct one. It must be well established, and every locked version at least 14 days old.
