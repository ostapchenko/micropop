# Micropop

A small Mac app for dictation and short conversations with AI. A shortcut opens a pop-up over whatever you are doing. You speak or type, and one more key press puts the result into the app you came from.

It needs macOS 26 on Apple silicon and a [Deepgram](https://deepgram.com) API key for speech. Conversations need an API key for [Claude](https://platform.claude.com) or [OpenAI](https://platform.openai.com), or [Ollama](https://ollama.com) running on your Mac. It lives in the menu bar and has no Dock icon.

## First use

1. **Open Micropop.** It opens a pop-up and says that no key is saved.
2. **Add the key.** Click Open Settings, paste your Deepgram key and click Save. Test tells you whether Deepgram accepts it. You can also choose your languages here.
3. **Allow the microphone.** macOS asks the first time you dictate.
4. **Allow Accessibility.** macOS asks the first time you insert text, because Micropop types it for you. Without it, you copy the text and paste it yourself.

## Dictating

Press Control+Shift+M, choose Dictate in the menu bar, or open Micropop again. Press the shortcut again to finish and insert in one go, from any app. You can change it in Settings > Dictation.

| Key | While listening | When finished |
|---|---|---|
| The shortcut | Finish, insert and close | Insert the text and close |
| Enter | Finish, to check or edit | Insert the text and close |
| Shift+Enter | – | Add a line |
| Command+C | Finish, copy everything and close | Copy the selection, or everything, and close |
| Esc | Cancel and close | Close |

- Pressing Enter twice quickly also finishes and inserts. The shortcut does not insert a dictation that failed: it only brings it forward.
- Text is inserted by typing it, about 100 characters a second, with line breaks and tabs turned into spaces. To keep them, copy the text and paste it. Typing stops if you switch to another app, and pauses while you hold Command, Control, Option or Shift.
- The menu at the top right chooses the microphone, also while you speak. Your choice is remembered. If that microphone is not connected, the system default is used.
- Settings > Audio has three ways to use languages. **Automatic** recognizes any language, also mixed. **Mix up to 3** is for mixing languages: Deepgram prefers the chosen ones but may still recognize others. **One at a time** recognizes only the language shown at the top of the pop-up, where you can switch it, also while you speak. Your last choice is remembered and is used for dictating in conversations too.
- Command+, opens Settings, Command+Y opens History and Command+Q quits Micropop while the pop-up or one of these windows has the keyboard. Opening Settings cancels a dictation that is still listening, and turns off the microphone of a conversation; what you said so far stays in History or in the text box. A dictation goes on while History is open. Quitting ends it and keeps the text in History.
- Settings > General can open Micropop when you log in. It then waits in the menu bar and does not open a dictation. Settings > Dictation says whether opening it yourself starts one.
- Settings > General can also play a soft sound when listening starts and stops.
- About Micropop in the menu bar shows the version and a link to the website.
- If the pop-up covers something, drag it by any empty spot, or by the text while you speak. It stays there for that dictation; the next one opens in the usual place, on the screen with the mouse pointer.
- While Micropop listens, a wave moves with your voice. If it stays flat while you speak, check the microphone.
- Finished text can be edited before you insert it.
- Dictation finishes by itself after two minutes without new words, and when the Mac is locked, goes to sleep or switches to another user. Nothing is inserted then.
- Every dictation with words is kept in History, also canceled and failed ones.

## Conversations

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
| Esc | Stops the microphone or the answer. Otherwise it closes |
| The dictation shortcut, or the microphone button | Starts and stops dictating into the text box |

- Your messages are in bubbles on the right, and answers are on the left. Answers are typed out as they arrive; moving dots show that more is coming. With macOS's Reduce motion setting, text appears at once and the dots only glow.
- The symbols below an answer copy it or insert it. The round button sends your message, or stops the answer. Hold the mouse over a symbol to see what it does and which key does the same.
- You can edit the latest answer. What you ask next is based on your version.
- If an answer fails or is stopped, Try Again asks for it once more. Nothing is sent again by itself.
- Only one pop-up is open at a time. Dictating into another app closes the conversation, but History keeps it.
- Text you have not sent is kept until Micropop quits, and is there when you open that prompt or conversation again.
- In Settings > Conversations you can add, edit, reorder and delete prompts. An open conversation keeps the instructions it started with.
- Conversations are in History and can be continued there.

## History

History lists dictations and conversations together, newest first. All, Dictations and Conversations at the top narrow it down, and Clear All deletes what is listed there.

Settings > General says how long History is kept: forever at first, or from 7 days to a year. Older entries are deleted, and a conversation's time starts again with each message. Choosing a shorter time asks before it deletes anything.

## Build and install

You need Rust, `cargo-deny` (`cargo install --locked cargo-deny`), Python 3.11 or later, and an Apple Development certificate in your Keychain. Xcode creates one for a free Apple account: Settings > Accounts > Manage Certificates.

```sh
make install  # builds, signs, puts the app in /Applications and opens it
make clean    # deletes the build files, which can take several GB
```

Quit Micropop before installing. If anything fails, the installed app stays as it was.

macOS may ask for your login password when the certificate is first used, and once when the installed app first reads the saved API key from the Keychain. Choose Always Allow both times.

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

## Privacy

- While the microphone is on, audio goes to Deepgram over an encrypted connection. It is never written to disk.
- In a conversation, your messages, the answers so far and the prompt's instructions go to the chosen service when you press Enter or click Try Again, over an encrypted connection. With Ollama they stay on your Mac, except for models that Ollama runs in its cloud.
- OpenAI is asked not to store the answers. Each service's own terms say how long it keeps what you send; Claude Opus 5.6, the default model, requires 30 days.
- AI can only answer with text. It has no access to your files, apps or the web.
- Text goes on the clipboard only when you copy it. Clipboard managers, such as Raycast's clipboard history, can then keep it.
- Micropop never reads the clipboard, except when you paste.
- History can be read only by your macOS account, but it is not encrypted separately.
- Deleted text is overwritten in the database file. This is not guaranteed for the database's short-lived journal file.
- Keys, dictated text and conversations are never logged.

## Known limits

- Code editors may complete words, brackets or quotes while text is typed into them.
- Remote desktop apps may type other characters if the remote computer uses a different keyboard layout.
- The shortcut's letter goes by its position on a US keyboard, whatever layout is active.

## Development

```sh
make check  # formatting, Clippy, tests and packages
```

`make` lists the other commands. [AGENTS.md](AGENTS.md) explains how the code is organized and the rules for changing it.

The tests never contact a real service and never use your Keychain, History or clipboard. The window tests put nothing visible on the screen.

### Packages

- Every version is locked in `Cargo.lock`, must come from crates.io and must be at least 14 days old.
- None may have a known vulnerability or have been withdrawn.
- A package used directly must be well established, and adding one is a decision for the owner.

`make packages` checks the first two rules and needs a network connection. `make build` and `make install` run the same check first.
