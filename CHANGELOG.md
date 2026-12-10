# Changelog

All notable changes to **kubuno-mail** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this
project adheres to [Semantic Versioning](https://semver.org/). Entries are added under
`[Unreleased]` **as the change is made**; `_tools/release.sh` stamps them under the version
number at release time, and CI publishes that section as the GitHub Release notes.

## [Unreleased]

## [0.1.10] - 2026-12-10

### Added
- **Demo mode** (`KUBUNO_DEMO_MODE=1`, set by the core on a public demo). No real mailbox can be connected: creating, editing, testing or synchronising an account, OAuth sign-in, send-as addresses, forwarding, POP/IMAP import, automatic replies, relay and DKIM settings, DNS diagnostics and sender logo lookups are refused with HTTP 403 ("Disabled in the demo"), and the SMTP, IMAP and POP3 services, the outbound queue and the synchronisation workers are not started. Every user gets, on first access, a fictional local mailbox filled with sample data (inbox with unread messages, sent, drafts, spam and trash, labels, threads in French and English, small attachments, all on `example.com`, `example.org` and `demo.example.org`). Messages sent in the demo are delivered only inside it: to the sender's Sent folder and to the inbox of any other demo mailbox among the recipients. The settings screens hide the connection controls and explain why.

### Fixed
- `build_kbpkg.sh` no longer fails on Windows (Git Bash) with "Système non pris en charge : Windows_NT": the `OS` environment variable that Windows sets is now recognised (as are MINGW/MSYS/Cygwin `uname` values) and maps to the `windows` target.

## [0.1.9] - 2026-12-10

### Changed
- Visual Studio web projects (`.esproj`) now reference `Kubuno.Web.Sdk` 1.0.2, the version shipped with the Kubuno Visual Studio extension, which removes the MSB4240 conflicting-version warning when building a solution.
- Rust projects now build with `Kubuno.Rust.Sdk` 1.1.2, which fixes the workspace build arguments being passed to cargo as a single argument.
- Mobile app built on the Kubuno mobile crates 0.1.5-alpha. The inbox icon shows again in the inbox, menu and move views.
- Mobile: the offline cache moved from the secure store to the app's private cache directory (the OS may clear it); what an earlier version stored is moved over and removed from the secure store. The app now builds on the shared mobile crates `mobile-v0.1.2-alpha` (tiny-skia 0.12).

### Fixed
- Mobile app: the Android build now passes `cargo clippy -D warnings` (a false-positive thread-local lint on the Android target is silenced), and the lock file follows the shared mobile crates.
- Mobile app: the unit tests of the compose and send screens no longer fail at random when run in parallel (they now take the shared UI lock).

### Added
- Mobile: attaching files now works through the platform picker (several files at once), saving an attachment goes to the device (Downloads on Android, the Files sheet on iOS), and new mail raises a local notification whose tap opens the conversation. The app runs a sync tick on its own while it is used (at most once a minute); mail that arrives while nobody touches the app is not announced yet (no remote push, no shell timer).
- Mobile: a long press on a conversation starts the selection with it ticked.
- Mobile: `mobile/android/build-apk.sh`, the wrapper that builds an APK with the Java glue (file picker, camera, notification taps) from this repository without a core checkout. It takes effect once the app moves to a core mobile tag that contains the glue; the Android crate already carries the manifest entries.
- **Mobile app: select several conversations.** A select button in the list's bar puts the list in selection mode: tapping a row ticks it (its avatar turns into a check mark and the row turns pale blue) instead of opening it, and the bar shows the count, a select-all button, and archive, delete (with a confirmation), mark read / unread, and the sheet with star, move, labels and spam, all applied to the ticked conversations.
- **Mobile app: archive, delete, star, mark unread, spam, move and labels.** The conversation screen now has an action bar: archive, delete (it asks for a confirmation first and puts the conversation in the trash), mark unread, and a sheet with the other actions: star / unstar (the star beside the subject also toggles), move to the inbox, the archive or spam, report as spam, and add or remove your labels. Every action takes effect on screen at once and is undone, with a message, if the server cannot be reached.
- **Mobile app: every folder, the drafts and your labels.** The bottom bar now switches between the inbox, the starred conversations, the sent messages and the drafts, and the menu button opens the full list of places (inbox, starred, sent, drafts, archive, spam, trash, all messages) with their unread counters, followed by your labels; tapping a place or a label loads its conversations. The title of the list follows the place and an empty place says so. The screens can now be rendered with a populated sample mailbox (`render_views`).
- Mobile: the settings list the mail accounts (hosted mailbox and external accounts).
- Mobile: offline cache (the inbox and the last opened conversations are kept in the device secure store and shown before the network answers, and a cached conversation stays readable offline), a sync tick for the shell and a new-mail notification hook with a deep link that opens the conversation.
- Mobile: search across every folder (the server operators such as from: and has:attachment work); a result opens in the reader and closing it comes back to the results.
- Mobile: drafts. What is typed is saved as a draft when leaving the compose screen (updated on the next save, removed by the server once sent); the Drafts list opens a draft to go on writing, and drafts can be selected and deleted.
- Mobile: attachments. Files of a received message are listed in the reader and saved on the device with a tap; files can be added to a new message (up to 10 files, 20 MB in all) and are sent with it.
- Mobile: reply, reply to all and forward from the reader, with the quoted message, Cc/Bcc fields, a switch between mail accounts, and the answered message sent as the reply target.
- **Mobile app: read your mail from your Kubuno server.** The Rust mobile app's inbox is now
  driven by the live Mail module instead of placeholder rows. It opens the shared sign-in when no session is stored
  (or restores the last one) and lists the inbox's conversations, newest first: sender (with the message count of a
  long conversation), subject, a preview, the date the way the web writes it (the time today, then « 12 oct. », then
  the year), the unread, starred and attachment marks;
  older conversations load on demand and the refresh button reloads the list. Tapping a conversation opens it:
  each message shows its sender, date, recipients and the text of its body (an HTML message is shown as its text;
  attachments are listed at the end, their download is not wired). Dates follow the phone's time zone. The settings
  screen shows who is signed in and signs out. Reply, forward, archive, delete, star, mark unread, the other
  folders, labels, search, rich HTML rendering and offline use are not wired yet.
