//! Demo mode (`KUBUNO_DEMO_MODE=1`, set by the core on a public demo instance).
//!
//! In the demo nothing may reach a real mail provider or recipient:
//!
//! * no real account can be created, edited, tested or synchronised, and no
//!   OAuth / relay / forwarding / POP3-IMAP import / send-as can be configured
//!   ([`is_blocked`], enforced by [`demo_guard`] on every request);
//! * the SMTP/IMAP/POP3 listeners, the outbound queue and the IMAP sync workers
//!   are never started (see `main.rs`);
//! * every user gets one fictional local mailbox, filled with sample data the
//!   first time it is needed ([`ensure_demo_account`], idempotent);
//! * sending delivers inside the demo only: the sender's Sent folder and, when
//!   the address belongs to another demo mailbox, that mailbox's inbox
//!   ([`deliver_to_demo_mailboxes`]). Any other recipient is silently dropped.

use axum::{
    body::Body,
    extract::{Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    errors::MailError,
    middleware::AuthUser,
    models::EmailAddress,
    services::demo_data::{self, SeedAttachment, ME},
    state::AppState,
};

/// Domain of every demo mailbox address (a reserved example domain).
pub const DEMO_DOMAIN: &str = "demo.example.org";

/// Message shown by every refusal.
pub const DEMO_DISABLED_MESSAGE: &str = "Disabled in the demo";

// ── Request guard ─────────────────────────────────────────────────────────────

/// `true` when the demo forbids `method path`. `path` is as the module routes
/// it (`/accounts/...`); a leading `/api/v1/mail` or `/mail` is tolerated.
pub fn is_blocked(method: &Method, path: &str) -> bool {
    let p = path
        .strip_prefix("/api/v1/mail")
        .or_else(|| path.strip_prefix("/mail").filter(|r| r.starts_with('/')))
        .unwrap_or(path);
    let read = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    let under = |prefix: &str| {
        p == prefix || p.strip_prefix(prefix).is_some_and(|r| r.starts_with('/'))
    };

    // Anything that talks to a third party, whatever the verb.
    if under("/oauth")
        || under("/internal/migration")
        || under("/diagnostics")
        || under("/avatar")
        || under("/wkd")
        || under("/dkim")
        || under("/admin/relay")
    {
        return true;
    }
    if read {
        return false;
    }
    // Account lifecycle: create / edit / test / sync. Deleting the demo account
    // stays possible (it is re-created, with fresh data, on next use).
    if p == "/accounts" || p == "/accounts/test" {
        return true;
    }
    if let Some(rest) = p.strip_prefix("/accounts/") {
        let mut parts = rest.split('/');
        let _id = parts.next();
        return match parts.next() {
            None => !matches!(*method, Method::DELETE),
            Some(_) => true, // /test, /sync
        };
    }
    // Outbound / external configuration and hosted-mailbox administration.
    under("/send-as")
        || under("/forwarding")
        || under("/pop-imap")
        || under("/vacation")
        || under("/mailbox-credentials")
        || under("/pgp/contacts")
        || under("/admin")
}

/// Layer refusing the requests of [`is_blocked`] with a 403, and acknowledging
/// (without acting on) the core's calendar-invite events, which would send mail.
pub async fn demo_guard(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    if !state.settings.demo_mode {
        return next.run(req).await;
    }
    let path = req.uri().path();
    if path == "/ipc/events" || path == "/events" {
        return Json(json!({ "ok": true, "ignored": "demo" })).into_response();
    }
    if is_blocked(req.method(), path) {
        tracing::info!(method = %req.method(), path = %path, "Demo mode: request refused");
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "DEMO_DISABLED",
                "message": DEMO_DISABLED_MESSAGE,
                "demo": true,
            })),
        )
            .into_response();
    }
    // Every signed-in user gets the fictional mailbox on first contact, so no
    // endpoint ever sees an account-less user.
    if let Some(user) = crate::middleware::authenticate(&state.settings.core.internal_secret, req.headers()) {
        let user = AuthUser { id: user.id, email: user.email, role: user.role };
        if let Err(e) = ensure_demo_account(&state, &user).await {
            tracing::error!(error = %e, "Demo mailbox could not be prepared");
        }
    }
    next.run(req).await
}

// ── Demo mailbox ──────────────────────────────────────────────────────────────

