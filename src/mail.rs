//! The burrow's mail: Thunderbird, signed in once by the user, keeps the inbox in sync. We watch the
//! inbox file and send each new message to Open-Pokko, which wakes the Pok up. No password ever goes
//! through here: Thunderbird signs in with the provider's own page (OAuth), on the desktop.

use base64::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, PartialEq)]
pub enum Mail {
    /// Creates the account in Thunderbird and opens it, for the user to sign in.
    Setup { email: String, name: String, imap: String },
    Status,
    /// The messages of a folder, newest first. `since`: seconds since 1970, 0 for all.
    List { folder: String, query: String, since: i64, limit: usize },
    /// One message in full, by its Message-ID.
    Read(String),
    /// One attached file of a message, by its number in the message's list.
    Attachment { id: String, index: usize },
}

fn profile() -> PathBuf {
    crate::home().join(".thunderbird/pokko")
}

fn state_path() -> PathBuf {
    crate::home().join(".config/pokko-burrow/mail.json")
}

/// Where the mail lives, by address. `imap`: given by the Pok for another provider.
fn server(email: &str, imap: &str) -> String {
    if !imap.is_empty() {
        return imap.to_string();
    }
    let domain = email.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    match domain.as_str() {
        "gmail.com" | "googlemail.com" => "imap.gmail.com".into(),
        "yahoo.com" | "yahoo.fr" => "imap.mail.yahoo.com".into(),
        "icloud.com" | "me.com" | "mac.com" => "imap.mail.me.com".into(),
        // Outlook, Hotmail, and most schools and companies (Microsoft 365).
        _ => "outlook.office365.com".into(),
    }
}

impl Mail {
    pub fn parse(kind: &str, args: &Value) -> Result<Mail, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
        match kind {
            "mail_setup" => {
                let email = text("email");
                let ok = |c: char| c.is_ascii_alphanumeric() || "@._+-".contains(c);
                if !email.contains('@') || !email.chars().all(ok) || email.len() > 120 {
                    return Err("Il faut l'adresse e-mail de l'utilisateur.".into());
                }
                let imap = text("imap");
                if !imap.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)) {
                    return Err("Serveur IMAP invalide.".into());
                }
                let name: String = text("name").chars().filter(|c| !"\"\\\n\r".contains(*c)).take(60).collect();
                Ok(Mail::Setup { email, name, imap })
            }
            "mail_status" => Ok(Mail::Status),
            "mail_list" => Ok(Mail::List {
                folder: text("folder").chars().filter(|c| c.is_alphanumeric() || " _-".contains(*c)).take(60).collect(),
                query: text("query").chars().take(200).collect(),
                since: args.get("since").and_then(Value::as_i64).unwrap_or(0),
                limit: args.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 100) as usize,
            }),
            "mail_read" => {
                let id = text("id");
                if id.is_empty() {
                    return Err("Il manque l'identifiant du mail (id, donné par la liste).".into());
                }
                Ok(Mail::Read(id))
            }
            "mail_attachment" => {
                let id = text("id");
                if id.is_empty() {
                    return Err("Il manque l'identifiant du mail (id, donné par la liste).".into());
                }
                Ok(Mail::Attachment { id, index: args.get("index").and_then(Value::as_u64).unwrap_or(0) as usize })
            }
            other => Err(format!("Action inconnue : {other}.")),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Mail::Setup { email, .. } => format!("Thunderbird : boîte {email}"),
            Mail::Status => "Thunderbird : état".into(),
            Mail::List { query, .. } if !query.is_empty() => format!("Thunderbird : chercher « {query} »"),
            Mail::List { .. } => "Thunderbird : derniers mails".into(),
            Mail::Read(_) => "Thunderbird : lire un mail".into(),
            Mail::Attachment { .. } => "Thunderbird : pièce jointe".into(),
        }
    }

    pub fn execute(self) -> Result<Value, String> {
        match self {
            Mail::Setup { email, name, imap } => {
                write_profile(&email, &name, &server(&email, &imap))?;
                launch(true)?;
                std::thread::sleep(Duration::from_secs(8));
                let mut answer = crate::desktop::screenshot().unwrap_or_else(|_| json!({}));
                answer["output"] = json!("Thunderbird est ouvert sur le bureau.");
                answer["status"] = status();
                Ok(answer)
            }
            Mail::Status => Ok(status()),
            Mail::List { folder, query, since, limit } => {
                if configured().is_none() {
                    return Err("Aucune boîte mail n'est branchée dans Thunderbird.".into());
                }
                let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
                let mut found: Vec<Listed> = messages(&folder)
                    .into_iter()
                    .filter(|l| l.message.date >= since)
                    .filter(|Listed { message: m, .. }| {
                        let hay = format!("{} {} {}", m.from, m.subject, m.text).to_lowercase();
                        words.iter().all(|w| hay.contains(w.as_str()))
                    })
                    .collect();
                found.sort_by(|a, b| b.message.date.cmp(&a.message.date));
                let total = found.len();
                let list: Vec<Value> = found
                    .into_iter()
                    .take(limit)
                    .map(|Listed { message: m, unread, bulk, attachments, .. }| {
                        json!({ "id": m.id, "from": m.from, "subject": m.subject, "date": m.date, "preview": m.text.chars().take(300).collect::<String>(), "unread": unread, "bulk": bulk, "attachments": attachments })
                    })
                    .collect();
                Ok(json!({ "mails": list, "total": total, "folders": folders() }))
            }
            Mail::Read(id) => {
                let Listed { message: m, raw, .. } = find_message(&id)?;
                let files: Vec<Value> = attachments(&raw)
                    .into_iter()
                    .enumerate()
                    .map(|(index, f)| json!({ "index": index, "name": f.name, "type": f.kind, "size": f.data.len() }))
                    .collect();
                Ok(json!({ "id": m.id, "from": m.from, "subject": m.subject, "date": m.date, "text": m.text, "attachments": files }))
            }
            Mail::Attachment { id, index } => {
                let Listed { raw, .. } = find_message(&id)?;
                let files = attachments(&raw);
                let count = files.len();
                let f = files.into_iter().nth(index).ok_or_else(|| format!("Ce mail a {count} pièce(s) jointe(s) : index de 0 à {}.", count.saturating_sub(1)))?;
                if f.data.len() > 25_000_000 {
                    return Err("Pièce jointe trop grosse (plus de 25 Mo).".into());
                }
                Ok(json!({ "name": f.name, "type": f.kind, "size": f.data.len(), "base64": base64::engine::general_purpose::STANDARD.encode(&f.data) }))
            }
        }
    }
}

