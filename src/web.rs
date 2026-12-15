//! The burrow's browser, which the Poks drive. It is the Chromium of the burrow's desktop, with its own
//! profile (kept in the burrow's files, so a sign-in lasts): you watch it on the live desktop.
//!
//! A Pok doesn't need to see it: it gets the text of the page and a numbered list of what can be
//! clicked. We talk to the browser through a private pipe, so no port is ever opened.

use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("page.js");
const BUBBLE: &str = include_str!("bubble.js");
const RECORDER: &str = include_str!("recorder.js");

#[derive(Debug)]
pub enum Web {
    Open(String),
    /// `quiet`: the server is only checking on the page, no picture needed.
    Read { find: String, part: u64, quiet: bool },
    Click(Target),
    Type { target: Target, text: String, submit: bool },
    Back,
    /// Puts a file of the burrow in a file field of the page.
    Upload { target: Target, path: String },
    /// Brings the window forward, for the user to do something in it.
    Show,
    Close,
    /// The user signs in themselves, in an ordinary window nobody drives: some sites, Google first,
    /// refuse to sign you in otherwise. The session stays in the profile. With `email`, the address
    /// is typed for them; with `wait` false, we come back at once with a picture of the desktop.
    SignIn { url: String, email: String, password: String, wait: bool },
    /// Waits for the user to close that window. `close`: they said they are done, close it ourselves.
    SignInWait { close: bool },
    /// A note in the page telling the user what to do.
    Say { step: String, title: String, text: String },
    /// The user shows a task: opens the page, then notes what they click and type until `RecordStop`.
    RecordStart(String),
    RecordStop,
}

/// An element of the page, as the Pok named it.
#[derive(Debug)]
pub struct Target {
    number: u64,
    /// Set when the user was asked first: what they agreed to.
    agreed: Option<(String, String)>,
}

#[derive(Clone, Deserialize)]
struct Element {
    #[serde(rename = "ref")]
    number: u64,
    name: String,
    /// Clicking it commits to something.
    click: bool,
    /// Typing in it gives away something personal.
    #[serde(rename = "type")]
    typing: bool,
    /// It belongs to a form that sends data.
    post: bool,
}

