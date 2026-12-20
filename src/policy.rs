//! What a Pok may do in this burrow. This is the only place that decides it:
//! the server asks, the burrow answers. Same rules as Pokko Nest.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Look only: the Pok reads and proposes a plan.
    Plan,
    /// Reads freely, asks before changing anything.
    #[default]
    Ask,
    /// Works alone, asks before anything risky.
    Auto,
    /// Never asks.
    Bypass,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Ask,
    Deny(&'static str),
}

pub enum Action<'a> {
    Look,
    Read(&'a Path),
    Write(&'a Path),
    Run(&'a str),
    Open,
    /// Mouse and keyboard.
    Input,
    /// A click or typing in a web page: `true` when it commits to something.
    Page(bool),
}

const PLAN: &str = "Le terrier est en mode Plan : tu peux regarder, pas modifier. Propose ton plan à l'utilisateur.";

/// Folders and files that hold keys and passwords.
const SECRETS: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".kube", ".password-store", "keyrings", ".mozilla", "google-chrome", "chromium",
    ".netrc", ".npmrc", ".pypirc", ".pgpass", ".git-credentials", "pokko-burrow", "id_rsa", "id_ed25519", "id_ecdsa", "shadow",
    ".docker", "gh", "credentials.json", "credentials.toml", ".bash_history", ".zsh_history",
    // `/proc/*/environ`: the variables of running programs often hold tokens.
    "environ",
];

/// Files that run by themselves later: writing there is never harmless.
const STARTUP: &[&str] = &[
    ".bashrc", ".bash_profile", ".profile", ".zshrc", ".zshenv", ".zprofile", "config.fish", "autostart", "systemd", ".git", "cron.d",
];

fn touches(path: &Path, names: &[&str]) -> bool {
    path.components().any(|c| match c {
        Component::Normal(part) => {
            let part = part.to_string_lossy();
            names.iter().any(|n| part == *n) || part.starts_with(".env")
        }
        _ => false,
    })
}

/// In Auto mode, a command runs alone only if it is a simple, well-known one that changes nothing.
/// Anything else asks: guessing which commands are dangerous never works.
fn harmless(command: &str) -> bool {
    const SAFE: &[&str] = &[
        "ls", "pwd", "cat", "head", "tail", "wc", "grep", "rg", "which", "whoami", "date", "uptime", "df", "du", "free", "uname",
        "ps", "echo", "stat", "file", "tree", "id", "hostname", "lsblk", "nproc",
    ];
    // No way to chain, redirect or substitute another command, nor to write a name in disguise (`.s*h`, `.s"s"h`).
    if command.chars().any(|c| ";|&<>`$\n\r\\(){}*?[]\"'".contains(c)) {
        return false;
    }
    let mut words = command.split_whitespace();
    let Some(first) = words.next() else { return false };
    let rest: Vec<&str> = words.collect();
    // Arguments must not point at secrets.
    if rest.iter().any(|w| touches(Path::new(w), SECRETS)) {
        return false;
    }
    let options: Vec<&str> = rest.iter().copied().filter(|w| w.starts_with('-')).collect();
    // An option can carry a file name: `--file=.ssh/x`, `-f.netrc`.
    if options.iter().any(|o| !o.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || SECRETS.iter().any(|n| o.contains(n))) {
        return false;
    }
    match first {
        "git" => matches!(rest.first(), Some(&("status" | "log" | "diff" | "show" | "branch"))) && rest.len() == 1,
        // Only options known to stay on the given files: no `-r`, which would search the keys too, no `--pre`, which runs a program.
        "grep" | "rg" => options.iter().all(|o| !o.starts_with("--") && o[1..].chars().all(|c| c.is_ascii_digit() || "invclwxEFHhoABCmesqNS".contains(c))),
        // `-o` writes a file.
        "tree" => options.iter().all(|o| !o.contains('o')),
        // `-C` writes a file.
        "file" => options.iter().all(|o| !o.contains('C') && !o.starts_with("--c")),
        // `ps e` shows the variables of every program.
        "ps" => rest.iter().all(|w| !w.contains('E') && (w.starts_with('-') || !w.contains('e'))),
        _ => SAFE.contains(&first),
    }
}

pub fn judge(mode: Mode, action: &Action, home: &Path) -> Verdict {
    use Verdict::*;
    if mode == Mode::Bypass {
        return Allow;
    }
    match action {
        Action::Look => Allow,
        Action::Read(path) => {
            if touches(path, SECRETS) {
                Ask
            } else {
                Allow
            }
        }
        _ if mode == Mode::Plan => Deny(PLAN),
        _ if mode == Mode::Ask => Ask,
        // Auto from here.
        Action::Write(path) => {
            if path.starts_with(home) && !touches(path, SECRETS) && !touches(path, STARTUP) {
                Allow
            } else {
                Ask
            }
        }
        Action::Run(command) => {
            if harmless(command) {
                Allow
            } else {
                Ask
            }
        }
        Action::Open => Allow,
        // A click can do anything: there is no safe way to guess.
        Action::Input => Ask,
        // In a web page we can tell: sending, paying or signing in asks, the rest doesn't.
        Action::Page(sensitive) => {
            if *sensitive {
                Ask
            } else {
                Allow
            }
        }
    }
}

/// Turns what the Pok wrote into a real, absolute path (so that `..` and links cannot hide anything).
pub fn resolve(path: &str, home: &Path) -> PathBuf {
    let path = path.trim();
    let full = match path.strip_prefix("~") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => home.join(path), // an absolute path replaces `home`
    };
    let mut clean = PathBuf::new();
    for part in full.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other),
        }
        if let Ok(real) = clean.canonicalize() {
            clean = real;
        }
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(mode: Mode, action: Action) -> Verdict {
        judge(mode, &action, Path::new("/home/sam"))
    }

    #[test]
    fn plan_looks_but_never_changes() {
        assert_eq!(judged(Mode::Plan, Action::Read(Path::new("/home/sam/notes.txt"))), Verdict::Allow);
        assert!(matches!(judged(Mode::Plan, Action::Run("ls")), Verdict::Deny(_)));
        assert!(matches!(judged(Mode::Plan, Action::Write(Path::new("/home/sam/a"))), Verdict::Deny(_)));
    }

    #[test]
    fn ask_asks_before_changing() {
        assert_eq!(judged(Mode::Ask, Action::Run("ls")), Verdict::Ask);
        assert_eq!(judged(Mode::Ask, Action::Write(Path::new("/home/sam/a"))), Verdict::Ask);
        assert_eq!(judged(Mode::Ask, Action::Read(Path::new("/home/sam/.ssh/config"))), Verdict::Ask);
    }

    #[test]
    fn auto_only_runs_harmless_commands_alone() {
        for ok in ["ls -la", "cat notes.txt", "git status", "df -h", "grep -in todo notes.txt", "rg todo src", "ps aux", "ps -ef", "tree -L 2", "head -n 20 a.txt", "ls --all"] {
            assert_eq!(judged(Mode::Auto, Action::Run(ok)), Verdict::Allow, "{ok}");
        }
        for risky in [
            "rm -rf /", "ls; rm a", "cat a | sh", "echo x > ~/.bashrc", "cat ~/.ssh/id_rsa", "cat .env", "$(rm a)", "sudo ls",
            "git push", "git branch -D main", "find . -delete", "curl http://x",
            "cat .s*h/id_rsa", "cat .ss?/config", "cat .[s]sh/config", "cat .s\"s\"h/id_rsa", "cat .s's'h/id_rsa", "grep -r KEY .", "grep -inR KEY .",
            "grep --recursive KEY .", "grep --file=.ssh/id_rsa x", "grep -f.netrc x", "rg --hidden KEY", "rg -uu KEY", "rg --pre sh x", "date --file=.netrc",
            "wc --files0-from=.ssh/id_rsa", "tree -o .bashrc", "tree -ao x", "file -C -m x", "ps auxe", "cat /proc/self/environ", "cat /proc/1/environ", "cat .docker/config.json",
        ] {
            assert_eq!(judged(Mode::Auto, Action::Run(risky)), Verdict::Ask, "{risky}");
        }
    }

    #[test]
    fn auto_writes_in_home_but_not_in_sensitive_places() {
        assert_eq!(judged(Mode::Auto, Action::Write(Path::new("/home/sam/projet/a.txt"))), Verdict::Allow);
        for path in ["/etc/hosts", "/home/sam/.bashrc", "/home/sam/.ssh/authorized_keys", "/home/sam/.config/autostart/x.desktop", "/home/sam/p/.git/hooks/pre-commit"] {
            assert_eq!(judged(Mode::Auto, Action::Write(Path::new(path))), Verdict::Ask, "{path}");
        }
    }

    #[test]
    fn mouse_and_keyboard_follow_the_mode() {
        assert!(matches!(judged(Mode::Plan, Action::Input), Verdict::Deny(_)));
        assert_eq!(judged(Mode::Ask, Action::Input), Verdict::Ask);
        assert_eq!(judged(Mode::Auto, Action::Input), Verdict::Ask);
        assert_eq!(judged(Mode::Bypass, Action::Input), Verdict::Allow);
        // In a web page, only what commits to something asks.
        assert_eq!(judged(Mode::Auto, Action::Page(true)), Verdict::Ask);
        assert_eq!(judged(Mode::Auto, Action::Page(false)), Verdict::Allow);
        assert_eq!(judged(Mode::Ask, Action::Page(false)), Verdict::Ask);
        assert!(matches!(judged(Mode::Plan, Action::Page(false)), Verdict::Deny(_)));
        assert_eq!(judged(Mode::Bypass, Action::Page(true)), Verdict::Allow);
    }

    #[test]
    fn dots_cannot_escape_home() {
        assert_eq!(resolve("../../etc/hosts-x", Path::new("/home/sam")), PathBuf::from("/etc/hosts-x"));
        assert_eq!(resolve("~/a/../b", Path::new("/home/sam")), PathBuf::from("/home/sam/b"));
    }
}