/// The folders Thunderbird keeps on disk: files without an extension, next to their index.
fn folders() -> Vec<String> {
    let mut names = Vec::new();
    for server in std::fs::read_dir(profile().join("ImapMail")).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(server.path()).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            if file.path().is_file() && !name.contains('.') && name != "msgFilterRules" && file.path().with_extension("msf").exists() {
                names.push(name);
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

/// A message of a folder, with what its headers tell beyond the text.
struct Listed {
    message: Message,
    unread: bool,
    /// A newsletter or an advert: sent to a list, with a way to unsubscribe.
    bulk: bool,
    attachments: usize,
    raw: Vec<u8>,
}

/// `<abc@x>`, `abc@x` or ` ABC@x `: the same message.
fn same_id(a: &str, b: &str) -> bool {
    let clean = |s: &str| s.trim().trim_start_matches('<').trim_end_matches('>').trim().to_ascii_lowercase();
    clean(a) == clean(b)
}

fn find_message(id: &str) -> Result<Listed, String> {
    ["", "all"]
        .iter()
        .find_map(|f| messages(f).into_iter().find(|l| same_id(&l.message.id, id)))
        .ok_or_else(|| "Mail introuvable : relance la liste, il a peut-être été déplacé.".to_string())
}

/// A file attached to a message.
pub struct Attached {
    pub name: String,
    pub kind: String,
    pub data: Vec<u8>,
}

/// The attached files of a message, in order: the parts with a file name, or marked as attachments.
pub fn attachments(raw: &[u8]) -> Vec<Attached> {
    let (head, body) = split_head(raw);
    let mut out = Vec::new();
    walk(&head, body, &mut out, 0);
    out
}

fn walk(head: &str, body: &[u8], out: &mut Vec<Attached>, depth: usize) {
    let kind = header(head, "Content-Type");
    let lower = kind.to_ascii_lowercase();
    if lower.starts_with("multipart/") && depth < 8 {
        let boundary = param(&kind, "boundary");
        if boundary.is_empty() {
            return;
        }
        let marker = format!("--{boundary}");
        let mut starts = Vec::new();
        let mut cursor = 0;
        while let Some(at) = find(&body[cursor..], marker.as_bytes()) {
            let start = cursor + at + marker.len();
            starts.push(start);
            cursor = start;
        }
        for window in starts.windows(2) {
            let part = &body[window[0]..window[1] - marker.len()];
            let part = part.strip_prefix(b"\r\n").or_else(|| part.strip_prefix(b"\n")).unwrap_or(part);
            let (h, b) = split_head(part);
            walk(&h, b, out, depth + 1);
        }
        return;
    }
    let disposition = header(head, "Content-Disposition");
    let name = file_name(&disposition, "filename").or_else(|| file_name(&kind, "name"));
    let attached = disposition.to_ascii_lowercase().starts_with("attachment");
    if !attached && name.is_none() {
        return;
    }
    // A picture shown inside the text (a logo, a signature): not a file someone sent.
    if !attached && lower.starts_with("image/") && !header(head, "Content-ID").is_empty() {
        return;
    }
    let encoding = header(head, "Content-Transfer-Encoding").to_ascii_lowercase();
    let data = match encoding.trim() {
        "base64" => base64(body),
        "quoted-printable" => quoted_printable(body, false),
        _ => body.to_vec(),
    };
    let data = data.strip_suffix(b"\r\n").or_else(|| data.strip_suffix(b"\n")).map(<[u8]>::to_vec).unwrap_or(data);
    let mime = lower.split(';').next().unwrap_or("").trim().to_string();
    let name = name.unwrap_or_else(|| format!("piece-jointe-{}", out.len() + 1));
    out.push(Attached { name: name.replace(['/', '\\'], "_"), kind: if mime.is_empty() { "application/octet-stream".into() } else { mime }, data });
}

/// `filename="a.pdf"`, `filename*=utf-8''r%C3%A9sum%C3%A9.pdf` or an encoded word.
fn file_name(value: &str, key: &str) -> Option<String> {
    let plain = param(value, key);
    if !plain.is_empty() {
        return Some(decode_words(&plain));
    }
    // RFC 2231, possibly cut in pieces: name*0*=, name*1*=…
    let mut pieces: Vec<(usize, String)> = value
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .filter_map(|(k, v)| {
            let k = k.trim().to_ascii_lowercase();
            let rest = k.strip_prefix(key)?.strip_prefix('*')?;
            let n = rest.trim_end_matches('*').parse::<usize>().unwrap_or(0);
            Some((n, v.trim().trim_matches('"').to_string()))
        })
        .collect();
    if pieces.is_empty() {
        return None;
    }
    pieces.sort_by_key(|(n, _)| *n);
    let joined: String = pieces.into_iter().map(|(_, v)| v).collect();
    let encoded = joined.splitn(3, '\'').nth(2).unwrap_or(&joined);
    let mut bytes = Vec::new();
    let mut chars = encoded.bytes();
    while let Some(c) = chars.next() {
        if c == b'%' {
            let hex: Vec<u8> = chars.by_ref().take(2).collect();
            if let Ok(b) = u8::from_str_radix(&String::from_utf8_lossy(&hex), 16) {
                bytes.push(b);
            }
        } else {
            bytes.push(c);
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn listed(raw: Vec<u8>, status: u32) -> Option<Listed> {
    let (head, _) = split_head(&raw);
    let message = parse(&raw)?;
    let precedence = header(&head, "Precedence").to_ascii_lowercase();
    let bulk = !header(&head, "List-Unsubscribe").is_empty() || !header(&head, "List-Id").is_empty() || matches!(precedence.trim(), "bulk" | "list" | "junk");
    let lower = String::from_utf8_lossy(&raw).to_ascii_lowercase();
    let attachments = lower.matches("content-disposition: attachment").count();
    // Thunderbird writes flag 0x0001 once a message has been read.
    Some(Listed { message, unread: status & 0x0001 == 0, bulk, attachments, raw })
}

/// Every message of a folder (the inbox by default, "all" for every folder), deleted ones left out.
fn messages(folder: &str) -> Vec<Listed> {
    let wanted = |name: &str| match folder {
        "" => name == "INBOX",
        "all" => true,
        f => name.eq_ignore_ascii_case(f),
    };
    let mut out = Vec::new();
    for server in std::fs::read_dir(profile().join("ImapMail")).into_iter().flatten().flatten() {
        for name in folders() {
            let path = server.path().join(&name);
            if !wanted(&name) || !path.is_file() {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            for raw in split_mbox(&bytes) {
                let (head, _) = split_head(&raw);
                // Thunderbird marks a deleted message (flag 0x0008) until it compacts the folder.
                let status = u32::from_str_radix(header(&head, "X-Mozilla-Status").trim(), 16).unwrap_or(0);
                if status & 0x0008 != 0 {
                    continue;
                }
                if let Some(item) = listed(raw, status) {
                    out.push(item);
                }
            }
        }
    }
    out
}

/// The account, written straight into Thunderbird's settings: no wizard to click through.
fn write_profile(email: &str, name: &str, host: &str) -> Result<(), String> {
    let dir = profile();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Signed in to another address before: start again from a clean profile.
    let prefs = dir.join("user.js");
    if std::fs::read_to_string(&prefs).is_ok_and(|p| !p.contains(&format!("\"{email}\""))) {
        stop();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(state_path());
    }
    let google = host == "imap.gmail.com";
    let lines = [
        ("mail.accountmanager.accounts", "\"account1\"".to_string()),
        ("mail.accountmanager.defaultaccount", "\"account1\"".into()),
        ("mail.account.account1.identities", "\"id1\"".into()),
        ("mail.account.account1.server", "\"server1\"".into()),
        ("mail.identity.id1.useremail", format!("\"{email}\"")),
        ("mail.identity.id1.fullName", format!("\"{name}\"")),
        ("mail.identity.id1.valid", "true".into()),
        ("mail.server.server1.type", "\"imap\"".into()),
        ("mail.server.server1.hostname", format!("\"{host}\"")),
        ("mail.server.server1.port", "993".into()),
        ("mail.server.server1.socketType", "3".into()),
        ("mail.server.server1.userName", format!("\"{email}\"")),
        ("mail.server.server1.name", format!("\"{email}\"")),
        // 10: OAuth2, the provider's own sign-in page. Elsewhere, a normal password asked by Thunderbird.
        ("mail.server.server1.authMethod", if google || host == "outlook.office365.com" { "10" } else { "3" }.into()),
        ("mail.server.server1.check_new_mail", "true".into()),
        ("mail.server.server1.check_time", "1".into()),
        ("mail.server.server1.use_idle", "true".into()),
        ("mail.server.server1.login_at_startup", "true".into()),
        ("mail.server.server1.offline_download", "true".into()),
        ("mail.server.default.offline_download", "true".into()),
        ("mail.shell.checkDefaultClient", "false".into()),
        ("mail.provider.suppress_dialog_on_startup", "true".into()),
        ("mailnews.start_page.enabled", "false".into()),
        ("mailnews.start_page_override.mstone", "\"ignore\"".into()),
        ("mail.inappnotifications.enabled", "false".into()),
        ("mail.spotlight.firstRunDone", "true".into()),
        ("mail.rights.version", "1".into()),
        ("mail.biff.play_sound", "false".into()),
        ("app.update.enabled", "false".into()),
        ("app.donation.eoy.version.viewed", "999".into()),
        ("datareporting.policy.dataSubmissionPolicyBypassNotification", "true".into()),
        ("datareporting.healthreport.uploadEnabled", "false".into()),
        ("toolkit.telemetry.reportingpolicy.firstRun", "false".into()),
    ];
    let text: String = lines.iter().map(|(k, v)| format!("user_pref(\"{k}\", {v});\n")).collect();
    std::fs::write(&prefs, text).map_err(|e| e.to_string())
}

static RUNNING: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn running() -> bool {
    let mut child = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
    let alive = child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
    if !alive {
        child.take();
    }
    alive
}

/// Starts Thunderbird if it isn't running. `front`: in front, for the user to sign in.
fn launch(front: bool) -> Result<(), String> {
    if running() {
        if front {
            let _ = std::process::Command::new("xdotool").args(["search", "--class", "thunderbird", "windowactivate"]).status();
        }
        return Ok(());
    }
    let _ = std::fs::remove_file(profile().join("lock"));
    let child = std::process::Command::new("thunderbird")
        .args(["--profile", &profile().to_string_lossy(), "--no-remote"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Thunderbird ne démarre pas : {e}"))?;
    *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = Some(child);
    Ok(())
}

fn stop() {
    if let Some(mut child) = RUNNING.lock().unwrap_or_else(|p| p.into_inner()).take() {
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        std::thread::sleep(Duration::from_secs(3));
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub fn is_configured() -> bool {
    configured().is_some()
}

/// Opens Thunderbird on the mail profile, in front.
pub fn open() -> Result<(), String> {
    launch(true)
}

fn configured() -> Option<String> {
    let prefs = std::fs::read_to_string(profile().join("user.js")).ok()?;
    let line = prefs.lines().find(|l| l.contains("mail.identity.id1.useremail"))?;
    Some(line.split('"').nth(3)?.to_string())
}

/// The inboxes Thunderbird keeps on disk.
fn inboxes() -> Vec<PathBuf> {
    let root = profile().join("ImapMail");
    std::fs::read_dir(root)
        .map(|dirs| dirs.flatten().map(|d| d.path().join("INBOX")).filter(|p| p.is_file()).collect())
        .unwrap_or_default()
}

fn status() -> Value {
    // Thunderbird keeps the sign-in (OAuth) in its saved logins: present means it worked.
    let logins = std::fs::read_to_string(profile().join("logins.json")).unwrap_or_default();
    let synced = inboxes().iter().any(|p| p.metadata().is_ok_and(|m| m.len() > 0));
    json!({
        "email": configured(),
        "running": running(),
        "signedIn": logins.contains("oauth://") || synced,
        "synced": synced,
    })
}

// ---------- Watching the inbox ----------

/// A new message, as sent to Open-Pokko.
#[derive(Debug, PartialEq)]
pub struct Message {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: i64,
    pub text: String,
}

/// Every few seconds: keeps Thunderbird running and sends the new messages. Runs on its own thread.
pub fn watch(url: String, token: String) {
    let mut sizes: HashMap<PathBuf, u64> = std::fs::read_to_string(state_path())
        .ok()
        .and_then(|t| serde_json::from_str::<HashMap<String, u64>>(&t).ok())
        .map(|m| m.into_iter().map(|(k, v)| (PathBuf::from(k), v)).collect())
        .unwrap_or_default();
    let mut seen: VecDeque<String> = VecDeque::new();
    let mut last_len: HashMap<PathBuf, u64> = HashMap::new();
    let mut waiting = false;
    loop {
        std::thread::sleep(Duration::from_secs(5));
        if configured().is_none() {
            continue;
        }
        // After a restart of the burrow, Thunderbird comes back by itself.
        if !running() {
            let _ = launch(false);
        }
        let mut changed = false;
        for inbox in inboxes() {
            let len = inbox.metadata().map(|m| m.len()).unwrap_or(0);
            // A new inbox is read from its start: the one-hour rule below keeps old mail out.
            let from = *sizes.entry(inbox.clone()).or_insert_with(|| {
                changed = true;
                0
            });
            // Thunderbird compacted the file: nothing new, start from its new end.
            if len < from {
                sizes.insert(inbox.clone(), len);
                changed = true;
                continue;
            }
            // Wait for the file to stop growing: a message may be half written.
            let steady = last_len.insert(inbox.clone(), len) == Some(len);
            if len == from || !steady {
                continue;
            }
            let Ok(bytes) = read_from(&inbox, from) else { continue };
            let mut delivered = true;
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            for message in split_mbox(&bytes).iter().filter_map(|m| parse(m)) {
                // The first sync brings old mail: only what arrived in the last hour is news.
                if seen.contains(&message.id) || (message.date > 0 && now - message.date > 3600) {
                    continue;
                }
                let body = json!({ "kind": "mail", "mail": { "from": message.from, "subject": message.subject, "date": message.date, "text": message.text } });
                match crate::link::post(&url, "/api/nest/event", Some(&token), body, 30) {
                    // Open-Pokko is restarting or out of reach: the same messages again in a moment.
                    Err((status, error)) if status == 0 || status >= 500 => {
                        if !waiting {
                            eprintln!("Mail not delivered to Open-Pokko yet: {error}");
                        }
                        waiting = true;
                        delivered = false;
                        break;
                    }
                    Err((_, error)) => eprintln!("Mail not delivered to Open-Pokko: {error}"),
                    Ok(_) => waiting = false,
                }
                seen.push_back(message.id.clone());
                if seen.len() > 500 {
                    seen.pop_front();
                }
            }
            if delivered {
                sizes.insert(inbox.clone(), len);
                changed = true;
            }
        }
        if changed {
            let map: HashMap<String, u64> = sizes.iter().map(|(k, v)| (k.to_string_lossy().into(), *v)).collect();
            let _ = std::fs::write(state_path(), serde_json::to_string(&map).unwrap_or_default());
        }
    }
}

fn read_from(path: &Path, offset: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(20_000_000).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// An mbox file: each message starts with a line "From ...".
pub fn split_mbox(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut messages = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"From ") {
            if !current.is_empty() {
                messages.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.extend_from_slice(line);
    }
    if !current.is_empty() {
        messages.push(current);
    }
    messages
}

fn split_head(raw: &[u8]) -> (String, &[u8]) {
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, 4)).or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2)));
    match at {
        Some((i, n)) => (String::from_utf8_lossy(&raw[..i]).into_owned(), &raw[i + n..]),
        None => (String::from_utf8_lossy(raw).into_owned(), &[]),
    }
}

fn header(head: &str, name: &str) -> String {
    let mut value = String::new();
    let mut inside = false;
    for line in head.lines() {
        if inside && line.starts_with([' ', '\t']) {
            value.push(' ');
            value.push_str(line.trim());
        } else if inside {
            break;
        } else if line.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name)) && line.as_bytes().get(name.len()) == Some(&b':') {
            value = line[name.len() + 1..].trim().to_string();
            inside = true;
        }
    }
    value
}

fn param(value: &str, name: &str) -> String {
    value
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

/// Windows-1252 puts letters where Latin-1 has control codes: ’ “ ” € œ … Browsers read Latin-1 this way too.
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

fn charset_text(bytes: &[u8], charset: &str) -> String {
    let c = charset.to_ascii_lowercase();
    if c.contains("8859") || c.contains("1252") || c.contains("latin") {
        bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { CP1252[b as usize - 0x80] } else { b as char }).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn quoted_printable(text: &[u8], underscore: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b'=' if i + 1 < text.len() && (text[i + 1] == b'\n' || text[i + 1] == b'\r') => {
                i += if text.get(i + 1) == Some(&b'\r') && text.get(i + 2) == Some(&b'\n') { 3 } else { 2 };
            }
            b'=' if i + 2 < text.len() => match u8::from_str_radix(std::str::from_utf8(&text[i + 1..i + 3]).unwrap_or("zz"), 16) {
                Ok(b) => {
                    out.push(b);
                    i += 3;
                }
                Err(_) => {
                    out.push(b'=');
                    i += 1;
                }
            },
            b'_' if underscore => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn base64(text: &[u8]) -> Vec<u8> {
    let clean: Vec<u8> = text.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(&clean).unwrap_or_default()
}

/// "=?utf-8?B?...?=" in a header.
pub fn decode_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("=?") {
        let Some(parts) = rest[start + 2..].splitn(3, '?').collect::<Vec<_>>().get(..3).map(|p| p.to_vec()) else { break };
        let (charset, encoding, tail) = (parts[0], parts[1], parts[2]);
        let Some(end) = tail.find("?=") else { break };
        let before = &rest[..start];
        // Spaces between two encoded words don't count.
        if !(out.ends_with('\u{0}') && before.trim().is_empty()) {
            out.push_str(before);
        }
        out = out.trim_end_matches('\u{0}').to_string();
        let data = tail[..end].as_bytes();
        let bytes = if encoding.eq_ignore_ascii_case("b") { base64(data) } else { quoted_printable(data, true) };
        out.push_str(&charset_text(&bytes, charset));
        out.push('\u{0}');
        rest = &tail[end + 2..];
    }
    out.push_str(rest);
    out.replace('\u{0}', "")
}

/// `depth`: parts inside parts, as deep as real mail goes, no deeper.
fn body_text(head: &str, body: &[u8], depth: usize) -> (String, bool) {
    let kind = header(head, "Content-Type");
    let lower = kind.to_ascii_lowercase();
    if lower.starts_with("multipart/") && depth < 8 {
        let boundary = param(&kind, "boundary");
        if boundary.is_empty() {
            return (String::new(), false);
        }
        let marker = format!("--{boundary}");
        let text = body;
        let mut html = String::new();
        let mut cursor = 0;
        let mut parts = Vec::new();
        while let Some(at) = find(&text[cursor..], marker.as_bytes()) {
            let start = cursor + at + marker.len();
            parts.push(start);
            cursor = start;
        }
        for window in parts.windows(2) {
            let part = &text[window[0]..window[1] - marker.len()];
            let part = part.strip_prefix(b"\r\n").or_else(|| part.strip_prefix(b"\n")).unwrap_or(part);
            let (h, b) = split_head(part);
            let (found, is_html) = body_text(&h, b, depth + 1);
            if !found.trim().is_empty() && !is_html {
                return (found, false);
            }
            if html.is_empty() {
                html = found;
            }
        }
        return (html, true);
    }
    if !(lower.is_empty() || lower.starts_with("text/")) {
        return (String::new(), false);
    }
    let encoding = header(head, "Content-Transfer-Encoding").to_ascii_lowercase();
    let bytes = match encoding.as_str() {
        "base64" => base64(body),
        "quoted-printable" => quoted_printable(body, false),
        _ => body.to_vec(),
    };
    let text = charset_text(&bytes, &param(&kind, "charset"));
    if lower.starts_with("text/html") {
        (strip_html(&text), true)
    } else {
        (text, false)
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Text of an HTML mail, with its links written out: a sign-in link must survive.
pub fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    let lower_all = html.to_ascii_lowercase();
    let mut offset = 0;
    let mut skip_until: Option<&str> = None;
    while let Some(open) = rest.find('<') {
        if skip_until.is_none() {
            out.push_str(&rest[..open]);
        }
        let Some(close) = rest[open..].find('>') else { break };
        let tag = &rest[open + 1..open + close];
        let lower = lower_all[offset + open + 1..offset + open + close].to_string();
        if let Some(end) = skip_until {
            if lower.starts_with(end) {
                skip_until = None;
            }
        } else if lower.starts_with("style") || lower.starts_with("script") || lower.starts_with("head") {
            skip_until = Some(if lower.starts_with("style") { "/style" } else if lower.starts_with("script") { "/script" } else { "/head" });
        } else if lower.starts_with("a ") {
            if let Some(h) = lower.find("href=") {
                let value = &tag[h + 5..];
                let quote = value.chars().next().unwrap_or(' ');
                let link = if quote == '"' || quote == '\'' { value[1..].split(quote).next().unwrap_or("") } else { value.split([' ', '>']).next().unwrap_or("") };
                if link.starts_with("http") {
                    out.push_str(&format!(" [{}] ", link.replace("&amp;", "&")));
                }
            }
        } else if ["br", "p", "/p", "div", "/div", "tr", "/tr", "li", "h1", "h2", "h3"].iter().any(|t| lower == *t || lower.starts_with(&format!("{t} "))) {
            out.push('\n');
        }
        offset += open + close + 1;
        rest = &rest[open + close + 1..];
    }
    if skip_until.is_none() {
        out.push_str(rest);
    }
    out.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

/// "Tue, 15 Dec 2026 21:50:00 +0100" → seconds since 1970. 0 if unreadable.
pub fn parse_date(value: &str) -> i64 {
    let words: Vec<&str> = value.split_whitespace().filter(|w| !w.ends_with(',')).collect();
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let (Some(day), Some(month), Some(year), Some(time)) = (words.first(), words.get(1), words.get(2), words.get(3)) else { return 0 };
    let Some(month) = months.iter().position(|m| month.to_ascii_lowercase().starts_with(m)) else { return 0 };
    let (Ok(day), Ok(year)) = (day.parse::<i64>(), year.parse::<i64>()) else { return 0 };
    let hms: Vec<i64> = time.split(':').map(|p| p.parse().unwrap_or(0)).collect();
    // Days since 1970, the civil-calendar way.
    let (y, m) = if month < 2 { (year - 1, month as i64 + 10) } else { (year, month as i64 - 2) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let zone = words.get(4).and_then(|z| {
        let sign = if z.starts_with('-') { -1 } else { 1 };
        let digits = z.trim_start_matches(['+', '-']);
        (digits.len() == 4).then(|| sign * (digits[..2].parse::<i64>().unwrap_or(0) * 3600 + digits[2..].parse::<i64>().unwrap_or(0) * 60))
    });
    days * 86400 + hms.first().unwrap_or(&0) * 3600 + hms.get(1).unwrap_or(&0) * 60 + hms.get(2).unwrap_or(&0) - zone.unwrap_or(0)
}

pub fn parse(raw: &[u8]) -> Option<Message> {
    let (head, body) = split_head(raw);
    let id = header(&head, "Message-ID");
    let subject = decode_words(&header(&head, "Subject"));
    let from = decode_words(&header(&head, "From"));
    if from.is_empty() && subject.is_empty() {
        return None;
    }
    let (text, _) = body_text(&head, body, 0);
    let text: String = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    Some(Message {
        id: if id.is_empty() { format!("{from}|{subject}") } else { id },
        from,
        subject,
        date: parse_date(&header(&head, "Date")),
        text: text.chars().take(4000).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_message_is_read_with_its_code_and_its_link() {
        let mbox = "From - Tue Dec 15 21:50:00 2026\nX-Mozilla-Status: 0001\nFrom: =?UTF-8?B?w4ljb2xl?= <noreply@school.eu>\nSubject: =?utf-8?Q?Votre_code_de_connexion?=\nDate: Tue, 15 Dec 2026 21:50:00 +0100\nMessage-ID: <a@b>\nContent-Type: multipart/alternative; boundary=\"XX\"\n\n--XX\nContent-Type: text/html; charset=utf-8\nContent-Transfer-Encoding: quoted-printable\n\n<p>Code : 123 456</p><a href=3D\"https://app.example.com/magic?t=3Dabc&amp;x=3D1\">Se connecter</a>\n--XX--\n\nFrom - Tue Dec 15 21:51:00 2026\nFrom: Paul <p@x.fr>\nSubject: Salut\nDate: Tue, 15 Dec 2026 21:51:00 +0100\nContent-Type: text/plain; charset=utf-8\nContent-Transfer-Encoding: base64\n\nw4dhIHZhID8=\n";
        let messages: Vec<Message> = split_mbox(mbox.as_bytes()).iter().filter_map(|m| parse(m)).collect();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].from, "École <noreply@school.eu>");
        assert_eq!(messages[0].subject, "Votre code de connexion");
        assert!(messages[0].text.contains("Code : 123 456"), "{}", messages[0].text);
        assert!(messages[0].text.contains("https://app.example.com/magic?t=abc&x=1"), "{}", messages[0].text);
        assert_eq!(messages[1].text, "Ça va ?");
        assert_eq!(messages[1].date - messages[0].date, 60);
        assert_eq!(parse_date("Thu, 1 Jan 1970 01:00:00 +0100"), 0);
    }

    #[test]
    fn the_attached_files_of_a_message_come_out_whole() {
        let raw = b"From: Edmond <e@x.fr>\r\nSubject: Avenant\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nCi-joint\r\n--b\r\nContent-Type: application/pdf; name=\"avenant.pdf\"\r\nContent-Disposition: attachment; filename*=utf-8''avenant%20sign%C3%A9.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n--b\r\nContent-Type: image/png\r\nContent-Disposition: inline; filename=\"logo.png\"\r\n\r\nPNG\r\n--b\r\nContent-Type: image/png; name=\"sig.png\"\r\nContent-ID: <sig>\r\n\r\nPNG\r\n--b--\r\n";
        let files = attachments(raw);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "avenant signé.pdf");
        assert_eq!(files[0].kind, "application/pdf");
        assert_eq!(files[0].data, b"%PDF-1.4");
        assert_eq!(files[1].name, "logo.png");
        assert!(attachments(b"From: a\r\nSubject: b\r\nContent-Type: text/plain\r\n\r\nHello\r\n").is_empty());
    }

    #[test]
    fn a_message_id_is_found_with_or_without_its_brackets() {
        assert!(same_id("<CAF12@mail.gmail.com>", "caf12@mail.gmail.com "));
        assert!(!same_id("<CAF12@mail.gmail.com>", "CAF13@mail.gmail.com"));
    }

    #[test]
    fn a_listed_message_says_if_it_is_read_bulk_or_has_files() {
        let raw = b"From: Shop <news@shop.fr>\r\nSubject: Promo\r\nList-Unsubscribe: <mailto:u@shop.fr>\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nSoldes\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\n\r\nxx\r\n--b--\r\n";
        let item = listed(raw.to_vec(), 0x0001).unwrap();
        assert!(!item.unread && item.bulk);
        assert_eq!(item.attachments, 1);
        assert_eq!(item.message.text, "Soldes");
        assert!(listed(b"From: Jo <jo@x.fr>\r\nSubject: Salut\r\n\r\nCoucou\r\n".to_vec(), 0).unwrap().unread);
    }

    #[test]
    fn an_accent_in_a_header_is_only_an_accent() {
        // « é » right where the name of a longer header would end.
        for pad in 0..30 {
            let raw = format!("{}é: x\nFrom: Zoé <z@x.fr>\nSubject: {}é\n\nCoucou\n", "a".repeat(pad), "b".repeat(pad));
            assert_eq!(parse(raw.as_bytes()).unwrap().text, "Coucou");
        }
    }

    #[test]
    fn a_message_folded_in_itself_thousands_of_times_is_survived() {
        let mut raw = String::from("From: a@b.c\nSubject: x\n");
        for n in 0..20_000 {
            raw.push_str(&format!("Content-Type: multipart/mixed; boundary=b{n}x\n\n--b{n}x\n"));
        }
        raw.push_str("\nend\n");
        for n in (0..20_000).rev() {
            raw.push_str(&format!("--b{n}x--\n"));
        }
        assert!(parse(raw.as_bytes()).is_some());
    }

    #[test]
    fn the_apostrophe_of_outlook_is_readable() {
        let raw = b"From: a@b.c\nSubject: =?Windows-1252?Q?L=92offre_=E0_10_=80?=\nContent-Type: text/plain; charset=\"Windows-1252\"\nContent-Transfer-Encoding: quoted-printable\n\nL=92agenda co=FBte 5 =80\n";
        let message = parse(raw).unwrap();
        assert_eq!(message.subject, "L’offre à 10 €");
        assert_eq!(message.text, "L’agenda coûte 5 €");
    }

    #[test]
    fn only_an_address_sets_up_the_mailbox() {
        assert!(matches!(Mail::parse("mail_setup", &json!({ "email": "jo@epitech.eu" })), Ok(Mail::Setup { .. })));
        assert!(Mail::parse("mail_setup", &json!({ "email": "jo\"; rm" })).is_err());
        assert!(Mail::parse("mail_setup", &json!({ "email": "jo@x.fr", "imap": "a b" })).is_err());
        assert_eq!(server("jo@gmail.com", ""), "imap.gmail.com");
        assert_eq!(server("jo@epitech.eu", ""), "outlook.office365.com");
    }
}