/// Deterministic account id of a user's demo mailbox. Being derived from the
/// user id, two concurrent first accesses collide on the primary key, so only
/// one of them can create the mailbox.
fn demo_account_id(user_id: Uuid) -> Uuid {
    Uuid::from_u128(user_id.as_u128() ^ 0x6b75_6275_6e6f_2d64_656d_6f2d_6d61_696c)
}

/// Local part of a demo address built from the user's login e-mail.
fn address_slug(email: &str) -> String {
    let local = email.split('@').next().unwrap_or("");
    let slug: String = local
        .chars()
        .filter_map(|c| {
            let c = c.to_ascii_lowercase();
            (c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_').then_some(c)
        })
        .take(32)
        .collect();
    let slug = slug.trim_matches('.').to_string();
    if slug.is_empty() {
        "demo".to_string()
    } else {
        slug
    }
}

/// Returns the id of the user's demo account, creating it with its sample data
/// on first use. Safe to call on every request and from concurrent requests.
pub async fn ensure_demo_account(state: &AppState, user: &AuthUser) -> Result<Uuid, MailError> {
    if let Some(id) = existing_account(state, user.id).await? {
        return Ok(id);
    }
    match create_demo_mailbox(state, user).await {
        Ok(id) => Ok(id),
        Err(e) => {
            // A concurrent request may have created it between the check and
            // the insert: then there is nothing left to do.
            if let Some(id) = existing_account(state, user.id).await? {
                return Ok(id);
            }
            tracing::error!(error = %e, user_id = %user.id, "Demo mailbox creation failed");
            Err(e)
        }
    }
}

async fn existing_account(state: &AppState, user_id: Uuid) -> Result<Option<Uuid>, MailError> {
    let id = crate::db::query_scalar::<Uuid>(
        "SELECT id FROM mail.accounts WHERE user_id = $1 AND kind = 'local' ORDER BY created_at LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "Demo mailbox lookup failed");
        MailError::from(e)
    })?;
    Ok(id)
}

