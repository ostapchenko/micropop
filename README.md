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
  <a href="#install"><img src="https://img.shields.io/badge/macOS-26%2B-black?logo=apple" alt="macOS 26+"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Rust-2024-orange?logo=rust" alt="Rust 2024"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#using-it">Using it</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#development">Development</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/translation-dark.png">
    <img src=".github/assets/translation-light.png" width="716" alt="A translation from English on the left to Spanish on the right">
  </picture>
</p>

## What it does

| | Shortcut | |
|---|---|---|
| 🎙️ **[Dictate](#dictating)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>M</kbd> | Speak, check the text, and have it typed into the app you came from |
| 🌍 **[Translate](#translating)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>T</kbd> | Write, paste or speak on the left, and read the translation on the right |
| ✍️ **[Refine a message](#prompts)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>E</kbd> | Select a text anywhere, and let AI improve it |
| 💬 **[Ask a question](#prompts)** | <kbd>⌃</kbd> <kbd>⇧</kbd> <kbd>Q</kbd> | Get a short answer, with code and tables, and follow up |

- **Small and native.** Written in Rust on AppKit. It lives in the menu bar and has no Dock icon.
- **Your own keys.** They are kept in the Keychain, and text goes straight from your Mac to the service you chose.
- **Your choice of AI.** [Claude](https://platform.claude.com), [OpenAI](https://platform.openai.com), or [Ollama](https://ollama.com) on your own Mac, also a different one for each feature.
- **Your own prompts**, each with its own shortcut.
- **Listen instead of reading**, with the voices of macOS or Deepgram.
- **One History** of everything, kept for as long as you want.

## Install

You need macOS 26 on Apple silicon. Dictating works right away with the speech recognition of macOS, or with a [Deepgram](https://deepgram.com) API key if you prefer it. Prompts and translations need an API key for Claude or OpenAI, or Ollama running on your Mac.

### Download

1. Download the zip from the newest [release](https://github.com/ostapchenko/micropop/releases), open it and move Micropop to Applications.
2. Open Micropop. macOS blocks it, because Apple has not checked it.
3. In System Settings > Privacy & Security, scroll down, click Open Anyway next to Micropop and confirm.

After an update, do the same again. macOS may also ask again for the microphone and your saved keys. If Micropop can no longer type into other apps, remove it from the Accessibility list in Privacy & Security and allow it again.

### Build it yourself

An app you build yourself does not have these limits. You need Rust, Xcode or its Command Line Tools, `cargo-deny` (`cargo install --locked cargo-deny`), Python 3.11 or later, and an Apple Development certificate, which Xcode creates for a free Apple account under Settings > Accounts > Manage Certificates.

```sh
git clone https://github.com/ostapchenko/micropop.git
cd micropop
make install  # builds, signs, puts the app in /Applications and opens it
```

Quit Micropop before installing a new version. If macOS asks for your login password, choose Always Allow.

### First use

1. **Open Micropop**, allow the microphone and speak. macOS downloads a language the first time you use it, which can take a few minutes. Settings > Audio chooses other languages, or Deepgram.
2. **Choose the AI** for prompts and translations in Settings > Text, and save its key. Ollama needs no key, but you have to choose a model.
3. **Allow two things** in Settings > General: Microphone, to hear you, and Accessibility, to type text into other apps and to read what you selected there. Without Accessibility, you copy and paste yourself.

After that, Micropop waits in the menu bar. Settings > General can open it when you log in.

## Using it

These keys work in every pop-up:

| Key | What it does |
|---|---|
| The feature's shortcut | Opens the pop-up, or brings it back from behind another app |
| Shift+Enter | Adds a line |
| Command+C | Copies what is selected. With nothing selected, it copies the whole result and closes |
| Esc | Cancels a dictation. In the others, it first stops the microphone, or an answer that is still arriving, and then closes |
| Command+H and Command+, | Open History and Settings |

### Dictating

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/dictation-dark.png">
    <img src=".github/assets/dictation-light.png" width="480" alt="A finished dictation that can be edited, inserted or copied">
  </picture>
</p>

Press Control+Shift+M and speak. Press it again, from any app, to finish and insert in one go, or press Enter to check and edit the text first, and Enter again to insert it.

- Text is typed where your cursor is, with line breaks turned into spaces. To keep them, copy the text and paste it. Typing stops if you switch to another app.
- Dictation finishes by itself after two minutes without new words, or when the Mac is locked or goes to sleep. Nothing is inserted then.
- Canceled and failed dictations are kept in History too.
- Settings > Audio chooses the languages: any, a mix of up to three, or one at a time.

### Prompts

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/prompt-dark.png">
    <img src=".github/assets/prompt-light.png" width="560" alt="An answer with a code block and a list">
  </picture>
</p>

Press a prompt's shortcut. The text selected in the app in front is filled in, and nothing is sent until you press Enter. Once there is an answer, ask for changes, or press Enter in the empty box to insert it.

- Two prompts come ready-made: Refine message and Quick question. Change them or add your own in Settings > Prompts.
- The dictation shortcut, or the microphone button, dictates into the box.
- Answers are copied and inserted as plain text, without their formatting.
- The pencil below the latest answer lets you edit it. What you ask next is based on your version.
- You can go on with an earlier one from History.

### Translating

Press Control+Shift+T. The selected text is filled in, or you write, paste or dictate on the left. The translation appears when you pause, and Enter inserts it. Command+S swaps the languages.

Settings > Translation chooses up to 10 languages, their order and the tone, and can turn off translating while you type.

### Known limits

- Some apps, such as remote desktop apps, do not tell macOS what is selected. The pop-up then opens without it.
- Code editors may complete words, brackets or quotes while text is typed into them.
- Remote desktop apps may type other characters if the remote computer uses a different keyboard layout.
- A shortcut's letter goes by its position on a US keyboard, whatever layout is active.

## Privacy

- **Speech** stays on your Mac. If you choose Deepgram, it goes there while the microphone is on. It is never written to disk.
- **Prompts** go to the service you chose when you press Enter or click Try Again: the instructions, your text and the messages so far.
- **Translations** go there whenever you pause, and text filled in from your selection goes at once. If you turn off translating while typing, they go only when you press Enter.
- **Ollama** keeps both on your Mac, except for models that it runs in its cloud.
- **Listening** stays on your Mac with the voices of macOS. With Deepgram's, the text is sent there, and Deepgram charges for it.
- **Selected text** is read only when you press a shortcut that uses it, and never while a password field is in use.
- **The clipboard** is used only when you copy or paste.
- **History** can be read only by your macOS account, but it is not encrypted separately.
- **Nothing is logged**: no keys, dictated text, prompts or translations.

Everything sent to a service goes over an encrypted connection. Each service's own terms say how long it keeps what you send. OpenAI is asked not to store the answers; Claude Opus 5.6, if you choose it, requires 30 days.

## Uninstall

1. In Settings > General, turn off Open at login. In Audio and Text, press Delete in the key field of each provider you used and click Save.
2. Quit Micropop and take back its permissions:

   ```sh
   tccutil reset All com.ostapchen.micropop
   ```

3. Delete `/Applications/Micropop.app`, and `~/Library/Application Support/Micropop/` with your History and settings.

## Development

```sh
make check  # formatting, Clippy, tests and packages
```

`make` lists the other commands. [AGENTS.md](AGENTS.md) explains how the code is organized and the rules for changing it, also for adding packages.

## License

[MIT](LICENSE)
