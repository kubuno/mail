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
- **Actions** (`actions.rs`, `selection.rs`): star, mark read / unread, archive, spam, move, labels, delete behind a confirmation - optimistic, with rollback when the server refuses - on one conversation or on a selection (a long press on a row starts the selection with that row ticked; the "select" button does the same).
- **Writing** (`compose.rs`, `reply.rs`): new message, reply, reply to all and forward with the quoted message, Cc / Bcc, a choice between the user's mail accounts.
- **Drafts**: saved when leaving the compose screen, listed in the Drafts folder, resumed from there, deleted for good after a confirmation.
- **Attachments** (`attach.rs`): files of a received message are downloaded and saved on the device through the platform export (Downloads on Android, the Files sheet on iOS); files are added through the platform picker (several at once) and sent as base64.
- **Search** (`search.rs`): across every folder, with the server's operators.
- **Offline and sync** (`cache.rs`, `sync.rs`): the inbox and the last conversations opened are kept in the app's private cache directory (`storage::AppDir::cache()`; an earlier secure-store cache is moved over once); a sync tick refreshes the inbox and raises a local new-mail notification, whose tap opens the conversation.
- **Settings**: the account, the mailboxes and the sign-out.

### Platform services

The app touches no file system and no OS service itself. `platform.rs` is the one place that wires its hooks to the
platform services of core's `kubuno-mobile-platform` crate (installed by the shells before `setup`):

| App hook | Platform service |
| --- | --- |
| `set_picker` then `add_attachments(Vec<PickedFile>)` | `picker::pick_files` (several files; installed only when the picker is available, else the button says so) |
| `set_save_hook(fn(name, mime, bytes) -> Result<String, String>)` | `export::save_file` + `describe` |
| `set_notify_hook(fn(&Notification))` | `notify::post_notification` (one "new mail" notification, replaced by a newer one; the permission is asked on the first tick) |
| `deep_link_thread(id)` | `notify::set_tap_handler` (the conversation id is the notification's payload) |
| the offline cache | `storage::AppDir::cache()` |
| `sync_tick()` | called by the app itself on a user event when the last tick is older than a minute (the shells offer no timer, no resume callback and no background task to an app) |

Remaining gaps:

- **No push, no background sync.** New mail is only announced while the app is used (the tick runs on touches, at most once a minute). Mail that arrives while the app is idle or closed needs remote push (FCM / APNs), which core does not provide, or a shell timer calling `sync_tick()`.
- **Android needs the Java glue** (`mobile/android/build-apk.sh`, `has_code` and the activity in the Android crate's metadata) for the picker and notification taps. It only takes effect once the app pins a core mobile tag that contains it (`mobile-v0.1.3-alpha`, to be published): until then the attach button reports that the picker is unavailable, and an APK built from this crate with the manifest entries but without the glue must not be installed.
- Not ported from the Kotlin app: the `/changes` delta sync (replaced by the cache plus a reload), pull-to-refresh (the renderer has no gesture: a refresh button does it), choosing another sending identity than the mail accounts, rich HTML rendering (the text of the message is shown) and a multi-line editor (the renderer's text field is a single line, so a message is typed as one paragraph; the quoted message is kept apart and appended on send).

## Build

The app depends on core's mobile crates by git tag (`mobile-v0.1.2-alpha`); no core checkout is needed.

```bash
# Portable app: tests, and the screens rendered to PNG files (any OS).
cargo test -p kubuno-mail-mobile-common
cargo run  -p kubuno-mail-mobile-common --example render_views -- <font.ttf> <out-dir>

# Android APK (needs the JDK 17+, the Android SDK + NDK and cargo-apk): the wrapper adds the Java glue to the APK
# (the glue is in core's mobile-v0.1.3-alpha and later; plain `cargo apk build` in the crate also works without it).
bash android/build-apk.sh --target aarch64-linux-android

# iOS (on a Mac with the iOS SDK).
cargo build -p kubuno-mail-mobile-ios --target aarch64-apple-ios-sim
```