fn html_of(paragraphs: &[&str]) -> String {
    paragraphs
        .iter()
        .map(|p| format!("<p>{}</p>", html_escape(p)))
        .collect::<Vec<_>>()
        .join("")
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn addr_json(list: &[(&str, &str)], me: &str, me_name: &str) -> Value {
    Value::Array(
        list.iter()
            .map(|(name, email)| {
                if *email == ME {
                    json!({ "name": me_name, "email": me })
                } else {
                    json!({ "name": name, "email": email })
                }
            })
            .collect(),
    )
}

fn snippet_of(paragraphs: &[&str]) -> String {
    paragraphs.join(" ").chars().take(160).collect()
}

/// Writes a seed attachment to disk and returns its metadata. A failure is
/// logged and the attachment skipped: sample data must never block the mailbox.
async fn store_seed_attachment(dir: &str, account_id: Uuid, a: &SeedAttachment) -> Option<Value> {
    let path = format!("{}/demo_{}_{}", dir.trim_end_matches('/'), account_id, a.name);
    if let Err(e) = tokio::fs::create_dir_all(dir).await {
        tracing::error!(error = %e, dir = %dir, "Demo attachment directory unavailable");
        return None;
    }
    if let Err(e) = tokio::fs::write(&path, a.content).await {
        tracing::error!(error = %e, path = %path, "Demo attachment write failed");
        return None;
    }
    Some(json!({ "name": a.name, "mime": a.mime, "size": a.content.len(), "storage_path": path }))
}

async fn create_demo_mailbox(state: &AppState, user: &AuthUser) -> Result<Uuid, MailError> {
    let account_id = demo_account_id(user.id);
    let slug = address_slug(&user.email);

    // Address: `<slug>@demo.example.org`, disambiguated when taken by another user.
    let mut address = format!("{slug}@{DEMO_DOMAIN}");
    let taken: bool = crate::db::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mail.accounts WHERE LOWER(email_address) = $1 AND user_id <> $2)",
    )
    .bind(&address)
    .bind(user.id)
    .fetch_one(&state.db)
    .await?;
    if taken {
        let short: String = user.id.simple().to_string().chars().take(6).collect();
        address = format!("{slug}.{short}@{DEMO_DOMAIN}");
    }
    let display_name = slug.clone();

    // Attachments first (files, outside the transaction).
    let dir = state.settings.mail.attachments_dir.clone();
    let mut stored: Vec<Vec<Vec<Value>>> = Vec::new();
    for t in demo_data::THREADS {
        let mut per_thread = Vec::new();
        for m in t.messages {
            let mut metas = Vec::new();
            for a in m.attachments {
                if let Some(meta) = store_seed_attachment(&dir, account_id, a).await {
                    metas.push(meta);
                }
            }
            per_thread.push(metas);
        }
        stored.push(per_thread);
    }

    let now = Utc::now();
    let mut tx = state.db.begin().await?;

    // Local account fronting no hosted mailbox: nothing to connect to, hence
    // empty (never used) credentials and no host.
    crate::db::query(
        r#"INSERT INTO mail.accounts
             (id, user_id, name, email_address, kind, mailbox_id, incoming_protocol,
              imap_host, imap_port, imap_security, imap_username, imap_password, imap_password_nonce,
              smtp_host, smtp_port, smtp_security, smtp_username, smtp_password, smtp_password_nonce,
              auth_kind, is_default, is_active)
           VALUES ($1, $2, $3, $4, 'local', NULL, 'imap',
                   '', 0, 'none', $4, $5, $5,
                   '', 0, 'none', $4, $5, $5,
                   'password', TRUE, TRUE)"#,
    )
    .bind(account_id)
    .bind(user.id)
    .bind(&display_name)
    .bind(&address)
    .bind(&[] as &[u8])
    .execute(&mut tx)
    .await?;

    // System folders, then the custom labels.
    for (label, folder) in &[
        ("Boîte de réception", "INBOX"),
        ("Envoyés", "Sent"),
        ("Brouillons", "Drafts"),
        ("Spam", "Junk"),
        ("Corbeille", "Trash"),
    ] {
        crate::db::query(
            "INSERT INTO mail.labels (id, account_id, user_id, name, imap_folder, is_system) \
             VALUES ($1, $2, $3, $4, $5, TRUE)",
        )
        .bind(kubuno_db::new_id())
        .bind(account_id)
        .bind(user.id)
        .bind(*label)
        .bind(*folder)
        .execute(&mut tx)
        .await?;
    }
    let mut label_ids: Vec<(&str, Uuid)> = Vec::new();
    for (position, (name, color)) in demo_data::LABELS.iter().enumerate() {
        let id = kubuno_db::new_id();
        crate::db::query(
            "INSERT INTO mail.labels (id, account_id, user_id, name, color, position) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(account_id)
        .bind(user.id)
        .bind(*name)
        .bind(*color)
        .bind(position as i32 + 1)
        .execute(&mut tx)
        .await?;
        label_ids.push((name, id));
    }

    // Threads and messages.
    for (ti, t) in demo_data::THREADS.iter().enumerate() {
        let thread_id = kubuno_db::new_id();
        let ages: Vec<DateTime<Utc>> =
            t.messages.iter().map(|m| now - Duration::minutes(m.minutes_ago)).collect();
        // Oldest first so the thread reads chronologically; the last message
        // is the one the thread list shows.
        let mut order: Vec<usize> = (0..t.messages.len()).collect();
        order.sort_by_key(|&i| ages[i]);
        let last = order.last().copied().unwrap_or(0);
        let last_msg = &t.messages[last];
        let (last_name, last_email) = if last_msg.from_email == ME {
            (display_name.as_str(), address.as_str())
        } else {
            (last_msg.from_name, last_msg.from_email)
        };
        let unread = t.messages.iter().filter(|m| !m.read).count() as i32;
        let has_att = stored[ti].iter().any(|v| !v.is_empty());

        crate::db::query(
            r#"INSERT INTO mail.threads
                 (id, account_id, user_id, subject, message_count, unread_count, has_attachments,
                  is_starred, is_important, snippet, last_sender_name, last_sender_email,
                  last_message_at, category)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)"#,
        )
        .bind(thread_id)
        .bind(account_id)
        .bind(user.id)
        .bind(t.subject)
        .bind(t.messages.len() as i32)
        .bind(unread)
        .bind(has_att)
        .bind(t.starred)
        .bind(t.important)
        .bind(snippet_of(last_msg.paragraphs))
        .bind(last_name)
        .bind(last_email)
        .bind(ages[last])
        .bind(t.category)
        .execute(&mut tx)
        .await?;

        for &mi in &order {
            let m = &t.messages[mi];
            let own = m.from_email == ME;
            let (from_name, from_email) = if own {
                (display_name.as_str(), address.as_str())
            } else {
                (m.from_name, m.from_email)
            };
            let folder_label = match m.folder {
                "inbox" => "INBOX",
                "sent" => "Sent",
                "spam" => "Junk",
                _ => "Trash",
            };
            let body_text = m.paragraphs.join("\n\n");
            crate::db::query(
                r#"INSERT INTO mail.messages
                     (id, thread_id, account_id, user_id, message_id, imap_uid, imap_folder,
                      from_name, from_email, to_addresses, cc_addresses, bcc_addresses,
                      subject, body_text, body_html, attachments, is_read, is_starred,
                      folder, category, sent_at, received_at)
                   VALUES ($1, $2, $3, $4, $5, NULL, $6,
                           $7, $8, $9, $10, $10,
                           $11, $12, $13, $14, $15, $16,
                           $17, $18, $19, $19)"#,
            )
            .bind(kubuno_db::new_id())
            .bind(thread_id)
            .bind(account_id)
            .bind(user.id)
            .bind(format!("demo-{ti}-{mi}-{}@{DEMO_DOMAIN}", account_id.simple()))
            .bind(folder_label)
            .bind(from_name)
            .bind(from_email)
            .bind(addr_json(m.to, &address, &display_name))
            .bind(json!([]))
            .bind(t.subject)
            .bind(&body_text)
            .bind(html_of(m.paragraphs))
            .bind(Value::Array(stored[ti][mi].clone()))
            .bind(m.read)
            .bind(t.starred && m.folder == "inbox")
            .bind(m.folder)
            .bind(t.category)
            .bind(ages[mi])
            .execute(&mut tx)
            .await?;
        }

        for name in t.labels {
            if let Some((_, label_id)) = label_ids.iter().find(|(n, _)| n == name) {
                crate::db::query("INSERT INTO mail.thread_labels (thread_id, label_id) VALUES ($1, $2)")
                    .bind(thread_id)
                    .bind(*label_id)
                    .execute(&mut tx)
                    .await?;
            }
        }
    }

    // Drafts.
    for d in demo_data::DRAFTS {
        crate::db::query(
            r#"INSERT INTO mail.drafts
                 (id, account_id, user_id, to_addresses, cc_addresses, bcc_addresses, subject, body_html)
               VALUES ($1, $2, $3, $4, $5, $5, $6, $7)"#,
        )
        .bind(kubuno_db::new_id())
        .bind(account_id)
        .bind(user.id)
        .bind(addr_json(d.to, &address, &display_name))
        .bind(json!([]))
        .bind(d.subject)
        .bind(html_of(d.paragraphs))
        .execute(&mut tx)
        .await?;
    }

    tx.commit().await?;
    tracing::info!(user_id = %user.id, account_id = %account_id, "Demo mailbox created");
    Ok(account_id)
}