- **Mobile app: write and send a message, and opening a conversation marks it read.** The pencil button of the inbox
  opens a new message with three fields (To, Subject, Message) and the account it leaves from ("De : ..."). To takes
  one or several addresses separated by commas, semicolons or spaces (`Name <address>` works too); each is checked,
  and what is missing (a recipient, a subject, a message) is said under the fields instead of sending. The send goes
  to your mailbox's `POST /send` as plain text turned into safe HTML, under an idempotency key: if the answer is
  lost or the server refuses, the text stays on screen, the reason is shown (the server's own wording for a refusal,
  « pas de connexion » when offline), and sending the same message again reuses its key so it can never be delivered
  twice. A sent message returns to the inbox with « Message envoyé. » and the list reloads (a message to yourself
  is in it). Closing the screen keeps what was typed; signing out forgets it. Opening an unread conversation tells
  the server it was read (`POST /threads/{id}/read`): the unread styling clears at once and comes back if the server
  could not be told. Reply, forward, attachments, drafts and rich text are not wired yet, and the message is one
  paragraph for now (the on-screen keyboard's Enter moves to the next field; multi-line editing is a renderer
  feature still to come).
- **Mobile app**: the Kubuno Mail Android app now lives in this repository under `mobile/` (moved from the `kubuno/mobile` repository with its history). It builds on its own against the shared Kubuno mobile libraries published from the core (`com.kubuno.mobile:*`), and a `mobile-v<version>` tag releases its APK (workflow `mobile.yml`).

- **Mail now runs on MySQL 8.4, MariaDB 12.3 and SQLite as well as PostgreSQL.** The same binary connects to
  whichever database engine the administrator chose for the instance: mailboxes, aliases, distribution lists,
  sending and receiving, the IMAP/POP3/SMTP services (CONDSTORE/QRESYNC included), search, filters, labels,
  spam training, delegation and every other setting work identically on the four servers. A MySQL, MariaDB or
  SQLite installation starts from one schema that matches the PostgreSQL one table for table and key for key.

### Changed
- Mobile client now depends on core's mobile crates through the published `mobile-v0.1.1-alpha` tag, so the repository builds on its own.

- **Mobile app: unread, starred and attachments read like the web app.** The inbox rows use the renderer's new
  binding primitives instead of workarounds: an unread conversation is in real bold (sender and subject) with a blue
  date on a white row, a read one is regular on the web's pale blue-grey row, a starred one shows a star and one with
  attachments a paperclip (the dot before the sender and the « Suivi » / « PJ » words are gone), and each sender's
  avatar has the web's colour for that name (ten colours, the same hash). The reader shows the star beside the
  subject. Empty status lines no longer leave a blank row above the list.
- **Mobile app: HTML messages read cleanly.** A message written in the web composer or sent from the app carries a
  plain-text part the server makes from the HTML, which leaked Markdown marks (`#`, `**`, `*`, `>`, `[1]: ...`),
  broke every paragraph at 80 columns and drew tables with box lines. When the plain-text part looks generated that
  way, the reader now shows the text of the HTML part instead: paragraphs run on, headings and emphasis are plain,
  lists are `- ` lines and a table keeps each row on one line (`Juillet | 12 400`). A text part someone wrote is
  shown as it is. The one-line preview of such a message in the
  inbox loses the same marks.
