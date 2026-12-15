//! The screen as text, for models that don't see images: what is written where (Tesseract), the open
//! windows, a click on a word, and the applications by name.

use serde_json::{json, Value};
use std::process::{Command, Stdio};

#[derive(Debug, PartialEq)]
pub enum Screen {
    /// The text on the screen, line by line with its position, and the windows.
    Read,
    /// Clicks on a text seen on the screen. `nth`: which one, when it appears several times (1 = first).
    ClickText { text: String, nth: usize, double: bool },
    /// Opens, brings forward or closes an application, or lists the windows.
    App { action: String, name: String },
}

/// A line of text on the screen, with its box in pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub words: Vec<(String, i64, i64, i64, i64)>,
}

/// Programs the Poks open by a simple name.
pub const APPS: &[(&str, &str)] = &[
    ("thunderbird", "thunderbird"),
    ("mail", "thunderbird"),
    ("chromium", "chromium"),
    ("navigateur", "chromium"),
    ("browser", "chromium"),
    ("terminal", "xterm"),
    ("xterm", "xterm"),
];

impl Screen {
    pub fn parse(kind: &str, args: &Value) -> Result<Screen, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
        match kind {
            "screen_read" => Ok(Screen::Read),
            "click_text" => {
                let wanted = text("text");
                if wanted.is_empty() {
                    return Err("Il manque le texte sur lequel cliquer.".into());
                }
                let nth = args.get("nth").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).unwrap_or(1).max(1) as usize;
                Ok(Screen::ClickText { text: wanted.chars().take(100).collect(), nth, double: args["double"] == true })
            }
            "app" => {
                let action = text("action");
                let name = text("name").to_lowercase();
                if !["open", "focus", "close", "list"].contains(&action.as_str()) {
                    return Err("action : open, focus, close ou list.".into());
                }
                if action != "list" && (name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c))) {
                    return Err("Il faut le nom de l'application, ex. thunderbird.".into());
                }
                Ok(Screen::App { action, name })
            }
            other => Err(format!("Action inconnue : {other}.")),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Screen::Read => "Écran : lire le texte".into(),
            Screen::ClickText { text, .. } => format!("Écran : cliquer sur « {text} »"),
            Screen::App { action, name } => format!("Application : {action} {name}"),
        }
    }

    pub fn execute(self) -> Result<Value, String> {
        match self {
            Screen::Read => {
                let lines = read()?;
                Ok(json!({ "lines": shown(&lines), "windows": windows() }))
            }
            Screen::ClickText { text, nth, double } => {
                let lines = read()?;
                let spots = find(&lines, &text);
                let Some(&(x, y)) = spots.get(nth - 1) else {
                    let seen: Vec<String> = lines.iter().map(|l| l.text.clone()).take(60).collect();
                    return Err(if spots.is_empty() {
                        format!("« {text} » n'est pas à l'écran. Textes visibles : {}", seen.join(" | "))
                    } else {
                        format!("« {text} » n'apparaît que {} fois.", spots.len())
                    });
                };
                let (sx, sy) = (x.to_string(), y.to_string());
                let status = Command::new("xdotool").args(["mousemove", &sx, &sy, "click", "--repeat", if double { "2" } else { "1" }, "--delay", "90", "1"]).status().map_err(|e| e.to_string())?;
                if !status.success() {
                    return Err("Le clic a échoué.".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(1200));
                let after = read().map(|l| shown(&l)).unwrap_or_default();
                Ok(json!({ "output": format!("Cliqué sur « {text} » ({x}, {y})."), "others": spots.len() - 1, "lines": after, "windows": windows() }))
            }
            Screen::App { action, name } => app(&action, &name),
        }
    }
}

