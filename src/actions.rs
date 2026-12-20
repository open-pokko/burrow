//! Doing things in the burrow, once the policy has said yes.

use crate::desktop::{self, Input};
use crate::policy::{resolve, Action};
use crate::mail::Mail;
use crate::screen::{Screen, APPS};
use crate::web::Web;
use base64::Engine;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 12_000;
const MAX_FILE: u64 = 2_000_000;
const TIMEOUT: Duration = Duration::from_secs(120);

/// A job sent by the server, already understood.
pub enum Job {
    Screen,
    List(PathBuf),
    Read(PathBuf),
    Write(PathBuf, String),
    Run(String),
    Open(String),
    Input(Input),
    Web(Web),
    Mail(Mail),
    /// The screen as text, a click on a word, the applications.
    Text(Screen),
    /// A file of the burrow, sent whole to Open-Pokko (into the Pok's files).
    FileGet(PathBuf),
    /// A file from Open-Pokko, written in the burrow.
    FilePut(PathBuf, Vec<u8>),
}

impl Job {
    pub fn parse(kind: &str, args: &Value, home: &Path) -> Result<Job, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string).filter(|s| !s.trim().is_empty());
        let need = |key: &str| text(key).ok_or_else(|| format!("Il manque « {key} »."));
        Ok(match kind {
            "screen" => Job::Screen,
            "list" => Job::List(resolve(&text("path").unwrap_or_else(|| "~".into()), home)),
            "read" => Job::Read(resolve(&need("path")?, home)),
            "write" => Job::Write(resolve(&need("path")?, home), args.get("content").and_then(Value::as_str).unwrap_or("").into()),
            "run" => Job::Run(need("command")?),
            "open" => {
                let target = need("target")?;
                // Only web addresses and existing files: never a program with arguments.
                if target.starts_with("http://") || target.starts_with("https://") {
                    Job::Open(target)
                } else {
                    let path = resolve(&target, home);
                    if !path.exists() {
                        return Err("Seuls une adresse web ou un fichier existant s'ouvrent.".into());
                    }
                    Job::Open(path.to_string_lossy().into())
                }
            }
            "click" | "type" | "key" | "scroll" | "drag" => Job::Input(Input::parse(kind, args)?),
            web if web.starts_with("web_") => Job::Web(Web::parse(web, args)?),
            mail if mail.starts_with("mail_") => Job::Mail(Mail::parse(mail, args)?),
            "file_get" => Job::FileGet(resolve(&need("path")?, home)),
            "file_put" => {
                let data = base64::engine::general_purpose::STANDARD.decode(args.get("base64").and_then(Value::as_str).unwrap_or("").as_bytes()).map_err(|_| "Fichier illisible.".to_string())?;
                Job::FilePut(resolve(&need("path")?, home), data)
            }
            "screen_read" | "click_text" | "app" => Job::Text(Screen::parse(kind, args)?),
            other => return Err(format!("Action inconnue : {other}.")),
        })
    }

    pub fn action(&self) -> Action<'_> {
        match self {
            Job::Screen => Action::Look,
            Job::List(p) | Job::Read(p) => Action::Read(p),
            Job::Write(p, _) => Action::Write(p),
            Job::Run(c) => Action::Run(c),
            // Opening a file can start a program: treat it like running something.
            Job::Open(t) if t.starts_with("http") => Action::Open,
            Job::Open(t) => Action::Run(t),
            Job::Input(_) => Action::Input,
            Job::Web(Web::Read { .. } | Web::Show | Web::Close | Web::SignIn { .. } | Web::SignInWait { .. } | Web::Say { .. } | Web::RecordStop) => Action::Look,
            Job::Web(Web::Open(_) | Web::Back | Web::RecordStart(_)) => Action::Open,
            Job::Web(web) => Action::Page(web.sensitive()),
            // Opens Thunderbird with the user's address: like opening a page.
            Job::Mail(Mail::Setup { .. }) => Action::Open,
            Job::Mail(Mail::Status) => Action::Look,
            // The user's own mail: reading it is like reading a file of theirs.
            Job::FileGet(p) => Action::Read(p),
            Job::FilePut(p, _) => Action::Write(p),
            Job::Text(Screen::Read) => Action::Look,
            Job::Text(Screen::ClickText { .. }) => Action::Input,
            Job::Text(Screen::App { action, name }) => match action.as_str() {
                "list" => Action::Look,
                "open" if !APPS.iter().any(|(n, _)| n == name) => Action::Run(name),
                "open" => Action::Open,
                _ => Action::Input,
            },
            Job::Mail(Mail::List { .. } | Mail::Read(_) | Mail::Attachment { .. }) => Action::Read(std::path::Path::new("~/.thunderbird")),
        }
    }

    /// One line for the logs. Typed text stays out of them: it can be a password.
    pub fn summary(&self) -> String {
        match self {
            Job::Screen => "screenshot".into(),
            Job::List(p) => format!("list {}", p.display()),
            Job::Read(p) => format!("read {}", p.display()),
            Job::Write(p, _) => format!("write {}", p.display()),
            Job::Run(c) => format!("$ {c}"),
            Job::Open(t) => format!("open {t}"),
            Job::Input(input) => input.summary(),
            Job::Web(web) => web.summary(),
            Job::Mail(mail) => mail.summary(),
            Job::Text(screen) => screen.summary(),
            Job::FileGet(p) => format!("envoyer {} à Open-Pokko", p.display()),
            Job::FilePut(p, _) => format!("recevoir {}", p.display()),
        }
    }

    pub fn execute(self, home: &Path, instance: &str) -> Result<Value, String> {
        match self {
            Job::Web(web) => crate::web::execute(web, instance),
            Job::Mail(mail) => mail.execute(),
            Job::Text(screen) => screen.execute(),
            Job::FileGet(path) => {
                let size = std::fs::metadata(&path).map_err(|_| format!("Fichier introuvable : {}", path.display()))?.len();
                if size > 25_000_000 {
                    return Err("Fichier trop gros (25 Mo au maximum).".into());
                }
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                Ok(json!({ "name": name, "size": size, "base64": base64::engine::general_purpose::STANDARD.encode(bytes) }))
            }
            Job::FilePut(path, data) => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, &data).map_err(|e| e.to_string())?;
                Ok(json!({ "output": format!("Fichier reçu : {}", path.display()), "path": path.to_string_lossy() }))
            }
            Job::Screen => desktop::screenshot(),
            Job::List(path) => list(&path),
            Job::Read(path) => read(&path),
            Job::Write(path, content) => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, &content).map_err(|e| e.to_string())?;
                Ok(json!({ "output": format!("{} écrit ({} octets).", path.display(), content.len()) }))
            }
            Job::Run(command) => run(&command, home),
            Job::Open(target) => {
                desktop::open(&target)?;
                Ok(json!({ "output": format!("Ouvert : {target}") }))
            }
            Job::Input(input) => {
                input.perform()?;
                Ok(json!({ "output": "Fait." }))
            }
        }
    }
}

