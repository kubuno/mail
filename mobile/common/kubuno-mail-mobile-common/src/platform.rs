//! Wires the app's shell hooks (file picker, saver, notifier, notification taps) to the platform services of
//! `kubuno-mobile-platform`, which the Android and iOS shells implement and install before the app's `setup`. The rest of
//! the app keeps talking to its own small hooks ([`crate::set_picker`], [`crate::set_save_hook`],
//! [`crate::set_notify_hook`]); this is the one place that knows the platform crate.

use kubuno_mobile_platform::export::{self, OutFile};
use kubuno_mobile_platform::notify::{self, Permission};
use kubuno_mobile_platform::picker::{self, PickKind, PickRequest};
use kubuno_mobile_platform::PlatformError;
use kubuno_mobile_render::post_ui;

use crate::attach::{self, PickedFile};
use crate::sync::Notification;

/// The id of the one "new mail" notification: a newer one replaces the one still showing.
const NEW_MAIL_ID: u32 = 1;

/// Install the hooks. Called by `setup`, after the session was restored (a notification tap that launched the app is
/// delivered as soon as the handler exists, and needs the session).
pub(crate) fn install() {
    // Without a picker (an Android APK built without the Java glue) the "attach" button says so instead of doing nothing.
    if picker::picker_available() {
        attach::set_picker(pick_files);
    }
    attach::set_save_hook(save_file);
    crate::sync::set_notify_hook(post_new_mail);
    notify::set_tap_handler(|tap| {
        let thread = tap.payload;
        post_ui(move || crate::deep_link_thread(&thread));
    });
}

/// A file the platform picker returned, as the compose screen keeps it.
pub(crate) fn from_platform(file: &picker::PickedFile) -> PickedFile {
    PickedFile { name: file.name.clone(), mime: file.mime.clone(), size: file.size, read: file.reader() }
}

/// The line the compose screen shows when the picker failed (`None`: the user just closed it).
pub(crate) fn pick_error_line(e: &PlatformError) -> Option<String> {
    match e {
        PlatformError::Cancelled => None,
        PlatformError::Unsupported(_) => Some("Le choix de fichiers n'est pas disponible sur cet appareil.".to_string()),
        other => {
            log::warn!("KUBUNO: file picker: {other}");
            Some("Les fichiers n'ont pas pu être lus.".to_string())
        }
    }
}

/// The "Joindre un fichier" button: the system picker, several files; what is picked reaches the message on the UI thread.
fn pick_files() {
    picker::pick_files(PickRequest { multiple: true, kind: PickKind::Any }, |result| {
        post_ui(move || match result {
            Ok(files) => crate::add_attachments(files.iter().map(from_platform).collect()),
            Err(e) => {
                if let Some(line) = pick_error_line(&e) {
                    crate::set_notice(&line, true);
                }
            }
        });
    });
}

/// Save a downloaded attachment in the user's storage (Downloads on Android, the "Files" sheet on iOS).
fn save_file(name: &str, mime: &str, bytes: &[u8]) -> Result<String, String> {
    let file = OutFile::new(name, mime, bytes.to_vec()).map_err(|e| e.to_string())?;
    export::save_file(&file.name, &file.mime, &file.bytes).map(|saved| export::describe(&saved)).map_err(|e| match e {
        PlatformError::Unsupported(_) => "non disponible sur cet appareil".to_string(),
        PlatformError::Cancelled => "annulé".to_string(),
        other => other.to_string(),
    })
}

/// The text of the notification for new mail.
pub(crate) fn notification_text(n: &Notification) -> (String, String) {
    let body = if n.new_count > 1 { format!("{} (+{} autres)", n.body, n.new_count - 1) } else { n.body.clone() };
    (n.title.clone(), body)
}

/// Show the "new mail" notification; the tap handler gets the conversation id back.
fn post_new_mail(n: &Notification) {
    let (title, body) = notification_text(n);
    let title = if title.trim().is_empty() { "Nouveau message".to_string() } else { title };
    if let Err(e) = notify::post_notification(NEW_MAIL_ID, &title, &body, &n.thread_id) {
        log::warn!("KUBUNO: notification not shown: {e}");
    }
}

/// Ask for the notification permission when the user was never asked (the first sync tick of a session).
pub(crate) fn ask_notification_permission() {
    if matches!(notify::notification_permission(), Ok(Permission::NotDetermined)) {
        if let Err(e) = notify::request_notification_permission() {
            log::warn!("KUBUNO: notification permission: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kubuno_mobile_platform::export::{ExportCall, RecordingExport};
    use kubuno_mobile_platform::notify::RecordingNotifier;
    use std::sync::Arc;

    #[test]
    fn a_picked_file_keeps_its_name_type_size_and_reads_through_the_source() {
        let f = picker::PickedFile::from_bytes("a/b.txt", "text/plain", b"foobar".to_vec());
        let mine = from_platform(&f);
        assert_eq!((mine.name.as_str(), mine.mime.as_str(), mine.size), ("b.txt", "text/plain", 6));
        assert_eq!(attach::read_all(&mine), Ok(b"foobar".to_vec()));
    }

    #[test]
    fn picker_errors_are_worded_and_a_cancel_is_silent() {
        assert_eq!(pick_error_line(&PlatformError::Cancelled), None);
        assert!(pick_error_line(&PlatformError::Unsupported("x")).is_some());
        assert!(pick_error_line(&PlatformError::Failed("io".into())).is_some_and(|l| !l.contains("io")));
    }

    #[test]
    fn a_saved_attachment_goes_through_the_exporter_and_says_where() {
        let rec = Arc::new(RecordingExport::default());
        export::install(rec.clone());
        assert_eq!(save_file("plan.pdf", "application/pdf", b"%PDF"), Ok("recorded://plan.pdf".to_string()));
        assert!(save_file("a/b", "", b"x").is_err(), "a name with a folder is refused before the exporter");
        let calls = rec.calls.lock().map(|c| c.clone()).unwrap_or_default();
        assert!(matches!(calls.as_slice(), [ExportCall::Save(f)] if f.name == "plan.pdf" && f.bytes == b"%PDF"));
    }

    #[test]
    fn new_mail_notifies_with_the_conversation_id_and_the_permission_is_asked_once_undetermined() {
        let rec = Arc::new(RecordingNotifier::default());
        notify::install(rec.clone());
        let n = |count| Notification { thread_id: "t42".into(), title: "Alice".into(), body: "Plan".into(), new_count: count };
        post_new_mail(&n(1));
        post_new_mail(&n(3));
        let posted = rec.posted.lock().map(|p| p.clone()).unwrap_or_default();
        assert_eq!(posted.len(), 1, "a newer notification replaces the one showing");
        assert_eq!((posted[0].title.as_str(), posted[0].body.as_str(), posted[0].payload.as_str()), ("Alice", "Plan (+2 autres)", "t42"));
        assert_eq!(notification_text(&n(1)).1, "Plan");

        // The permission is asked only when it was never decided (same test: the notifier slot is process-wide).
        let rec = Arc::new(RecordingNotifier::default());
        notify::install(rec.clone());
        ask_notification_permission();
        assert_eq!(rec.requests.lock().map(|r| *r).unwrap_or(9), 0, "granted: nothing to ask");
        if let Ok(mut p) = rec.permission.lock() {
            *p = Some(Permission::NotDetermined);
        }
        ask_notification_permission();
        assert_eq!(rec.requests.lock().map(|r| *r).unwrap_or(0), 1);
    }
}
