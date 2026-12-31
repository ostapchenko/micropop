# Micropop

A small Mac app for dictation. A shortcut opens a pop-up over whatever you are doing. You speak, the words appear live, and one more key press puts them into the app you came from.

It needs macOS 26 on Apple silicon and a [Deepgram](https://deepgram.com) API key. It lives in the menu bar and has no Dock icon.

## First use

1. **Open Micropop.** It opens a pop-up and says that no key is saved.
2. **Add the key.** Click Open Settings, paste your Deepgram key and click Save. Test tells you whether Deepgram accepts it. You can also choose up to three languages here.
3. **Allow the microphone.** macOS asks the first time you dictate.
4. **Allow Accessibility.** macOS asks the first time you insert text, because Micropop types it for you. Without it, you copy the text and paste it yourself.

## Dictating

Press Control+Shift+M, choose Dictate in the menu bar, or open Micropop again. Press the shortcut again to finish and insert in one go, from any app. You can change it in Settings.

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
- Command+, opens Settings, Command+Y opens History and Command+Q quits Micropop while the pop-up or one of these windows has the keyboard. A dictation goes on while Settings or History is open; quitting ends it and keeps the text in History.
- About Micropop in the menu bar shows the version and the author.
- If the pop-up covers something, drag it by any empty spot, or by the text while you speak. It stays there for that dictation; the next one opens in the usual place, on the screen with the mouse pointer.
- While Micropop listens, a wave moves with your voice. If it stays flat while you speak, check the microphone.
- Finished text can be edited before you insert it.
- Dictation finishes by itself after two minutes without new words, and when the Mac is locked, goes to sleep or switches to another user. Nothing is inserted then.
- Every dictation with words is kept in History, also canceled and failed ones, until you delete it.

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
| API key | The login Keychain, under `com.ostapchen.micropop` |
| History and settings | `~/Library/Application Support/Micropop/` |

To remove everything:

1. In Settings, press Delete in the key field and click Save. This removes the key from the Keychain.
2. Quit Micropop.
3. Take back its permissions while macOS still knows the app:

   ```sh
   tccutil reset All com.ostapchen.micropop
   ```

4. Delete `/Applications/Micropop.app` and the folder above.

## Privacy

- While the microphone is on, audio goes to Deepgram over an encrypted connection. It is never written to disk.
- Text goes on the clipboard only when you copy it. Clipboard managers, such as Raycast's clipboard history, can then keep it.
- Micropop never reads the clipboard, except when you paste.
- History can be read only by your macOS account, but it is not encrypted separately.
- Deleted text is overwritten in the database file. This is not guaranteed for the database's short-lived journal file.
- Keys and dictated text are never logged.

## Known limits

- Code editors may complete words, brackets or quotes while text is typed into them.
- Remote desktop apps may type other characters if the remote computer uses a different keyboard layout.
- The shortcut's letter goes by its position on a US keyboard, whatever layout is active.

## Development

```sh
make check  # formatting, Clippy, tests and packages
```

`make` lists the other commands.

The tests never contact Deepgram and never use your Keychain, History or clipboard. The window tests put nothing visible on the screen.

### Packages

- Every version is locked in `Cargo.lock`, must come from crates.io and must be at least 14 days old.
- None may have a known vulnerability or have been withdrawn.
- A package used directly must be well established, and adding one is a decision for the owner.

`make packages` checks the first two rules and needs a network connection. `make build` and `make install` run the same check first.