fn clip(mut text: String) -> String {
    if text.len() > MAX_OUTPUT {
        let mut end = MAX_OUTPUT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n… (coupé)");
    }
    text
}

fn list(path: &Path) -> Result<Value, String> {
    let mut names: Vec<String> = std::fs::read_dir(path)
        .map_err(|e| format!("{} : {e}", path.display()))?
        .filter_map(Result::ok)
        .map(|e| {
            let dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            format!("{}{}", e.file_name().to_string_lossy(), if dir { "/" } else { "" })
        })
        .collect();
    names.sort();
    Ok(json!({ "output": clip(format!("{}\n{}", path.display(), names.join("\n"))) }))
}

fn read(path: &Path) -> Result<Value, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{} : {e}", path.display()))?;
    if !meta.is_file() {
        return Err("Ce n'est pas un fichier.".into());
    }
    if meta.len() > MAX_FILE {
        return Err("Fichier trop gros (2 Mo au maximum).".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.contains(&0) {
        return Err("Ce n'est pas un fichier texte.".into());
    }
    Ok(json!({ "output": clip(String::from_utf8_lossy(&bytes).into_owned()) }))
}

fn run(command: &str, home: &Path) -> Result<Value, String> {
    let mut shell = Command::new("bash");
    shell.args(["-c", command]);
    shell.current_dir(home).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    let mut child = shell.spawn().map_err(|e| e.to_string())?;

    // Read while it runs, so a chatty command cannot block on a full pipe.
    let collect = |mut stream: Box<dyn Read + Send>| {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut buffer = [0u8; 4096];
            while let Ok(n) = stream.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                if kept.len() < MAX_OUTPUT * 2 {
                    kept.extend_from_slice(&buffer[..n]);
                    let _ = send.send(buffer[..n].to_vec());
                }
            }
        });
        receive
    };
    let out = collect(Box::new(child.stdout.take().unwrap()));
    let err = collect(Box::new(child.stderr.take().unwrap()));

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if started.elapsed() > TIMEOUT {
            // Stop the whole group, not only the shell.
                    unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    // A program left in the background may keep the pipes open, and keep writing: don't wait for it.
    let drain = |receiver: std::sync::mpsc::Receiver<Vec<u8>>| {
        let mut all = Vec::new();
        let end = Instant::now() + Duration::from_secs(1);
        while let Ok(chunk) = receiver.recv_timeout(Duration::from_millis(200)) {
            all.extend(chunk);
            if Instant::now() > end {
                break;
            }
        }
        String::from_utf8_lossy(&all).into_owned()
    };
    let mut output = drain(out);
    let errors = drain(err);
    if !errors.is_empty() {
        output.push_str(&errors);
    }
    let code = match status {
        Some(s) => s.code().unwrap_or(-1),
        None => return Err(clip(format!("Arrêtée après {} s.\n{output}", TIMEOUT.as_secs()))),
    };
    Ok(json!({ "output": clip(output), "code": code }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chatty_program_left_running_does_not_hold_the_answer() {
        let started = Instant::now();
        let answer = run("(for i in $(seq 200); do echo tick; sleep 0.05; done) & echo started", Path::new("/tmp")).unwrap();
        assert!(answer["output"].as_str().unwrap().starts_with("started"), "{answer}");
        assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    }
}