// ── Local-only delivery ───────────────────────────────────────────────────────

/// Delivers a message sent in the demo into the inbox of every OTHER demo
/// mailbox named among the recipients. Recipients that are not demo mailboxes
/// are dropped: nothing leaves the demo. Returns how many mailboxes received it.
///
/// `attachments` is the metadata already written for the sender's Sent copy.
#[allow(clippy::too_many_arguments)]
pub async fn deliver_to_demo_mailboxes(
    state: &AppState,
    sender_user: Uuid,
    sender_name: &str,
    sender_email: &str,
    to: &[EmailAddress],
    cc: &[EmailAddress],
    subject: &str,
    body_html: &str,
    message_id: &str,
    attachments: &Value,
) -> usize {
    let mut seen: Vec<String> = Vec::new();
    let mut delivered = 0usize;
    let body_text = html2text::from_read(body_html.as_bytes(), 80);
    let snippet: String = body_text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
    let has_att = attachments.as_array().is_some_and(|a| !a.is_empty());

    for r in to.iter().chain(cc.iter()) {
        let addr = r.email.trim().to_ascii_lowercase();
        if addr.is_empty() || seen.contains(&addr) {
            continue;
        }
        seen.push(addr.clone());

        let target = match crate::db::query_as::<(Uuid, Uuid)>(
            "SELECT id, user_id FROM mail.accounts \
             WHERE kind = 'local' AND LOWER(email_address) = $1 AND user_id <> $2 LIMIT 1",
        )
        .bind(&addr)
        .bind(sender_user)
        .fetch_optional(&state.db)
        .await
        {
            Ok(Some(t)) => t,
            Ok(None) => continue,
            Err(e) => {
                tracing::error!(error = %e, "Demo recipient lookup failed");
                continue;
            }
        };

        let now = Utc::now();
        let result: Result<(), sqlx::Error> = async {
            let mut tx = state.db.begin().await?;
            let thread_id = kubuno_db::new_id();
            crate::db::query(
                r#"INSERT INTO mail.threads
                     (id, account_id, user_id, subject, message_count, unread_count, has_attachments,
                      snippet, last_sender_name, last_sender_email, last_message_at, category)
                   VALUES ($1, $2, $3, $4, 1, 1, $5, $6, $7, $8, $9, 'main')"#,
            )
            .bind(thread_id)
            .bind(target.0)
            .bind(target.1)
            .bind(subject)
            .bind(has_att)
            .bind(&snippet)
            .bind(sender_name)
            .bind(sender_email)
            .bind(now)
            .execute(&mut tx)
            .await?;
            crate::db::query(
                r#"INSERT INTO mail.messages
                     (id, thread_id, account_id, user_id, message_id, imap_uid, imap_folder,
                      from_name, from_email, to_addresses, cc_addresses, bcc_addresses,
                      subject, body_text, body_html, attachments, is_read, folder, category,
                      sent_at, received_at)
                   VALUES ($1, $2, $3, $4, $5, NULL, 'INBOX',
                           $6, $7, $8, $9, $10,
                           $11, $12, $13, $14, FALSE, 'inbox', 'main', $15, $15)"#,
            )
            .bind(kubuno_db::new_id())
            .bind(thread_id)
            .bind(target.0)
            .bind(target.1)
            .bind(message_id)
            .bind(sender_name)
            .bind(sender_email)
            .bind(serde_json::to_value(to).unwrap_or_else(|_| json!([])))
            .bind(serde_json::to_value(cc).unwrap_or_else(|_| json!([])))
            .bind(json!([]))
            .bind(subject)
            .bind(&body_text)
            .bind(body_html)
            .bind(attachments)
            .bind(now)
            .execute(&mut tx)
            .await?;
            tx.commit().await
        }
        .await;
        match result {
            Ok(()) => delivered += 1,
            Err(e) => tracing::error!(error = %e, "Demo local delivery failed"),
        }
    }
    delivered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_account_operations_are_refused() {
        for (m, p) in [
            (Method::POST, "/accounts"),
            (Method::POST, "/accounts/test"),
            (Method::PATCH, "/accounts/abc"),
            (Method::POST, "/accounts/abc/test"),
            (Method::POST, "/accounts/abc/sync"),
            (Method::POST, "/oauth/google/start"),
            (Method::GET, "/oauth/providers"),
            (Method::PUT, "/admin/relay"),
            (Method::POST, "/admin/mailboxes"),
            (Method::PUT, "/forwarding"),
            (Method::PUT, "/pop-imap"),
            (Method::PUT, "/vacation"),
            (Method::POST, "/send-as"),
            (Method::POST, "/mailbox-credentials"),
            (Method::POST, "/dkim"),
            (Method::GET, "/diagnostics"),
            (Method::POST, "/internal/migration/run"),
            (Method::GET, "/avatar"),
            (Method::POST, "/api/v1/mail/accounts"),
        ] {
            assert!(is_blocked(&m, p), "{m} {p} should be refused");
        }
    }

    #[test]
    fn everyday_mail_stays_open() {
        for (m, p) in [
            (Method::GET, "/accounts"),
            (Method::GET, "/accounts/abc"),
            (Method::DELETE, "/accounts/abc"),
            (Method::GET, "/threads"),
            (Method::POST, "/threads/abc/star"),
            (Method::POST, "/send"),
            (Method::POST, "/drafts"),
            (Method::POST, "/labels"),
            (Method::GET, "/pgp/keys"),
            (Method::GET, "/forwarding"),
            (Method::GET, "/messages/abc/attachments/0"),
        ] {
            assert!(!is_blocked(&m, p), "{m} {p} should stay open");
        }
    }

    #[test]
    fn account_ids_are_stable_and_distinct() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        assert_eq!(demo_account_id(a), demo_account_id(a));
        assert_ne!(demo_account_id(a), demo_account_id(b));
        assert_ne!(demo_account_id(a), a);
    }

    #[test]
    fn address_slugs_are_safe() {
        assert_eq!(address_slug("Ada.Lovelace@example.org"), "ada.lovelace");
        assert_eq!(address_slug("we ird+tag@x.org"), "weirdtag");
        assert_eq!(address_slug("@x.org"), "demo");
        assert!(address_slug(&"a".repeat(100)).len() <= 32);
    }

    #[test]
    fn html_is_escaped() {
        assert_eq!(html_of(&["a<b>&"]), "<p>a&lt;b&gt;&amp;</p>");
    }
}