fn app(action: &str, name: &str) -> Result<Value, String> {
    let program = APPS.iter().find(|(n, _)| *n == name).map(|(_, p)| *p).unwrap_or(name);
    match action {
        "list" => Ok(json!({ "windows": windows() })),
        "open" => {
            // Thunderbird always on the Poks' mail profile.
            if program == "thunderbird" && crate::mail::is_configured() {
                crate::mail::open()?;
            } else {
                let found = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()));
                if !found {
                    return Err(format!("« {name} » n'est pas installé dans ce terrier. Installe-le avec computer_run (ex. sudo apt-get install), ou choisis : thunderbird, chromium, terminal."));
                }
                let mut child = Command::new(program).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
                std::thread::spawn(move || child.wait());
            }
            std::thread::sleep(std::time::Duration::from_secs(4));
            Ok(json!({ "output": format!("{name} est ouvert."), "windows": windows() }))
        }
        "focus" => {
            let id = window_of(program).ok_or(format!("Aucune fenêtre « {name} » ouverte. Ouvre-la avec action open."))?;
            Command::new("xdotool").args(["windowactivate", "--sync", &id]).status().map_err(|e| e.to_string())?;
            Ok(json!({ "output": format!("{name} est devant."), "windows": windows() }))
        }
        _ => {
            let id = window_of(program).ok_or(format!("Aucune fenêtre « {name} » ouverte."))?;
            // Closed like a person would: the program saves what it has to.
            Command::new("wmctrl").args(["-i", "-c", &id]).status().map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_secs(2));
            Ok(json!({ "output": format!("{name} est fermé."), "windows": windows() }))
        }
    }
}

/// The window of a program: by its class first (thunderbird, chromium), then by its title.
fn window_of(name: &str) -> Option<String> {
    for how in ["--class", "--name"] {
        let out = Command::new("xdotool").args(["search", "--onlyvisible", how, &format!("(?i){name}")]).output().ok()?;
        if let Some(id) = String::from_utf8_lossy(&out.stdout).lines().last() {
            return Some(id.to_string());
        }
    }
    None
}

/// The open windows, the one in front first.
pub fn windows() -> Vec<Value> {
    let active = Command::new("xdotool").arg("getactivewindow").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let ids = Command::new("xdotool").args(["search", "--onlyvisible", "--name", "."]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let mut list: Vec<Value> = ids
        .lines()
        .filter_map(|id| {
            let title = Command::new("xdotool").args(["getwindowname", id]).output().ok()?;
            let title = String::from_utf8_lossy(&title.stdout).trim().to_string();
            (!title.is_empty() && title != "tint2").then(|| json!({ "title": title, "front": id == active }))
        })
        .collect();
    list.sort_by_key(|w| w["front"] != true);
    list
}

/// Reads the screen: a picture, enlarged twice (Tesseract reads small screen text much better), then
/// words with their boxes, brought back to screen pixels.
pub fn read() -> Result<Vec<Line>, String> {
    let dir = std::env::temp_dir();
    let (shot, big) = (dir.join("burrow-screen.png"), dir.join("burrow-screen-2x.png"));
    let ok = Command::new("maim").arg(&shot).status().is_ok_and(|s| s.success())
        && Command::new("convert").arg(&shot).args(["-resize", "200%"]).arg(&big).status().is_ok_and(|s| s.success());
    if !ok {
        return Err("Capture impossible.".into());
    }
    let out = Command::new("tesseract")
        .args([big.to_string_lossy().as_ref(), "-", "-l", "fra+eng", "--psm", "11", "-c", "tessedit_create_tsv=1"])
        .output()
        .map_err(|e| format!("Lecture de l'écran impossible : {e}"))?;
    let mut found = lines(&String::from_utf8_lossy(&out.stdout));
    for line in &mut found {
        for word in &mut line.words {
            (word.1, word.2, word.3, word.4) = (word.1 / 2, word.2 / 2, word.3 / 2, word.4 / 2);
        }
    }
    Ok(found)
}

/// Tesseract's table → lines of words, top to bottom.
pub fn lines(tsv: &str) -> Vec<Line> {
    let mut groups: Vec<((i64, i64, i64), Line)> = Vec::new();
    for row in tsv.lines().skip(1) {
        let cols: Vec<&str> = row.split('\t').collect();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let word = cols[11].trim();
        let conf: f64 = cols[10].parse().unwrap_or(-1.0);
        if word.is_empty() || conf < 30.0 {
            continue;
        }
        let n = |i: usize| cols[i].parse::<i64>().unwrap_or(0);
        let key = (n(2), n(3), n(4));
        let entry = (word.to_string(), n(6), n(7), n(8), n(9));
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, line)) => line.words.push(entry),
            None => groups.push((key, Line { text: String::new(), words: vec![entry] })),
        }
    }
    let mut out: Vec<Line> = groups
        .into_iter()
        .map(|(_, mut l)| {
            l.text = l.words.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
            l
        })
        .collect();
    out.sort_by_key(|l| (l.words[0].2 / 10, l.words[0].1));
    out
}