- **The mobile app moves to Kubuno views (Rust), laid out like the desktop app.** `mobile/` is now a Cargo
  workspace: `common/kubuno-mail-mobile-common` (the app's `.kbview` screens, edited in Visual Studio),
  `android/kubuno-mail-mobile-android` (the APK - package `com.kubuno.mail`, launcher icon = the module's web logo)
  and `ios/kubuno-mail-mobile-ios`, shown in the Visual Studio solution under `Mobile/Common`, `Mobile/Android` and
  `Mobile/iOS`. The screens used to live inside the core's mobile renderer; they are now the module's own, rendered
  and run by the shared Kubuno mobile renderer and Android / iOS shells of the core. The previous Mail
  Kotlin/Jetpack Compose app is retired from `mobile/` - it stays in the git history as the functional reference for
  migrating the app's behaviour (data, server calls), which is still to come. The `mobile` workflow builds the new
  APK with cargo-apk.
- **Android: the Kubuno logo is the current mark.** The app's `ic_kubuno_logo` drawable (the Kubuno mark in
  the drawer and the notification icon) shows the six aperture blades around the cube instead of
  the old "K" monogram, still as a single-colour vector tinted by the app.

- **The repository is organised by platform.** The server (its sources, migrations, tests and configuration
  example) moves to `server/` and the web frontend to `web/`, with their history. The `.kbpkg` is unchanged
  (same files, same contents); the build script, the CI workflows, the Makefile and the Visual Studio solution
  follow.
- **Visual Studio solution versioned with the repository** (`Kubuno.Mail.slnx`, generated by vskubuno, the naming of
  every Kubuno repository): the server is the project `Kubuno.Mail.Server`, the frontend `Kubuno.Mail.Web`, in
  the solution folders Server, Libraries and Frontend, with the shared launch profile "Mail (Kubuno Core + browser)".
  The crate and npm names do not change.

- **Upgrading from an earlier release (PostgreSQL):** one migration (000043) converts three list columns to
  JSON arrays in place - the labels of a message, the destinations of an alias and the allowed senders of a
  mailing list - so the same code reads them on every engine. Nothing is lost and no setting changes; on a
  very large mailbox the conversion of `mail.messages` takes a moment at the first start.
- **IMAP IDLE on MySQL/MariaDB and SQLite** reports new mail and flag changes within about five seconds (the
  session polls the mailbox state); on PostgreSQL it stays instantaneous (`LISTEN`/`NOTIFY`).
- **Search on SQLite** ignores letter case for unaccented letters only, and the `+word` exact-word operator
  matches the word anywhere; PostgreSQL and MySQL/MariaDB keep case- and accent-insensitive search.

### Fixed

- **A request to an API path the module does not have answers 404 again** instead of 401 ("authentication
  required"), which wrongly suggested the path existed behind the internal guard.
- **DKIM key rotation on an instance whose database uses a schema prefix** no longer fails on the old
  "one key per domain" rule, which an earlier migration could not find under a prefixed schema name.

### Security

- **The signed-in user is now taken from the core's signed identity token only.** The module used to trust the
  plain `X-Kubuno-User-Id` / `-Role` / `-Email` headers, so any process able to reach its local port could
  act as any user, administrators included. It now accepts a request only with a valid `X-Kubuno-Auth` token
  signed by the core with this module's own secret, for this module, and not expired (`kubuno-modauth`); the
  plain headers are ignored. With no internal secret configured, every user request is refused. The `/internal/*` guard already refused an empty secret and compared in constant time; it is unchanged in behaviour.

- **Attachments (open, preview, download) and contact avatars no longer rely on the access-token cookie the
  web client used to keep readable by page scripts**; they use short-lived signed tickets. An image
  inserted from Drive into a message is now embedded in the message itself, so neither an internal
  address nor a credential ends up in an e-mail.
- **Connecting a Gmail or Microsoft account no longer depends on a session cookie** on the provider's
  redirect back (which the browser withholds on that cross-site navigation): the single-use, 10-minute
  OAuth `state` recorded when you started identifies you; when a session is present it must be the same
  account. Requires a Kubuno core that issues signed tickets (`POST /api/v1/auth/tickets`) and `@kubuno/sdk` with the signed-URL helpers.
- **Database driver updated, and every query it runs is now fixed text.** The
  driver refuses any SQL string built at run time unless it has been audited: every
  such query here was traced back to its source, and the values a request
  carries are all bound rather than spliced.
- **DNS libraries updated: two vulnerabilities closed.** Everything this module
  does with DNS - finding where to deliver an outgoing message, checking SPF,
  DKIM and DMARC on an incoming one, and the administrator's DNS diagnostic -
  now runs on a release that fixes CPU exhaustion while encoding a DNS message
  (RUSTSEC-2026-0119) and a loop that never ends while validating a DNSSEC
  proof of non-existence (RUSTSEC-2026-0118). A remote name server could reach
  both by answering a query the module had to make.
  That update also changed how DNS queries are sent, so the module now asks one
  name server at a time: the new version drops the retry over TCP when two
  servers answer in parallel that their reply was too big to fit, and a DNS
  reply too big to fit is exactly what a long SPF record or a DKIM public key
  produces. Without this, a perfectly valid record would have read as missing -
  SPF failing on ordinary mail, and the administrator's DNS report calling a
  published record absent.
- **Still outstanding, and narrower than previously stated: the RSA advisory.**
  RUSTSEC-2023-0071 is a timing side-channel in RSA *decryption*, and no fix
  exists for it. The earlier note here overstated its reach: DKIM signing and
  verification never touch the affected code - they use a separate
  implementation that is hardened against this class of attack, and the
  vulnerable one is only ever asked to *create* a DKIM key pair, which the
  advisory does not concern. The one place it does apply is opening an OpenPGP
  message encrypted to an RSA key. The keys this module creates are
  Ed25519/Curve25519 and are never affected; only a secret key an account chose
  to import can be, and even then the timing can only be measured by whoever
  already sees that account's own responses.
- **Input validation library updated.** The version in use carried
  RUSTSEC-2024-0421 through its domain-name parser, which accepted Punycode
  labels that decode to plain ASCII - a mismatch an attacker can use to make two
  different names look like one.

### Fixed

- **Database migrations keep the same checksum on every OS.** The repository now
  pins line endings to LF (`.gitattributes`), so a checkout on Windows no longer
  turns SQL migrations, scripts, manifests or sources into CRLF. A database
  migrated by a Linux build is therefore no longer refused by a Windows or macOS
  build of the same version because its migration checksums differ.

- **A leftover reference to the previous maintainer domain is gone.** The
  domain migration replaced every occurrence but one, which survived because it
  was spelled with different capitalisation.


## [0.1.8] - 2026-09-18

### Security

- **HTML sanitiser updated to a patched release.** `ammonia` moves from 4.1.2
  to 4.2.0, closing two cross-site scripting holes in the sanitiser itself,
  one through MathML and one through SVG animation tags (RUSTSEC-2026-0193,
  RUSTSEC-2026-0213).
- **HTTP/2 layer updated to a patched release.** `h2` moves from 0.4.15 to
  0.4.19, closing a denial of service through unbounded empty DATA frames
  (RUSTSEC-2026-0258).
- **Error library updated to a patched release.** `anyhow` moves from 1.0.102
  to 1.0.104, closing an unsoundness in `Error::downcast_mut()`
  (RUSTSEC-2026-0190).
- **TLS library updated to a patched release.** The pinned `rustls` carried
  RUSTSEC-2026-0285 (medium). Every outbound HTTPS connection goes through it.

## [0.1.7] - 2026-09-18

### Changed

- **Typing `@` in a recipient field reaches for a person.** One letter after it
  is now enough to be offered a list, instead of the usual two: the `@` has
  already said you are naming somebody rather than typing an address. What
  follows the `@` is what gets searched, and a half-typed `@mar` is no longer
  turned into a recipient of its own when you leave the field.

### Added

- **A recipient pasted as a `Name <address>` string is read as a name and an
  address.** It used to become a single unusable recipient carrying the whole
  string.

- **Writing to someone opens the composer, from anywhere in the instance.** The
  "write to them" action other modules offer beside a person - a guest on a
  calendar event today - used to be a `mailto:` handed to whatever the operating
  system opens, which on an instance that has a mailbox is the wrong answer: it
  loses the signature, the drafts and the sent copy. The composer already
  floated above every module; it is now reachable by them, pre-filled with the
  recipient, without leaving the page you were on. An instance without this
  module keeps the `mailto:`.

### Added
- **"Directions" on an invitation.** When the event carries a place and the Maps module is installed, the invitation card offers Directions beside the answers. It opens Maps in a new tab with the destination already filled in, so the invitation stays open behind it.
- **Guests can answer an invitation straight from the e-mail.** The invitation now ends with a **Répondre** block offering Yes / No / Maybe; each button carries that guest's own link, so anyone can answer from any mail client without signing in to Kubuno. The buttons appear once an administrator has set the instance's public address in Calendar; without it the message explains that the answer is given from the recipient's own calendar, through the attached file.

- **Meeting invitation e-mails.** When Calendar publishes an
  invitation, Mail now sends the invitation e-mail on behalf of the organizer's
  default account: a sober HTML body (event title, when, where, organizer, guest
  list, description) plus a standards-compliant `invite.ics` attachment
  (`text/calendar; method=REQUEST`). A cancellation goes out the same way
  (`method=CANCEL`), and a rescheduled event is flagged "Invitation mise à jour".
  Recipients using any calendar client can accept, decline or answer "maybe"
  straight from the message.
- **RSVPs update the organizer's calendar automatically.** When a guest replies
  to an invitation (`METHOD:REPLY`) and the reply lands in the organizer's local
  mailbox, Mail forwards the response to Calendar so the attendee's status
  (accepted / declined / tentative) is reflected on the event without anyone
  re-entering it. The same happens for a reply that syncs into an organizer's
  external IMAP account (e.g. Gmail).

- **Remote images from an unknown sender are held back, Gmail-style.** A message
  whose images would be fetched from outside the instance now shows a notice -
  "External images are not displayed" - with *Display images* (this message) and
  *Always display images from <sender>* (remembered). Nothing leaves the browser
  until you ask: fetching a remote image tells its host the message was opened.
  Inline (`cid:`), embedded (`data:`) and same-origin images are never touched,
  and CSS backgrounds are neutralised too, not just `<img>`.
- **Administrators define an instance-wide image allowlist** (Mail → Filtering)
  applying to every account on top of each user's own list, the way a Workspace
  allowlist set at the top level applies to all organisations. It ships stocked
  with major legitimate senders, accepts `# comments` for grouping, and an entry
  only takes effect on a DMARC-authenticated message - nobody opted into it
  individually, so a spoofed From must not be able to ride it.

- **Notifications for calendar invitations.** Receiving an invitation, a reply
  to an invitation you sent (accepted / declined / maybe) or a cancellation now
  raises its own notification, on top of the plain "new mail" one. Each is a
  separate activity in Settings → Notifications.
- **Declining an invitation can carry a reason, or propose another time.**
  Choosing "No" opens an optional panel: a note for the organizer (sent as the
  iCalendar COMMENT) and an alternative slot. Filling the slot turns the answer
  into an iTIP counter-proposal (`METHOD:COUNTER`) the organizer can accept.

- **RSVP to calendar invitations, Gmail-style.** An invitation card now offers
  Yes / Maybe / No. Answering emails the organizer a proper iMIP reply
  (`text/calendar; method=REPLY` with the attendee's PARTSTAT), mirrors the
  event into the calendar for Yes/Maybe (confirmed/tentative), and remembers the
  answer so the chosen button stays selected on reload.

- **Gmail-style rich cards for structured mail.** Emails carrying schema.org
  annotations (JSON-LD) or a calendar invitation (ICS) now show a card above the
  body: calendar events/invitations, flight, hotel, train/bus, restaurant, car
  rental, and order/parcel - with the key details laid out and, where relevant,
  a check-in or tracking link. Event and invitation cards offer "Add to
  calendar" (creates the event in the Calendar module) and a ".ics" download.
  Extraction runs at delivery/sync time, so cards appear on mail received from
  then on.

- **Multiple sources and destinations in the search criteria.** The "From"
  field accepts several addresses, OR-combined (any of these senders); the "To"
  field is a full AND/OR rule tree with nested groups - the same builder as the
  "Additional filters" tab, its conditions locked on `to:`. "To" starts
  compact like "From" - one input and a [+] - and switches to the multi-line
  builder when a second condition is added, collapsing back at one. Both
  round-trip with the bar's query text (`(from:a OR from:b)`, parenthesized pure-`to:`
  groups).
- **Gmail-style contact suggestions in address fields of the search panel.**
  From/To criteria and builder rows whose operator takes an address (`cc:`,
  `bcc:`, `deliveredto:`) suggest contacts as you type - avatar, display name
  and address, merged from the contacts module and the mail address index.
- **Logical repetitions are detected and removed when the search is
  validated.** Clicking "Search" simplifies the rule trees: duplicate
  conditions collapse (`label:x OR label:x` → `label:x`), same-combinator
  nesting flattens, single-child groups unwrap, and boolean absorption applies
  (`A OR (A AND B)` → `A`); duplicate sources are deduplicated too.

- **Search results always carry the filter-chip row** - date, "Has attachment",
  "To", "Exclude promotional offers" (new), "Unread" and the "Advanced search"
  link. On a search view the chips refine the committed query (they append to
  it and lift off it); folder views keep their scoped chip bar.
- **Searching on senders features them above the results** - avatar, display
  name and the address as a mail link that opens the composer prefilled with
  them. Multi-source queries (`(from:a OR from:b)`) show one card per sender,
  flowing side by side on a single row; each card highlights on hover with a
  plain rounded grey rectangle.
- **The committed search lives in the URL** - `#search/<encoded query>`, Gmail
  style: a search survives reloads, can be deep-linked and follows the browser's
  back/forward. Clearing the search returns the hash to the folder.
- **Condition rows can be reordered by drag and drop.** Every condition and
  group carries a grip; dropping between siblings shows a crisp insertion bar
  (no translucent browser ghost), and dropping onto a group's header - which
  highlights - moves the node *into* that group. Conditions and whole groups
  move freely between root and any group; a group can never be dropped into its
  own descendants.
- **Uniform field typography in the advanced panel.** The free-value inputs
  render at the same 14px as every dropdown (the coarse-pointer 16px anti-zoom
  guard was out-specifying the primitives' size on some devices).
- **The search language accepts an explicit `AND`.** `(-in:spam AND in:trash) OR
  is:subscription` now parses as intended: `AND` is a combinator (juxtaposition
  already meant AND), no longer a literal word to search for.
- **The "Additional filters" tab is now a full recursive condition tree** - the
  standard query-builder model: every group carries one combinator ("all
  conditions (AND)" / "any condition (OR)") and holds conditions, raw
  expressions and nested groups, with "Condition" / "Group" buttons and per-node
  deletion at every level. Any parenthesized AND/OR mix decomposes into editable
  rows, and every edit rewrites the search bar live with correct parentheses.
  Top-level OR chains are kept whole when pre-filling (so `from:a OR from:b` is
  never silently split into a plain "From" field).

- **A new search operator, `is:subscription`.** It matches messages that carry
  a `List-Unsubscribe` header - the same population the "Manage subscriptions"
  view is built on. It combines with every other operator (`from:`, `in:`,
  `OR`, negation, parentheses), and is suggested in the search bar.

### Fixed
- **Sent messages keep their formatting.** Every outgoing message was cleaned with a policy that strips `style` outright, so bold colours, spacing and alignment were lost the moment a message left - invitations arrived at their guests as an unstyled table. Sending now applies the module's own vetted policy, the same one the reader uses.
- **A conversation carrying an attachment now opens on a single click, wherever you click it.** The attachment strip stretches across the whole row, and it swallowed clicks: the entire lower half of such a row opened nothing, so it often took a second click higher up. Clicking an attachment chip still previews that file instead of opening the conversation.
- **Sender, subject and date stay on the first line of a row.** When an attachment chip added a second line, they drifted to the vertical middle of the taller row; the chips now sit on the line below, with everything else aligned on the first.
- **Clicking a folder or label in the sidebar now leaves the search**, the way it does in any mail client: the search box empties and the folder shows its own content. The committed query used to stay applied on top of every folder you clicked, so the list never changed - only the highlighted row did. Back/forward out of a search and the inbox categories behave the same way. The URL is now the single source of truth for being in a search (`#search/<query>`).
- **Searching from a page without a message list now shows the results.** A search committed from Settings, Manage subscriptions, Drafts or Scheduled - by typing in the bar or by clicking a sender on the subscriptions page - opens the mailbox on that search instead of leaving you on the page you came from.
- An iMIP reply (RSVP) that omits `DTSTART` - allowed by RFC 5546 - is now recognised and forwarded to the organizer's calendar instead of being silently ignored.

- **A sender can no longer impersonate someone in the interface.** A display
  name carrying somebody else's address (a spoofed display name sent from
  elsewhere) now shows the real address next to it - on mobile too, where it
  used to be hidden - with a warning chip. Bidi and invisible characters are
  stripped from every attacker-authored text, so an attachment named
  `annexe_<RLO>gpj.exe` no longer paints itself `annexe_exe.jpg`. Punycode
  domains are flagged, with their Unicode form in the tooltip.
- **Links in rich cards are restricted to http(s).** The `url`, `checkinUrl` and
  `trackingUrl` fields come from the sender's own JSON-LD or `.ics`, and were
  stored and rendered unchecked - protection rested on React refusing
  `javascript:` hrefs, i.e. on a framework version. They are now validated at
  extraction (the key is dropped from the stored node), again when parsed, and
  once more where the link is built.
- **IMAP ingestion is bounded.** A hostile or misbehaving IMAP server could make
  the module load an unbounded batch into memory: message sizes are now read
  first (`RFC822.SIZE`) so oversized messages are skipped without downloading,
  fetches are grouped under a byte budget, and attachments are capped per
  message in count and in total size - the message is kept, only the excess
  parts are dropped. Attachment bytes are borrowed rather than copied, halving
  the resident cost of an ingest.

- **Trust indicators no longer read as guarantees when nothing was verified.**
  "Sent by", "signed by" and "security" are read from headers the message
  carries. Our own SMTP server checks SPF/DKIM/DMARC on delivery, but a message
  synced from an external mailbox arrives with none of that - so a forged
  `DKIM-Signature: d=paypal.com` displayed as "signed by paypal.com". Unless the
  message actually passed DMARC, these values are now marked "(non vérifié)".

- **An attachment can no longer be rendered as a document in Kubuno's origin.**
  Attachments were served `inline` with the `Content-Type` the SENDER wrote, so
  an HTML or SVG part opened as a page with the reader's session - and a second
  part declared `application/javascript` loaded from that page same-origin,
  defeating `script-src 'self'`. Only a short list of previewable types (images,
  PDF, audio, video) keeps its type and stays `inline`; everything else is
  served as `application/octet-stream` with `Content-Disposition: attachment`.
  Both cases now carry `nosniff` and a sandbox CSP, and control characters -
  bidi overrides included - are stripped from the filename.

- **The reader enforces the same policy as the server.** A message stored before
  the server rules were tightened still carries whatever was allowed the day it
  arrived, so the last pass before the markup reaches a live document now blocks
  the same things: inline `data:`/`cid:` accepted only as an image source, e-mail
  CSS scrubbed of `@import` and the script-in-CSS hooks, and `svg`/`math`/
  `template`/form controls refused outright.

- **Nothing in an e-mail can execute.** The body sanitiser was audited against
  Gmail's policy and hardened: `data:` and `cid:` URLs are now accepted ONLY as
  an image source, so a link can no longer carry an inline
  `data:text/html;base64,<script>` document; and e-mail CSS - which the
  sanitiser passed through untouched - is stripped of `@import` (which pulls a
  remote stylesheet) and of the legacy script-in-CSS hooks `expression()`,
  `behavior:` and `-moz-binding`, in `<style>` blocks as well as `style=`
  attributes. Scripts, event handlers, iframes, objects, embeds, forms, `<meta
  refresh>`, `<base>`, `<link>` and SVG were already removed; 21 attack shapes
  are now pinned by tests.

- **The Mail module's settings never reached the admin console.** One
  `[[setting_groups]]` entry declared `title` where the manifest requires
  `label`, so the whole `module.toml` failed to load and NOT ONE of the module's
  68 instance settings was registered.

- **The condition builder's "Condition" and "Group" text buttons are now icon
  buttons with tooltips** - a lighter group header, same actions.
- **One insertion slot per boundary in the condition builder.** "After row N"
  and "before row N+1" were shown as two distinct drop positions when they are
  the same place; drop targets are now normalized to a single slot per sibling
  boundary, so hovering either side of a boundary marks the exact same bar.
- **Drag-and-drop in the condition builder no longer shivers.** The insertion
  bar is drawn as an absolute overlay (an in-flow bar shifted the row under the
  pointer and made the before/after test oscillate), the drop mark only updates
  when the target boundary actually changes (a state write per dragover event
  re-rendered in a loop), and leaving a child no longer clears the mark (the
  dragleave storm made it flicker).

### Changed
- **This module now installs as a Kubuno package (`.kbpkg`) only.** Its system
  packages (Debian/RPM and the Windows and macOS installers) are no longer
  built: the module is distributed as one `.kbpkg` per platform (Linux, Windows,
  macOS) that the Kubuno server installs itself - from the admin console, or
  offline with `kubuno modules:install <file>.kbpkg`.
- Internal refactor: `handlers/messages.rs` (≈1230 lines, a grab-bag of unrelated concerns) was split into a `messages/` module - one file per responsibility (reading, sending, attachments, flags, address suggestions, OpenPGP, calendar-invitation RSVP). No visible or behavioural change; every import path is unchanged.
- **An invitation is presented like a calendar entry.** Its card is now shown above the whole conversation, ahead of the sender's header, rather than inside the message under it - an invitation precedes the mail that carries it. The card leads with the day said plainly ("Tomorrow · 07:30 – 08:30"), then the event name in full size, then where it is held and who is organising it side by side, and finally Yes / No / Maybe. The three answers carry equal weight until one is given, after which it stays marked and the other two step back. The invitation e-mail itself is laid out the same way: the organiser's own words first, then Date, Place and Guests as titled blocks with room to breathe, instead of a cramped label-value table.

- **"Reply all" is hidden when there is no one else to reply to.** On a message
  whose only correspondent is the sender, it would send the exact same mail as
  "Reply", so only "Reply" and "Forward" are offered.


- **The README now opens with the module's logo.** The public README on
  GitHub now shows the module's designer logo (the same PNG shown as the
  browser tab icon and in the applications menu) at the top of the page - the
  repository landing now matches the icon a signed-in user sees inside the
  platform. The image ships in-repo, under `.github/logo.png`, so it renders
  even when the repo is browsed offline.

- **New Mail logo.** The old inline SVG mark is replaced by a raster PNG (blue
  hexagon with an envelope), used in the waffle menu, icon slots and as the
  browser-tab favicon.

- **Square corners on the composer.** The floating composer, its docked
  minimized bar and its full-screen panel now have square corners, matching
  the platform's flat floating-window look.

- **Composer caption buttons match the close button.** Minimize and
  maximize/restore use the same size, hover veil and outer spacing as the
  close button.
- **Classic window-caption glyphs on the composer.** Maximize is now a plain
  square and restore two overlapping squares, instead of diagonal double
  arrows.

- **The advanced search panel gained an "Additional filters" tab - a real
  condition builder.** Operator fragments from the bar's query (parenthesized
  groups, OR chains, any supported operator) are decomposed into editable rows -
  the classic filter-builder layout: an AND/OR connector from the second row, an
  operator picker over the full supported list, an enumerated or free value, an
  exclusion toggle and a per-row delete, plus "Add a condition". Consecutive OR
  rows serialize back as a parenthesized group, and every edit rewrites the
  search bar live. "Has the words" only ever holds free words. The panel sits in
  two tabs (Criteria / Additional filters), uses the shared UI primitives
  throughout, with uniform typography and no separator rules between fields.
- **The advanced search panel mirrors the search bar - both ways.** Opening it
  decomposes the bar's query into the fields (From, To, Subject, "Has the
  words", size, date, scope…), unknown fragments landing verbatim in "Has the
  words"; editing any field rewrites the bar's text live. Fields and query text
  can no longer disagree.

- **Manage subscriptions, redesigned.** The subscription list now shows each
  sender with a coloured avatar, its address on its own column and a
  plain-language frequency ("More than 20 emails recently", "10-20 emails
  recently", …). Clicking a sender opens the mailbox on the full Gmail-style
  query - `from:X (-in:spam OR in:trash) is:subscription` - everywhere but
  spam, trash included, subscription messages only. "Unsubscribe" is a discreet
  inline action that
  first asks for confirmation - "Stop receiving messages from all of X's mailing
  lists?" - before triggering the `List-Unsubscribe`, matching the familiar
  mail-client layout.




### Fixed


- **A withdrawn dependency is no longer used.** A crate deep in the tree
  (`spin` 0.9.8, pulled in through the HTTP stack) was yanked by its authors.
  No vulnerability was announced, but a withdrawn crate has no business in a
  release; the lockfile now takes the version that replaced it.
- **The package could not be built where `zip` is absent.** The Windows job of
  the continuous integration has no `zip`, so the Windows package was simply lost
  the first time it was attempted - a script failure, not a build failure. The
  builder now falls back to 7-Zip, then to PowerShell.
### Added

- **This module now ships a `.kbpkg`** - the single package format a Kubuno
  server installs by itself, the same file on Linux, Windows and macOS. It
  carries the same binary, interface and manifest as the system packages,
  arranged the way the server expects to find a module on disk, plus a
  `SHA256SUMS` so a copy carried offline can be checked without the catalogue.
  Nothing changes for existing installations: the `.deb`, `.rpm`, `.exe` and
  `.pkg` are still published, and a catalogue that sees both simply prefers the
  new one. It is also the only format the server can unpack without an external
  tool, which is what makes one-click installation possible away from
  Debian-like systems.
### Fixed

- **A built package could be thrown away instead of published.** The job that
  attaches a package to the release waited ten minutes for another workflow to
  create that release, then gave up with "release never appeared - build.yml
  likely failed". The diagnosis was wrong: on a repository whose `.deb` takes
  longer than ten minutes to build, the release simply did not exist yet, and a
  package that had built perfectly was discarded. Four modules reached v0.1.6
  with packages missing for some systems because of it. The job now creates the
  release itself when it is missing, so it no longer depends on another workflow
  finishing first.
### Added

- **Security policy and CI quality gate.** A `SECURITY.md` documents how to
  report vulnerabilities, and a CI workflow enforces `clippy -D warnings`, a
  dependency-vulnerability audit (`cargo audit`) and the frontend typecheck/tests.

- **Automatic address attribution.** Once a primary domain is verified (DNS
  proof and MX), every account without a mailbox on it receives one, and so
  does every new account thereafter. The local part is built from an
  administrator's rule (`Attribution des adresses` settings - e.g.
  `{prenom}.{nom}`, tokens `{prenom} {nom} {p} {n} {username}`), accents folded
  and clashes resolved with a numeric suffix. It never overwrites: an address
  set by hand, or from a previous run, is left untouched, and the whole
  behaviour can be turned off. Reconciled on a timer, so nothing is lost to a
  missed event or a restart.

- Mail now publishes, on the platform's event bus, that a recipient exchanged
  with a correspondent. An address book can collect those into its "Other
  contacts" list; mail itself knows nothing about who listens, and publishing
  never affects delivery.


### Changed

- **Pill-shaped buttons are gone from the interface.** Filter chips, view
  segments, tab selectors and action buttons that were drawn as pills now use the
  same 4 px corner radius as every other button - the shape set them apart for no
  reason other than habit. Round buttons that hold a lone icon, avatars, status
  dots and non-clickable badges keep their shape: a circle around a single glyph
  is not a pill.

- **The folder filter chips are no longer pill-shaped.** « De », « Indifférente »,
  « Contient une pièce jointe », « À » and « Non lu » now use the same 4 px corner
  radius as every other button in the product; the pill set them apart for no
  reason other than habit. Round icon-only buttons (zoom, print) and status
  badges keep their shape - a circle around a lone icon is not the same thing.

- The monospace fallback for message bodies no longer names an external font that
  was never shipped; it uses DM Mono, which the instance actually serves.

- Internal refactor: the message composer (`ComposeWindow`) was split into
  focused files (`mail-app/compose/`: `SendButton`, `ComposeFormatToolbar`,
  `ComposeActionBar`, shared `parts`). No visible or behavioural change.

## [0.1.6] - 2026-08-19

### Changed

- Theme tokens: two colours for navigation labels (`--color-text-nav`,
  `--color-text-nav-active`). Every module carries the same token sheet, so the
  values must match across them - whichever bundle loads last would otherwise
  win. No visible change inside this module.
- The search bar follows the new default background (`#e9eef6`).
- Default application background token aligned with the core (`--body-bg` `#f8fafd`). Only
  visible when the module runs standalone: inside the shell the active theme sets it.
- Search bar background now comes from the `--color-search-bg` token (unified at `#e9eef6`)
  rather than a hard-coded colour.

[Unreleased]: https://github.com/kubuno/mail/compare/v0.1.10...HEAD
[0.1.10]: https://github.com/kubuno/mail/releases/tag/v0.1.10
[0.1.9]: https://github.com/kubuno/mail/releases/tag/v0.1.9
[0.1.8]: https://github.com/kubuno/mail/releases/tag/v0.1.8
[0.1.7]: https://github.com/kubuno/mail/releases/tag/v0.1.7
[0.1.6]: https://github.com/kubuno/mail/releases/tag/v0.1.6