impl Web {
    pub fn parse(kind: &str, args: &Value) -> Result<Web, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let target = || -> Result<Target, String> {
            let number = args.get("ref").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).ok_or("Il manque le numéro de l'élément.")?;
            let agreed = match (args.get("page").and_then(Value::as_str), args.get("element").and_then(Value::as_str)) {
                (Some(page), Some(element)) => Some((page.to_string(), element.to_string())),
                _ => None,
            };
            Ok(Target { number, agreed })
        };
        Ok(match kind {
            "web_open" => {
                let mut url = text("url").trim().to_string();
                if url.is_empty() {
                    return Err("Il manque « url ».".into());
                }
                if !url.contains("://") {
                    url = format!("https://{url}");
                }
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("Seules les adresses web (http, https) s'ouvrent.".into());
                }
                Web::Open(url)
            }
            "web_read" => Web::Read { find: text("find"), part: args.get("part").and_then(Value::as_u64).unwrap_or(1).clamp(1, 1000), quiet: args["quiet"] == true },
            "web_click" => Web::Click(target()?),
            "web_type" => Web::Type { target: target()?, text: text("text").chars().take(2000).collect(), submit: args["submit"] == true },
            "web_back" => Web::Back,
            "web_upload" => {
                let path = text("path");
                if !path.starts_with('/') || path.contains("..") || !std::path::Path::new(&path).is_file() {
                    return Err("Il faut le chemin complet d'un fichier du terrier, ex. /home/pok/Documents/cv.pdf.".into());
                }
                Web::Upload { target: target()?, path }
            }
            "web_show" => Web::Show,
            "web_close" => Web::Close,
            "web_signin" => {
                let url = text("url");
                if !url.starts_with("https://") && !url.starts_with("http://") {
                    return Err("Il manque l'adresse de connexion.".into());
                }
                let email = text("email").trim().to_string();
                // Typed at the keyboard: an address only, never anything else.
                if !email.is_empty() && !is_email(&email) {
                    return Err("Ce n'est pas une adresse e-mail.".into());
                }
                // Given by the user for this sign-in only: typed once the page asks for it, never shown or kept.
                let password = args["password"].as_str().unwrap_or("").to_string();
                if password.len() > 200 || password.contains('\n') {
                    return Err("Mot de passe illisible.".into());
                }
                Web::SignIn { url, email, password, wait: args["wait"] != false }
            }
            "web_signin_wait" => Web::SignInWait { close: args["close"] == true },
            "web_say" => Web::Say { step: text("step"), title: text("title"), text: text("text") },
            "web_record_start" => {
                let url = text("url").trim().to_string();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("Seules les adresses web (http, https) s'ouvrent.".into());
                }
                Web::RecordStart(url)
            }
            "web_record_stop" => Web::RecordStop,
            other => return Err(format!("Action inconnue : {other}.")),
        })
    }

    pub fn summary(&self) -> String {
        match self {
            Web::Open(url) => format!("Navigateur : ouvrir {url}"),
            Web::Read { .. } => "Navigateur : lire la page".into(),
            Web::Click(t) => format!("Navigateur : cliquer sur {}", label(t.number)),
            Web::Type { target, .. } => format!("Navigateur : écrire dans {}", label(target.number)),
            Web::Back => "Navigateur : page précédente".into(),
            Web::Upload { path, .. } => format!("Navigateur : envoyer le fichier {path}"),
            Web::Show => "Navigateur : te demande un coup de main".into(),
            Web::Close => "Navigateur : fermé".into(),
            Web::SignIn { .. } => "Navigateur : fenêtre de connexion".into(),
            Web::SignInWait { .. } => "Navigateur : attendre la connexion".into(),
            Web::Say { title, .. } => format!("Navigateur : {title}"),
            Web::RecordStart(_) => "Navigateur : enregistrer une tâche".into(),
            Web::RecordStop => "Navigateur : fin de l'enregistrement".into(),
        }
    }

    /// Would this click or this text commit to something? When in doubt, yes.
    pub fn sensitive(&self) -> bool {
        match self {
            Web::Click(t) => element(t.number).is_none_or(|e| e.click),
            // A file leaves the burrow: always worth asking in the careful modes.
            Web::Upload { .. } => true,
            Web::Type { target, submit, .. } => element(target.number).is_none_or(|e| e.typing || (*submit && e.post)),
            _ => false,
        }
    }

    /// What the user is asked to agree to: the page and the element's name.
    pub fn subject(&self) -> Option<(String, String)> {
        let number = match self {
            Web::Click(t) => t.number,
            Web::Type { target, .. } => target.number,
            _ => return None,
        };
        let guard = lock();
        let chrome = guard.as_ref()?;
        let element = chrome.elements.iter().find(|e| e.number == number)?;
        Some((chrome.url.clone(), element.name.clone()))
    }
}

static BROWSER: Mutex<Option<Chrome>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Chrome>> {
    BROWSER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn element(number: u64) -> Option<Element> {
    lock().as_ref()?.elements.iter().find(|e| e.number == number).cloned()
}

fn label(number: u64) -> String {
    element(number).map(|e| format!("« {} »", e.name)).unwrap_or_else(|| format!("l'élément {number}"))
}

/// The browser we can drive, if one is installed.
pub fn find() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("BURROW_BROWSER") {
        return Some(path.into());
    }
    const NAMES: &[&str] = &["chromium", "chromium-browser"];
    let folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    NAMES
        .iter()
        .flat_map(|name| folders.iter().map(move |f| f.join(name)))
        .find(|p| p.is_file())
}

pub fn close() {
    // Dropping it stops the browser.
    lock().take();
}

