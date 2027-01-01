<p align="center">
  <img src=".github/assets/logo.png" width="128" alt="Micropop's icon">
</p>

<h1 align="center">Micropop</h1>

<p align="center">
  Dictate, translate and ask AI from any app on your Mac.<br>
  A shortcut opens a small pop-up. One more key puts the result where your cursor was.
</p>

<p align="center">
  <a href="https://github.com/ostapchenko/micropop/actions/workflows/ci.yml"><img src="https://github.com/ostapchenko/micropop/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <a href="#build-and-install"><img src="https://img.shields.io/badge/macOS-26%2B-black?logo=apple" alt="macOS 26+"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Rust-2024-orange?logo=rust" alt="Rust 2024"></a>
</p>

<p align="center">
  <a href="#build-and-install">Install</a> ·
  <a href="#first-use">First use</a> ·
  <a href="#dictating">Guide</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#development">Development</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/translation-dark.png">
    <img src=".github/assets/translation-light.png" width="716" alt="A translation from English on the left to Ukrainian on the right">
  </picture>
</p>

## What it does

| | Shortcut | |
|---|---|---|
| 🎙️ **[Dictate](#dictating)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>M</kbd> | Speak, check the text, and have it typed into the app you came from |
| 🌍 **[Translate](#translating)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>T</kbd> | Write, paste or speak on the left, and read the translation on the right |
| ✍️ **[Refine a message](#conversations)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>E</kbd> | Select a text anywhere, and let AI improve it |
| 💬 **[Ask a question](#conversations)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>Q</kbd> | Get a short answer, with code and tables, and follow up |

- **Small and native.** Written in Rust on AppKit. It lives in the menu bar and has no Dock icon.
- **Your own keys.** They are kept in the Keychain, and text goes straight from your Mac to the service you chose.
- **Your choice of AI.** [Claude](https://platform.claude.com), [OpenAI](https://platform.openai.com), or [Ollama](https://ollama.com) on your own Mac, also a different one for each feature.
- **Listen instead of reading**, with the voices of macOS or Deepgram.
- **One History** of everything, kept for as long as you want.

## What you need

- macOS 26 on Apple silicon
- A [Deepgram](https://deepgram.com) API key for speech
- An API key for Claude or OpenAI, or Ollama running on your Mac, for conversations and translations

## Download

1. Download the zip from the newest [release](https://github.com/ostapchenko/micropop/releases), open it and move Micropop to Applications.
2. Open Micropop. macOS blocks it, because Apple has not checked it.
3. In System Settings > Privacy & Security, scroll down, click Open Anyway next to Micropop and confirm.

After an update, do the same again. macOS may also ask again for the microphone and for your saved keys. If Micropop can no longer type into other apps, remove it from System Settings > Privacy & Security > Accessibility and allow it again. An app you build yourself does not have these limits.

## Build and install

You need Rust, `cargo-deny` (`cargo install --locked cargo-deny`), Python 3.11 or later, and an Apple Development certificate in your Keychain. Xcode creates one for a free Apple account: Settings > Accounts > Manage Certificates.

```sh
git clone https://github.com/ostapchenko/micropop.git
cd micropop
make install  # builds, signs, puts the app in /Applications and opens it
make clean    # deletes the build files, which can take several GB
```

Quit Micropop before installing. If anything fails, the installed app stays as it was.

macOS may ask for your login password when the certificate is first used, and once when the installed app first reads the saved API key from the Keychain. Choose Always Allow both times.

## First use

1. **Open Micropop.** It opens a pop-up and says that no key is saved.
2. **Add the key.** Click Open Settings, paste your Deepgram key and click Save. Test tells you whether Deepgram accepts it. You can also choose your languages here.
3. **Allow the microphone.** macOS asks the first time you dictate.
4. **Allow Accessibility.** macOS asks the first time you insert text, because Micropop types it for you. Without it, you copy the text and paste it yourself.

## Dictating

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/dictation-dark.png">
    <img src=".github/assets/dictation-light.png" width="480" alt="A finished dictation that can be edited, inserted or copied">
  </picture>
</p>

Press Control+Shift+M, choose Dictate in the menu bar, or open Micropop again. Press the shortcut again to finish and insert in one go, from any app. You can change it in Settings > Dictation.

| Key | While listening | When finished |
|---|---|---|
| The shortcut | Finish, insert and close | Insert the text and close |
| Enter | Finish, to check or edit | Insert the text and close |
| Shift+Enter | – | Add a line |
| Command+C | Finish, copy everything and close | Copy the selection, or everything, and close |
| Esc | Cancel and close | Close |

<details>
<summary><b>Good to know</b></summary>

- You can switch to another app while the pop-up is open. Pressing a feature's shortcut again brings its pop-up back with everything in it: a conversation or translation just gets the keyboard, and a dictation finishes and is inserted where your cursor is now.
- Pressing Enter twice quickly also finishes and inserts. The shortcut does not insert a dictation that failed: it only brings it forward.
- Text is inserted by typing it, about 100 characters a second, with line breaks and tabs turned into spaces. To keep them, copy the text and paste it. Typing stops if you switch to another app, and pauses while you hold Command, Control, Option or Shift.
- The menu at the top right chooses the microphone, also while you speak. Your choice is remembered. If that microphone is not connected, the system default is used.
- Settings > Audio has three ways to use languages. **Automatic** recognizes any language, also mixed. **Mix up to 3** is for mixing languages: Deepgram prefers the chosen ones but may still recognize others. **One at a time** recognizes only the language shown at the top of the pop-up, where you can switch it, also while you speak. Your last choice is remembered and is used for dictating in conversations too.
- Command+, opens Settings, Command+H opens History and Command+Q quits Micropop while the pop-up or one of these windows has the keyboard. Opening Settings cancels a dictation that is still listening, and turns off the microphone of a conversation; what you said so far stays in History or in the text box. A dictation goes on while History is open. Quitting ends it and keeps the text in History.
- Settings > General can open Micropop when you log in. It then waits in the menu bar and does not open a dictation. Settings > Dictation says whether opening it yourself starts one.
- Settings > General can also play a soft sound when listening starts and stops.
- Settings > General shows whether macOS allows Micropop to use the microphone and to type into other apps (Accessibility), and helps you allow them.
- About Micropop in the menu bar shows the version and a link to the website.
- If the pop-up covers something, drag it by any empty spot, or by the text while you speak. It stays there for that dictation; the next one opens in the usual place, on the screen with the mouse pointer.
- While Micropop listens, a wave moves with your voice. If it stays flat while you speak, check the microphone.
- Finished text can be edited before you insert it, and the speaker button reads it aloud.
- Dictation finishes by itself after two minutes without new words, and when the Mac is locked, goes to sleep or switches to another user. Nothing is inserted then.
- Every dictation with words is kept in History, also canceled and failed ones.

</details>

## Conversations

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/conversation-dark.png">
    <img src=".github/assets/conversation-light.png" width="560" alt="An answer with a code block and a list">
  </picture>
</p>

Each prompt has its own shortcut, and New Conversation in the menu bar lists them all. Two come ready-made:

| Prompt | Shortcut | What it does |
|---|---|---|
| Refine message | Control+Shift+E | Improves a message you wrote, and then follows your requests, such as "warmer" |
| Quick question | Control+Shift+Q | Answers briefly |

Before the first one, open Settings > Text, choose a provider and save its key. Ollama needs no key, but you have to choose a model. Type in the Model field to search the list; the arrow keys and Return, or a click, choose one.

| Key | What it does |
|---|---|
| Enter | Sends your text. In an empty box, or with the cursor in the latest answer, it inserts that answer and closes |
| Shift+Enter | Adds a line |
| Command+C | Copies what is selected. With nothing selected, it copies the latest answer and closes |
| Command+V | Pastes into the text box, or into the latest answer while you edit it |
| Esc | Stops the microphone or the answer. Otherwise it closes |
| The dictation shortcut, or the microphone button | Starts and stops dictating into the text box |

<details>
<summary><b>Good to know</b></summary>

- Your messages are in bubbles on the right, and answers are on the left. Answers are typed out as they arrive; moving dots show that more is coming. With macOS's Reduce motion setting, text appears at once and the dots only glow.
- The symbols below an answer copy it, read it aloud or insert it. The round button sends your message, or stops the answer. Hold the mouse over a symbol to see what it does and which key does the same.
- Answers are shown with their formatting: code blocks, lists, headings, tables, quotes and links. Copying and inserting give plain text, without the Markdown marks.
- The pencil below the latest answer opens its Markdown for editing; the check mark or Esc ends that. What you ask next is based on your version.
- If an answer fails or is stopped, Try Again asks for it once more. Nothing is sent again by itself.
- Only one pop-up is open at a time. Dictating into another app closes the conversation, but History keeps it.
- Text you have not sent is kept until Micropop quits, and is there when you open that prompt or conversation again.
- A prompt's shortcut puts the text selected in the app in front into the text box. It is sent only when you press Enter. Settings > Conversations can turn this off, and can give conversations a provider and model of their own.
- In Settings > Conversations you can add, edit, reorder and delete prompts. An open conversation keeps the instructions it started with.
- Conversations are in History and can be continued there.

</details>

## Translating

Press Control+Shift+T, or choose Translate in the menu bar. Write, paste or dictate on the left, and the translation appears on the right when you pause.

| Key | What it does |
|---|---|
| Enter | Translates what has changed. Once the translation is complete, it inserts it and closes. Pressed while it arrives, it inserts as soon as all of it is there |
| Shift+Enter | Adds a line |
| Command+S, or the round button | Swaps the languages and the texts |
| Command+C | Copies what is selected. With nothing selected, it copies the translation and closes |
| Command+V | Pastes on the left |
| Esc | Stops the microphone. Otherwise it closes |
| The dictation shortcut, or the microphone button | Starts and stops dictating on the left |

<details>
<summary><b>Good to know</b></summary>

- The menus above the two sides choose the languages, and your last choice is remembered. Detect Language finds out what the text is in.
- Dictating recognizes the language chosen on the left. With Detect Language, up to three languages are hints for Deepgram; with more, it recognizes any.
- The shortcut fills in the text selected in the app in front. If you translate while typing, it is sent at once.
- Settings > Translation has the shortcut, 2 to 10 languages to offer, the tone, and a provider and model for translations. It can also turn off translating while you type and using the selected text.
- A translation is in History as soon as it is complete. Changing the text updates it there; another text or language gets an entry of its own. A text that was not translated is there again when you open the next one, until Micropop quits.

</details>

## Listening

The speaker button reads a finished dictation, an answer, or either side of a translation aloud; click it again to stop. It also stops when the text changes, the pop-up closes or you start to dictate.

Settings > Audio chooses the voice. macOS is free and reads on your Mac; you can add voices under Accessibility in System Settings. Deepgram sounds more natural, uses the key you saved for it, and charges for each text. macOS reads the languages that Deepgram has no voice for.

## History

History lists dictations, conversations and translations together, newest first. All, Dictations, Conversations and Translations at the top narrow it down, and Clear All deletes what is listed there.

Settings > General says how long History is kept: forever at first, or from 7 days to a year. Older entries are deleted, and a conversation's time starts again with each message. Choosing a shorter time asks before it deletes anything.

## Privacy

- While the microphone is on, audio goes to Deepgram over an encrypted connection. It is never written to disk.
- In a conversation, your messages, the answers so far and the prompt's instructions go to the chosen service when you press Enter or click Try Again, over an encrypted connection. With Ollama they stay on your Mac, except for models that Ollama runs in its cloud.
- A translation goes to the chosen service whenever you pause, including text filled in from your selection, or only when you press Enter if you turn off translating while typing.
- The selected text is read only when you press a shortcut that uses it, and never while a password field is in use.
- A text you listen to stays on your Mac with the macOS voices. With Deepgram's, it is sent there.
- OpenAI is asked not to store the answers. Each service's own terms say how long it keeps what you send; Claude Opus 5.6, the default model, requires 30 days.
- AI can only answer with text. It has no access to your files, apps or the web.
- Text goes on the clipboard only when you copy it. Clipboard managers, such as Raycast's clipboard history, can then keep it.
- Micropop never reads the clipboard, except when you paste.
- History can be read only by your macOS account, but it is not encrypted separately.
- Deleted text is overwritten in the database file. This is not guaranteed for the database's short-lived journal file.
- Keys, dictated text, conversations and translations are never logged.

## Your data

| What | Where |
|---|---|
| API keys | The login Keychain, under `com.ostapchen.micropop` |
| History and settings | `~/Library/Application Support/Micropop/` |

To remove everything:

1. In Settings > General, turn off Open at login.
2. In Settings, press Delete in each key field and click Save. This removes the keys from the Keychain. Each provider in Audio and Text has a key of its own.
3. Quit Micropop.
4. Take back its permissions while macOS still knows the app:

   ```sh
   tccutil reset All com.ostapchen.micropop
   ```

5. Delete `/Applications/Micropop.app` and the folder above.

## Known limits

- Some apps do not tell macOS what is selected, such as remote desktop apps. The pop-up then opens without it.
- Code editors may complete words, brackets or quotes while text is typed into them.
- Remote desktop apps may type other characters if the remote computer uses a different keyboard layout.
- The shortcut's letter goes by its position on a US keyboard, whatever layout is active.

## Development

```sh
make check  # formatting, Clippy, tests and packages
```

GitHub runs the same checks, and a release build, for every push to `main` and every pull request, and once a week.

To release a version, set it in `Cargo.toml`, `Cargo.lock` and `packaging/Info.plist`, commit that, and push its tag:

```sh
git tag v0.1.0
git push origin v0.1.0
```

GitHub then tests and builds the app, and puts it in a new release. This app is signed without a certificate.

`make` lists the other commands. [AGENTS.md](AGENTS.md) explains how the code is organized and the rules for changing it.

The tests never contact a real service and never use your Keychain, History or clipboard. The window tests put nothing visible on the screen.

### Packages

- Every version is locked in `Cargo.lock`, must come from crates.io and must be at least 14 days old.
- None may have a known vulnerability or have been withdrawn.
- Its license must go with Micropop's MIT license.
- A package used directly must be well established, and adding one is a decision for the owner.

`make packages` checks the first three rules and needs a network connection. `make build` and `make install` run the same check first.

## License

[MIT](LICENSE). You can use, change and share Micropop, also in your own projects, as long as you keep the license text with it.
