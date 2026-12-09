# Kubuno Mail - mobile app

The Android and iOS app of Kubuno Mail, written in Rust with Kubuno views (`.kbview`), and laid out like the
desktop app (`../desktop`): one Cargo workspace (`Cargo.toml`), one folder per role.

```
mobile/
├── Cargo.toml                                    the mobile Cargo workspace
├── common/kubuno-mail-mobile-common/      the complete app, portable
│   ├── src/views/*.kbview                        the screens, edited in Visual Studio
│   └── examples/render_views.rs                  render the screens to PNG, no device needed
├── android/kubuno-mail-mobile-android/    the APK's entry point (package com.kubuno.mail, launcher icon)
└── ios/kubuno-mail-mobile-ios/            the iOS app's entry point
```

The screens are rendered by the **shared Kubuno mobile renderer** and run by the **shared Android / iOS shells** -
both in the core repository (`core/mobile`), common to every module's mobile app. This repository holds the
Kubuno Mail app only.

In Visual Studio the projects are in the module's solution, under `Mobile/Common`, `Mobile/Android` and
`Mobile/iOS`.

## Migration status

This app is the Visual Studio (Kubuno views) migration of the module's Kotlin/Jetpack Compose app, which lived in
`mobile/` before this layout and stays in the git history as the functional reference. The screens are converted,
and the **core read flow and the first writes** are wired to the live Mail server (`common/.../src/lib.rs` = the view-model,
`net.rs` = the typed server calls, `text.rs` / `time.rs` = the text and date formatting): sign-in / restored
session, the inbox's conversations (newest first, older ones on demand), and opening a conversation to read its
messages (sender, date, recipients, and the text of the body; an HTML message is read as its text, cleaned of the Markdown marks of the server's own text part). Opening a conversation marks it read, and a new plain-text message can be written (To, Subject, Message) and sent (`compose.rs` = the checks, `net.rs` = `POST /send` under an idempotency key). The screens use the renderer's binding primitives (`Visible`, bound `BackColor` / `ForeColor`).

Since then the rest of the Kotlin app's features are ported (each in its own module of `common/.../src`):

- **Folders and labels** (`folders.rs`): the bottom bar and the menu (inbox, starred, sent, drafts, archive, spam, trash, all, labels) with unread counters.
- **Actions** (`actions.rs`, `selection.rs`): star, mark read / unread, archive, spam, move, labels, delete behind a confirmation - optimistic, with rollback when the server refuses - on one conversation or on a selection (a "select" button replaces the long press, which the shells do not dispatch).
- **Writing** (`compose.rs`, `reply.rs`): new message, reply, reply to all and forward with the quoted message, Cc / Bcc, a choice between the user's mail accounts.
- **Drafts**: saved when leaving the compose screen, listed in the Drafts folder, resumed from there, deleted for good after a confirmation.
- **Attachments** (`attach.rs`): files of a received message are downloaded and handed to the shell's saver; files are added through the shell's picker and sent as base64.
- **Search** (`search.rs`): across every folder, with the server's operators.
- **Offline and sync** (`cache.rs`, `sync.rs`): the inbox and the last conversations opened are kept in the device's secure store; a sync tick the shell calls refreshes the inbox and raises new-mail notifications.
- **Settings**: the account, the mailboxes and the sign-out.

### What the shells must provide

The app touches no file system and no OS service itself; the shells (or core's platform API) install hooks:

| Hook | Purpose |
| --- | --- |
| `set_picker(fn())` then `add_attachments(Vec<PickedFile>)` | the file picker for "Joindre un fichier" |
| `set_save_hook(fn(name, mime, bytes) -> Result<String, String>)` | save a downloaded attachment on the device |
| `set_notify_hook(fn(&Notification))` | show a new-mail notification |
| `sync_tick()` | to be called on a schedule (foreground timer or a background task) |
| `deep_link_thread(id)` | called when a notification is tapped |

Not ported: the Kotlin app's `/changes` delta sync (replaced by the cache plus a reload), pull-to-refresh (the renderer has no gesture: a refresh button does it), long press, choosing another sending identity than the mail accounts, rich HTML rendering (the text of the message is shown) and a multi-line editor (the renderer's text field is a single line, so a message is typed as one paragraph; the quoted message is kept apart and appended on send).

## Build

The core repository is expected next to this one (`../../core`), until core publishes a mobile tag.

```bash
# Portable app: tests, and the screens rendered to PNG files (any OS).
cargo test -p kubuno-mail-mobile-common
cargo run  -p kubuno-mail-mobile-common --example render_views -- <font.ttf> <out-dir>

# Android APK (needs the Android SDK + NDK and cargo-apk).
cd android/kubuno-mail-mobile-android && cargo apk build --target x86_64-linux-android

# iOS (on a Mac with the iOS SDK).
cargo build -p kubuno-mail-mobile-ios --target aarch64-apple-ios-sim
```