/// The same server, however its address is written.
fn same_server(a: &str, b: &str) -> bool {
    // From inside a container, the machine itself is `host.docker.internal`.
    fn parts(url: &str) -> Option<(String, u16)> {
        let (scheme, rest) = url.split_once("://")?;
        let authority = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
        let (host, port) = match authority.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())) {
            Some((host, port)) => (host, port.parse().ok()),
            None => (authority, None),
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let host = match host.as_str() {
            "127.0.0.1" | "[::1]" | "0.0.0.0" | "host.docker.internal" => "localhost".to_string(),
            _ => host,
        };
        let port = port.unwrap_or(if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 });
        Some((host, port))
    }
    matches!((parts(a), parts(b)), (Some(x), Some(y)) if x == y)
}

/// A Pok must never reach the page where its own requests are approved.
const OWN: &str = "C'est Open-Pokko lui-même : tu n'y as pas accès.";

/// The ordinary window the user signs in with, while it is open.
static SIGN_IN: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn signing_in() -> bool {
    let mut window = SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let open = window.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    if !open {
        window.take();
    }
    open
}

fn profile() -> PathBuf {
    crate::home().join(".config/pokko-burrow/browser")
}

/// The installed browser, on the Poks' profile.
fn browser() -> Result<std::process::Command, String> {
    let program = find().ok_or("Aucun navigateur dans ce terrier.")?;
    std::fs::create_dir_all(profile()).map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(program);
    command
        .arg(format!("--user-data-dir={}", profile().display()))
        .args(["--no-first-run", "--no-default-browser-check", "--start-maximized"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    Ok(command)
}

fn is_email(text: &str) -> bool {
    let Some((name, domain)) = text.split_once('@') else { return false };
    !name.is_empty()
        && domain.contains('.')
        && text.len() <= 120
        && text.chars().all(|c| c.is_ascii_alphanumeric() || "@._+-".contains(c))
}

/// Opens that window, with a first tab saying what to do. `url`: where to sign in, if known.
/// `direct`: straight to that page, no note first.
fn open_window(url: Option<&str>, direct: bool) -> Result<(), String> {
    if signing_in() {
        return Ok(());
    }
    // Two browsers cannot share a profile.
    close();
    let note = profile().with_file_name("connexion.html");
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let link = url.map(|u| format!("<p><a href=\"{}\">Se connecter &rarr;</a></p>", escape(u))).unwrap_or_default();
    let mut command = browser()?;
    std::fs::write(&note, include_str!("sign-in.html").replace("<!--link-->", &link)).map_err(|e| e.to_string())?;
    // No background mode: closing the window must really close the browser.
    command.args(["--disable-background-mode", "--new-window"]);
    match url {
        Some(url) if direct => command.arg(url),
        _ => command.arg(format!("file://{}", note.display())),
    };
    let child = command.spawn().map_err(|e| format!("Le navigateur ne démarre pas : {e}"))?;
    *SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(child);
    Ok(())
}

/// Opens it on the sign-in page, types the address if we have it, and waits for the user to close it.
fn sign_in(url: &str, email: &str, password: &str, wait: bool) -> Result<Value, String> {
    let fresh = !signing_in();
    open_window(Some(url), !email.is_empty())?;
    if fresh && !email.is_empty() {
        // The page puts the cursor in the address field by itself; we type like a person would.
        std::thread::sleep(Duration::from_secs(5));
        let typed = std::process::Command::new("xdotool").args(["type", "--delay", "40", "--", email]).status().is_ok_and(|s| s.success())
            && std::process::Command::new("xdotool").args(["key", "Return"]).status().is_ok_and(|s| s.success());
        if !typed {
            return Err("Je n'ai pas pu écrire l'adresse dans la fenêtre de connexion.".into());
        }
        if !password.is_empty() {
            type_password_when_asked(password);
        }
    }
    if !wait {
        std::thread::sleep(Duration::from_secs(4));
        let mut answer = crate::desktop::screenshot().unwrap_or_else(|_| json!({}));
        answer["output"] = json!("Fenêtre de connexion ouverte sur le bureau.");
        return Ok(answer);
    }
    wait_for_user(330)
}

/// Types the password only once the screen plainly asks for it (read as text), so it never lands
/// in another field: a captcha, a search box, the address bar.
fn type_password_when_asked(password: &str) {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end && signing_in() {
        std::thread::sleep(Duration::from_secs(2));
        let Ok(lines) = crate::screen::read() else { continue };
        let screen = lines.iter().map(|l| l.text.to_lowercase()).collect::<Vec<_>>().join("\n");
        if asks_password(&screen) {
            let _ = std::process::Command::new("xdotool").args(["type", "--delay", "30", "--", password]).status();
            let _ = std::process::Command::new("xdotool").args(["key", "Return"]).status();
            return;
        }
    }
}

pub fn asks_password(screen: &str) -> bool {
    let asks = ["enter your password", "saisissez votre mot de passe", "entrez votre mot de passe", "entrez le mot de passe", "password"].iter().any(|w| screen.contains(w));
    let other = ["captcha", "characters you see", "caractères", "forgot email", "adresse e-mail oubliée", "email or phone", "adresse e-mail ou numéro"].iter().any(|w| screen.contains(w));
    asks && !other
}

fn wait_for_user(seconds: u64) -> Result<Value, String> {
    let end = Instant::now() + Duration::from_secs(seconds);
    while signing_in() {
        if Instant::now() > end {
            return Err("La fenêtre de connexion est restée ouverte. Connecte-toi, ferme-la, puis redemande-moi.".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(json!({ "output": "Fenêtre de connexion fermée.", "closed": true }))
}

/// Closes the window the way a person would, so the browser saves the session first.
fn end_sign_in() {
    let mut window = SIGN_IN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(child) = window.as_mut() {
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let end = Instant::now() + Duration::from_secs(8);
        while Instant::now() < end && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    window.take();
}

pub fn execute(web: Web, instance: &str) -> Result<Value, String> {
    if matches!(web, Web::Close) {
        close();
        return Ok(json!({ "output": "Navigateur fermé." }));
    }
    if let Web::SignIn { url, email, password, wait } = &web {
        return sign_in(url, email, password, *wait);
    }
    if let Web::SignInWait { close } = web {
        if close {
            end_sign_in();
            return Ok(json!({ "output": "Fenêtre de connexion fermée.", "closed": true }));
        }
        // A short wait: the server asks again if needed.
        return wait_for_user(100).or_else(|_| Ok(json!({ "output": "La fenêtre de connexion est encore ouverte.", "closed": false })));
    }
    if signing_in() {
        return Err("La fenêtre de connexion est ouverte : ferme-la pour que je continue.".into());
    }
    let mut guard = lock();
    // The user may have closed the window.
    if guard.as_mut().is_some_and(|c| !c.alive()) {
        guard.take();
    }
    if guard.is_none() {
        if !matches!(web, Web::Open(_) | Web::RecordStart(_)) {
            return Err("Le navigateur est fermé : ouvre d'abord une page.".into());
        }
        *guard = Some(Chrome::launch()?);
    }
    let chrome = guard.as_mut().unwrap();
    let result = chrome.act(web, instance);
    if result.is_err() && !chrome.alive() {
        guard.take();
    }
    result
}

struct Chrome {
    child: std::process::Child,
    input: std::fs::File,
    messages: Receiver<Value>,
    last_id: u64,
    /// The tab we drive, and our connection to it.
    tab: String,
    session: String,
    /// A tab the page has just opened: we follow it.
    opened: Option<String>,
    /// What the Pok saw last.
    elements: Vec<Element>,
    url: String,
    /// While the user shows a task: what the page script injected, and what it has noted so far.
    recording: Option<String>,
    recorded: Vec<Value>,
}

impl Drop for Chrome {
    fn drop(&mut self) {
        // Ask nicely first, so the profile is saved.
        let _ = self.send(json!({ "id": 0, "method": "Browser.close" }));
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end && self.alive() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Chrome {
    fn launch() -> Result<Chrome, String> {
        use std::io::{BufRead, BufReader};
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;

        // Two pipes: the browser reads our requests on 3 and answers on 4.
        let pipe = || -> Result<(OwnedFd, OwnedFd), String> {
            let mut ends = [0i32; 2];
            if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
                return Err("Impossible de préparer le navigateur.".into());
            }
            // Moved out of the way of 3 and 4, and not inherited by other programs.
            let moved = ends.map(|fd| unsafe {
                let new = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10);
                libc::close(fd);
                new
            });
            Ok(unsafe { (OwnedFd::from_raw_fd(moved[0]), OwnedFd::from_raw_fd(moved[1])) })
        };
        let (their_input, our_output) = pipe()?;
        let (our_input, their_output) = pipe()?;
        let (read, write) = (their_input.as_raw_fd(), their_output.as_raw_fd());

        let mut command = browser()?;
        command
            .args(["--remote-debugging-pipe", "--disable-features=Translate"])
            .args(std::env::var("BURROW_BROWSER_ARGS").unwrap_or_default().split_whitespace())
            .arg("about:blank");
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(read, 3) < 0 || libc::dup2(write, 4) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| format!("Le navigateur ne démarre pas : {e}"))?;
        drop((their_input, their_output));

        let (send, messages) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(std::fs::File::from(our_input));
            let mut buffer = Vec::new();
            while reader.read_until(0, &mut buffer).is_ok_and(|n| n > 0) {
                if buffer.last() == Some(&0) {
                    buffer.pop();
                }
                if let Ok(message) = serde_json::from_slice(&buffer) {
                    if send.send(message).is_err() {
                        break;
                    }
                }
                buffer.clear();
            }
        });

        let mut chrome = Chrome {
            child,
            input: std::fs::File::from(our_output),
            messages,
            last_id: 0,
            tab: String::new(),
            session: String::new(),
            opened: None,
            elements: Vec::new(),
            url: String::new(),
            recording: None,
            recorded: Vec::new(),
        };
        chrome.call("Target.setDiscoverTargets", json!({ "discover": true }), false)?;
        // Only tabs opened from now on are worth following.
        chrome.opened = None;
        Ok(chrome)
    }

        fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        use std::io::Write;
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.input.write_all(&bytes).map_err(|_| "Le navigateur s'est fermé.".to_string())
    }

    /// One request to the browser, and its answer. `in_tab`: meant for the page, not the browser.
    fn call(&mut self, method: &str, params: Value, in_tab: bool) -> Result<Value, String> {
        self.last_id += 1;
        let id = self.last_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if in_tab {
            message["sessionId"] = self.session.clone().into();
        }
        self.send(message)?;
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let answer = self.messages.recv_timeout(left).map_err(|_| "Le navigateur ne répond pas.".to_string())?;
            if answer["method"] == "Target.targetCreated" {
                let info = &answer["params"]["targetInfo"];
                if info["type"] == "page" && info["openerId"].is_string() {
                    self.opened = info["targetId"].as_str().map(str::to_string);
                }
            }
            self.note(&answer);
            if answer["id"] != id {
                continue;
            }
            return match answer.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("Le navigateur a refusé.").to_string()),
                None => Ok(answer["result"].clone()),
            };
        }
    }

    /// A step the page script noted while the user shows a task.
    fn note(&mut self, answer: &Value) {
        if answer["method"] == "Runtime.bindingCalled" && answer["params"]["name"] == "pokkoRecord" && self.recorded.len() < 200 {
            if let Some(step) = answer["params"]["payload"].as_str().and_then(|p| serde_json::from_str::<Value>(p).ok()) {
                self.recorded.push(step);
            }
        }
    }

    /// Connects to the right tab: a new one the page opened, the current one, or any.
    fn attach(&mut self) -> Result<(), String> {
        let targets = self.call("Target.getTargets", json!({}), false)?;
        let pages: Vec<String> = targets["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page")
            .filter_map(|t| t["targetId"].as_str().map(str::to_string))
            .collect();
        let wanted = match self.opened.take().filter(|t| pages.contains(t)) {
            Some(new) => new,
            None if pages.contains(&self.tab) => return Ok(()),
            None => match pages.first() {
                Some(any) => any.clone(),
                None => self.call("Target.createTarget", json!({ "url": "about:blank" }), false)?["targetId"].as_str().unwrap_or("").to_string(),
            },
        };
        let attached = self.call("Target.attachToTarget", json!({ "targetId": wanted, "flatten": true }), false)?;
        self.session = attached["sessionId"].as_str().ok_or("Onglet inaccessible.")?.to_string();
        self.tab = wanted;
        let _ = self.call("Target.activateTarget", json!({ "targetId": self.tab }), false);
        Ok(())
    }

    fn evaluate(&mut self, expression: String) -> Result<Value, String> {
        let answer = self.call("Runtime.evaluate", json!({ "expression": expression, "returnByValue": true, "awaitPromise": true }), true)?;
        if answer.get("exceptionDetails").is_some() {
            return Err("La page n'a pas pu être lue.".into());
        }
        Ok(answer["result"]["value"].clone())
    }

    /// Waits for the page to be done loading.
    fn settle(&mut self) -> Result<(), String> {
        std::thread::sleep(Duration::from_millis(600));
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            self.attach()?;
            // While a page changes, questions can fail: just ask again.
            if self.evaluate("document.readyState".into()).is_ok_and(|v| v == "complete") || Instant::now() > end {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        std::thread::sleep(Duration::from_millis(300));
        self.attach()
    }

    /// The text of the page, its numbered elements, and a picture for the user.
    fn look(&mut self, find: &str, part: u64, quiet: bool) -> Result<Value, String> {
        // The server's own checks need every element; a model gets the first ones.
        let max = if quiet { 250 } else { 60 };
        let mut page = self.evaluate(format!("({PAGE})({}, {part}, {max})", json!(find)))?;
        self.elements = serde_json::from_value(page["all"].take()).map_err(|_| "La page n'a pas pu être lue.".to_string())?;
        self.url = page["url"].as_str().unwrap_or("").to_string();
        if let Some(object) = page.as_object_mut() {
            object.remove("all");
        }
        // What the address bar says, even when the page itself could not load.
        if let Ok(history) = self.call("Page.getNavigationHistory", json!({}), true) {
            let index = history["currentIndex"].as_u64().unwrap_or(0) as usize;
            page["address"] = history["entries"][index]["url"].clone();
        }
        if !quiet {
            if let Ok(shot) = self.call("Page.captureScreenshot", json!({ "format": "jpeg", "quality": 60 }), true) {
                page["image"] = shot["data"].clone();
            }
        }
        Ok(page)
    }

    /// Checks the element is still the one the Pok (and the user) saw, then runs `script` on it.
    fn on_element(&mut self, target: &Target, script: &str) -> Result<Value, String> {
        let name = self.elements.iter().find(|e| e.number == target.number).map(|e| e.name.clone()).ok_or("Élément introuvable : relis la page.")?;
        if let Some((page, element)) = &target.agreed {
            let current = self.evaluate("location.href".into())?;
            if current != page.as_str() || &name != element {
                return Err("La page a changé depuis la demande : relis-la.".into());
            }
        }
        let value = self.evaluate(format!(
            "(() => {{ const e = document.querySelector('[data-pokko=\"{}\"]'); if (!e) return null; document.getElementById('pokko-help')?.remove(); e.scrollIntoView({{ block: 'center', inline: 'center' }}); {script} }})()",
            target.number
        ))?;
        if value.is_null() {
            return Err("Élément introuvable : relis la page.".into());
        }
        Ok(value)
    }

    fn act(&mut self, web: Web, instance: &str) -> Result<Value, String> {
        self.attach()?;
        if matches!(web, Web::Click(_) | Web::Type { .. }) {
            let current = self.evaluate("location.href".into())?;
            if same_server(current.as_str().unwrap_or(""), instance) {
                return Err(OWN.into());
            }
        }
        let (mut find, mut part, mut quiet) = (String::new(), 1, false);
        match web {
            Web::Open(url) => {
                if same_server(&url, instance) {
                    return Err(OWN.into());
                }
                let answer = self.call("Page.navigate", json!({ "url": url }), true)?;
                if let Some(error) = answer["errorText"].as_str().filter(|e| !e.is_empty()) {
                    return Err(format!("La page n'a pas pu s'ouvrir ({error})."));
                }
                let _ = self.call("Page.bringToFront", json!({}), true);
                self.settle()?;
            }
            Web::Read { find: wanted, part: which, quiet: silent } => (find, part, quiet) = (wanted, which, silent),
            Web::Show => {
                self.call("Page.bringToFront", json!({}), true)?;
            }
            // Handled before getting here.
            Web::Close | Web::SignIn { .. } | Web::SignInWait { .. } => {}
            Web::RecordStart(url) => {
                if same_server(&url, instance) {
                    return Err(OWN.into());
                }
                self.recorded.clear();
                self.call("Page.enable", json!({}), true)?;
                self.call("Runtime.enable", json!({}), true)?;
                let _ = self.call("Runtime.addBinding", json!({ "name": "pokkoRecord" }), true);
                // Runs in every page opened in this tab from now on, and in the one that is open.
                let source = format!("({})()", RECORDER.replace("__PAGE__", PAGE));
                let added = self.call("Page.addScriptToEvaluateOnNewDocument", json!({ "source": source }), true)?;
                self.recording = added["identifier"].as_str().map(str::to_string);
                let answer = self.call("Page.navigate", json!({ "url": url }), true)?;
                if let Some(error) = answer["errorText"].as_str().filter(|e| !e.is_empty()) {
                    return Err(format!("La page n'a pas pu s'ouvrir ({error})."));
                }
                let _ = self.call("Page.bringToFront", json!({}), true);
                self.settle()?;
                self.recorded.push(json!({ "action": "open", "url": url }));
                return Ok(json!({ "output": "Enregistrement en cours." }));
            }
            Web::RecordStop => {
                // What the page sent while nobody was asking anything.
                while let Ok(message) = self.messages.try_recv() {
                    self.note(&message);
                }
                if let Some(identifier) = self.recording.take() {
                    let _ = self.call("Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": identifier }), true);
                    let _ = self.call("Runtime.removeBinding", json!({ "name": "pokkoRecord" }), true);
                    let _ = self.call("Runtime.disable", json!({}), true);
                    let _ = self.call("Page.disable", json!({}), true);
                }
                let _ = self.evaluate("(() => { window.__pokkoRecording = false; document.getElementById('pokko-rec')?.remove(); return true; })()".into());
                let steps = std::mem::take(&mut self.recorded);
                return Ok(json!({ "output": "Enregistrement terminé.", "steps": steps }));
            }
            Web::Say { step, title, text } => {
                self.evaluate(format!("({BUBBLE})({}, {}, {})", json!(step), json!(title), json!(text)))?;
                return Ok(json!({ "output": "Affiché." }));
            }
            Web::Click(target) => {
                // A real click, where the element is. Links stay in the same tab.
                let spot = self.on_element(&target, "if (e.tagName === 'A') e.target = '_self'; const b = e.getBoundingClientRect(); return [b.x + b.width / 2, b.y + b.height / 2];")?;
                let (x, y) = (spot[0].as_f64().unwrap_or(0.0), spot[1].as_f64().unwrap_or(0.0));
                self.call("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }), true)?;
                for kind in ["mousePressed", "mouseReleased"] {
                    self.call("Input.dispatchMouseEvent", json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }), true)?;
                }
                self.settle()?;
            }
            Web::Type { target, text, submit } => {
                // Select what is already there, so the new text replaces it. A list picks the matching choice.
                let script = format!(
                    "const text = {}; e.focus(); if (e.tagName === 'SELECT') {{ const o = [...e.options].find((o) => o.text.trim().toLowerCase() === text.trim().toLowerCase() || o.value === text); if (!o) return 'missing'; e.value = o.value; e.dispatchEvent(new Event('input', {{ bubbles: true }})); e.dispatchEvent(new Event('change', {{ bubbles: true }})); return 'chosen'; }} if (e.select) e.select(); else getSelection().selectAllChildren(e); return 'ready';",
                    json!(text)
                );
                match self.on_element(&target, &script)?.as_str() {
                    Some("missing") => return Err("Ce choix n'est pas dans la liste.".into()),
                    Some("ready") => {
                        self.call("Input.insertText", json!({ "text": text }), true)?;
                    }
                    _ => {}
                }
                if submit {
                    let enter = json!({ "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 });
                    let mut down = enter.clone();
                    down["type"] = "keyDown".into();
                    down["text"] = "\r".into();
                    let mut up = enter;
                    up["type"] = "keyUp".into();
                    self.call("Input.dispatchKeyEvent", down, true)?;
                    self.call("Input.dispatchKeyEvent", up, true)?;
                }
                self.settle()?;
            }
            Web::Upload { target, path } => {
                if self.on_element(&target, "return e.tagName === 'INPUT' && e.type === 'file' ? 'file' : 'other';")?.as_str() != Some("file") {
                    return Err("Cet élément n'est pas un champ de fichier : cherche celui qui dit « Parcourir », « Choisir un fichier » ou « Joindre ».".into());
                }
                let found = self.call("Runtime.evaluate", json!({ "expression": format!("document.querySelector('[data-pokko=\"{}\"]')", target.number) }), true)?;
                let object = found["result"]["objectId"].as_str().ok_or("Élément introuvable : relis la page.")?.to_string();
                self.call("DOM.setFileInputFiles", json!({ "files": [path], "objectId": object }), true)?;
                self.settle()?;
            }
            Web::Back => {
                let history = self.call("Page.getNavigationHistory", json!({}), true)?;
                let index = history["currentIndex"].as_u64().unwrap_or(0) as usize;
                if index == 0 {
                    return Err("Il n'y a pas de page précédente.".into());
                }
                self.call("Page.navigateToHistoryEntry", json!({ "entryId": history["entries"][index - 1]["id"] }), true)?;
                self.settle()?;
            }
        }
        self.look(&find, part, quiet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_open() {
        assert!(matches!(Web::parse("web_open", &json!({ "url": "wikipedia.org" })), Ok(Web::Open(u)) if u == "https://wikipedia.org"));
        for bad in ["file:///etc/passwd", "chrome://settings", ""] {
            assert!(Web::parse("web_open", &json!({ "url": bad })).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_web_addresses_are_recorded() {
        assert!(matches!(Web::parse("web_record_start", &json!({ "url": "https://example.com" })), Ok(Web::RecordStart(u)) if u == "https://example.com"));
        for bad in ["file:///etc/passwd", "wikipedia.org", ""] {
            assert!(Web::parse("web_record_start", &json!({ "url": bad })).is_err(), "{bad}");
        }
        assert!(matches!(Web::parse("web_record_stop", &json!({})), Ok(Web::RecordStop)));
    }

    #[test]
    fn open_pokko_is_recognised_however_it_is_written() {
        assert!(same_server("http://localhost:4040/chat", "http://127.0.0.1:4040"));
        assert!(same_server("https://pokko.example.com:443/a", "https://pokko.example.com"));
        assert!(!same_server("http://localhost:3000", "http://127.0.0.1:4040"));
        assert!(!same_server("https://example.com", "https://pokko.example.com"));
    }

    #[test]
    fn only_an_email_address_is_typed_in_the_sign_in_window() {
        let ok = Web::parse("web_signin", &json!({ "url": "https://accounts.google.com/", "email": "jo.doe+x@school.eu", "wait": false }));
        assert!(matches!(ok, Ok(Web::SignIn { email, wait: false, .. }) if email == "jo.doe+x@school.eu"));
        assert!(asks_password("welcome\njo@school.eu\nenter your password\nshow password"));
        assert!(!asks_password("sign in\nemail or phone\nforgot email?"));
        assert!(!asks_password("type the characters you see\npassword"));
        assert!(matches!(Web::parse("web_signin", &json!({ "url": "https://a.b/" })), Ok(Web::SignIn { wait: true, .. })));
        for bad in ["jo; rm -rf ~", "pas une adresse", "a@b"] {
            assert!(Web::parse("web_signin", &json!({ "url": "https://a.b/", "email": bad })).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_unknown_element_counts_as_sensitive() {
        assert!(Web::parse("web_click", &json!({ "ref": 999 })).unwrap().sensitive());
    }
}
