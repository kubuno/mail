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
and the **read-only core flow** is wired to the live Mail server (`common/.../src/lib.rs` = the view-model,
`net.rs` = the typed server calls, `text.rs` / `time.rs` = the text and date formatting): sign-in / restored
session, the inbox's conversations (newest first, older ones on demand), and opening a conversation to read its
messages (sender, date, recipients, and the text of the body; an HTML body is shown as its text).

Still to be migrated from the Kotlin app: every write (compose, reply, send, archive, delete, star, mark read /
unread), the other folders, labels, search, settings, attachment download, the HTML rendering, offline / delta
sync and notifications.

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