fn shown(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .take(150)
        .map(|l| {
            let (x, y) = center(&l.words);
            format!("« {} » ({x}, {y})", l.text)
        })
        .collect()
}

fn center(words: &[(String, i64, i64, i64, i64)]) -> (i64, i64) {
    let left = words.iter().map(|w| w.1).min().unwrap_or(0);
    let top = words.iter().map(|w| w.2).min().unwrap_or(0);
    let right = words.iter().map(|w| w.1 + w.3).max().unwrap_or(0);
    let bottom = words.iter().map(|w| w.2 + w.4).max().unwrap_or(0);
    ((left + right) / 2, (top + bottom) / 2)
}

fn simple(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect()
}

/// Where a text is on the screen: the exact words first, then lines that contain it.
pub fn find(lines: &[Line], wanted: &str) -> Vec<(i64, i64)> {
    let target: Vec<String> = simple(wanted).split_whitespace().map(str::to_string).collect();
    if target.is_empty() {
        return Vec::new();
    }
    let mut exact = Vec::new();
    let mut partial = Vec::new();
    for line in lines {
        let words: Vec<String> = line.words.iter().map(|w| simple(&w.0)).collect();
        for start in 0..words.len() {
            if start + target.len() > words.len() {
                break;
            }
            let span = &words[start..start + target.len()];
            if span.iter().zip(&target).all(|(a, b)| a == b) {
                exact.push(center(&line.words[start..start + target.len()]));
            } else if span.iter().zip(&target).all(|(a, b)| a.contains(b.as_str())) {
                partial.push(center(&line.words[start..start + target.len()]));
            }
        }
    }
    if exact.is_empty() {
        partial
    } else {
        exact
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext
5\t1\t1\t1\t1\t1\t100\t50\t60\t20\t95\tSign
5\t1\t1\t1\t1\t2\t170\t50\t30\t20\t95\tin
5\t1\t2\t1\t1\t1\t700\t470\t50\t20\t91\tNext
5\t1\t3\t1\t1\t1\t600\t470\t50\t20\t90\tBack
5\t1\t4\t1\t1\t1\t10\t10\t50\t20\t12\tnoise";

    #[test]
    fn the_screen_is_read_as_lines_and_a_text_is_found() {
        let lines = lines(TSV);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!(lines[0].text, "Sign in");
        assert_eq!(find(&lines, "next"), vec![(725, 480)]);
        assert_eq!(find(&lines, "Sign in"), vec![(150, 60)]);
        assert!(find(&lines, "Cancel").is_empty());
    }

    #[test]
    fn only_known_actions_and_plain_names() {
        assert!(Screen::parse("app", &json!({ "action": "open", "name": "Thunderbird" })).is_ok());
        assert!(Screen::parse("app", &json!({ "action": "open", "name": "rm -rf /;" })).is_err());
        assert!(Screen::parse("app", &json!({ "action": "delete", "name": "x" })).is_err());
        assert!(Screen::parse("click_text", &json!({})).is_err());
        assert!(APPS.contains(&("mail", "thunderbird")));
    }
}
