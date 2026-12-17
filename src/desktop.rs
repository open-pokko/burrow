//! The virtual desktop: look at it, move the mouse, type.

use base64::Engine;
use serde_json::{json, Value};
use std::process::{Command, Stdio};

pub const WIDTH: i64 = 1280;
pub const HEIGHT: i64 = 800;

pub fn screenshot() -> Result<Value, String> {
    let out = Command::new("maim")
        .args(["--format=jpg", "--quality=7"])
        .output()
        .map_err(|e| format!("Capture impossible : {e}"))?;
    if !out.status.success() {
        return Err(format!("Capture impossible : {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(json!({ "image": base64::engine::general_purpose::STANDARD.encode(out.stdout), "width": WIDTH, "height": HEIGHT }))
}

pub fn open(target: &str) -> Result<(), String> {
    let program = if target.starts_with("http") { "chromium" } else { "xdg-open" };
    let mut child = Command::new(program)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[derive(Debug, PartialEq)]
pub enum Input {
    Click { x: i64, y: i64, button: u8, double: bool },
    Type(String),
    Key(String),
    Scroll { x: i64, y: i64, up: bool, steps: i64 },
    /// Press at one point, release at another: select text, move a window.
    Drag { x: i64, y: i64, x2: i64, y2: i64 },
}

impl Input {
    pub fn parse(kind: &str, args: &Value) -> Result<Input, String> {
        let number = |key: &str| args[key].as_f64().map(|n| n.round() as i64);
        let point = || -> Result<(i64, i64), String> {
            match (number("x"), number("y")) {
                (Some(x), Some(y)) if (0..WIDTH).contains(&x) && (0..HEIGHT).contains(&y) => Ok((x, y)),
                _ => Err(format!("Il faut x et y dans l'écran ({WIDTH}×{HEIGHT}).")),
            }
        };
        Ok(match kind {
            "click" => {
                let (x, y) = point()?;
                let button = match args["button"].as_str() {
                    Some("right") => 3,
                    Some("middle") => 2,
                    _ => 1,
                };
                Input::Click { x, y, button, double: args["double"] == true }
            }
            "type" => {
                let text = args["text"].as_str().unwrap_or("");
                if text.is_empty() || text.len() > 4000 {
                    return Err("Texte vide ou trop long.".into());
                }
                Input::Type(text.into())
            }
            "key" => {
                // Names understood by xdotool, e.g. "Return", "ctrl+l".
                let keys = args["keys"].as_str().unwrap_or("").trim();
                if keys.is_empty() || keys.len() > 60 || !keys.chars().all(|c| c.is_ascii_alphanumeric() || "+_".contains(c)) {
                    return Err("Touche inconnue. Exemples : Return, Tab, Escape, ctrl+l.".into());
                }
                Input::Key(keys.into())
            }
            "drag" => {
                let (x, y) = point()?;
                match (number("x2"), number("y2")) {
                    (Some(x2), Some(y2)) if (0..WIDTH).contains(&x2) && (0..HEIGHT).contains(&y2) => Input::Drag { x, y, x2, y2 },
                    _ => return Err(format!("Il faut x2 et y2 dans l'écran ({WIDTH}×{HEIGHT}).")),
                }
            }
            "scroll" => {
                let (x, y) = point().unwrap_or((WIDTH / 2, HEIGHT / 2));
                Input::Scroll { x, y, up: args["direction"] == "up", steps: number("amount").unwrap_or(5).clamp(1, 30) }
            }
            other => return Err(format!("Action inconnue : {other}.")),
        })
    }

    pub fn summary(&self) -> String {
        match self {
            Input::Click { x, y, .. } => format!("click {x},{y}"),
            Input::Type(text) => format!("type {} characters", text.chars().count()),
            Input::Key(keys) => format!("key {keys}"),
            Input::Scroll { up, .. } => format!("scroll {}", if *up { "up" } else { "down" }),
            Input::Drag { x, y, x2, y2 } => format!("drag {x},{y} to {x2},{y2}"),
        }
    }

    pub fn perform(&self) -> Result<(), String> {
        let xdotool = |args: &[&str]| -> Result<(), String> {
            let status = Command::new("xdotool").args(args).status().map_err(|e| e.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err("L'action sur le bureau a échoué.".into())
            }
        };
        match self {
            Input::Click { x, y, button, double } => {
                let (x, y, button) = (x.to_string(), y.to_string(), button.to_string());
                let repeat = if *double { "2" } else { "1" };
                xdotool(&["mousemove", &x, &y, "click", "--repeat", repeat, "--delay", "90", &button])
            }
            Input::Type(text) => xdotool(&["type", "--delay", "12", "--", text]),
            Input::Key(keys) => xdotool(&["key", "--", keys]),
            Input::Scroll { x, y, up, steps } => {
                let (x, y, steps) = (x.to_string(), y.to_string(), steps.to_string());
                xdotool(&["mousemove", &x, &y, "click", "--repeat", &steps, "--delay", "30", if *up { "4" } else { "5" }])
            }
            Input::Drag { x, y, x2, y2 } => {
                let (x, y, x2, y2) = (x.to_string(), y.to_string(), x2.to_string(), y2.to_string());
                xdotool(&["mousemove", &x, &y, "mousedown", "1", "sleep", "0.08", "mousemove", &x2, &y2, "sleep", "0.08", "mouseup", "1"])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_stay_on_screen() {
        assert!(Input::parse("click", &json!({ "x": 10, "y": 20 })).is_ok());
        assert!(Input::parse("click", &json!({ "x": -1, "y": 20 })).is_err());
        assert!(Input::parse("drag", &json!({ "x": 10, "y": 20, "x2": 300, "y2": 200 })).is_ok());
        assert!(Input::parse("drag", &json!({ "x": 10, "y": 20, "x2": 9000, "y2": 200 })).is_err());
        assert!(Input::parse("click", &json!({ "x": 5000, "y": 20 })).is_err());
        assert!(Input::parse("click", &json!({})).is_err());
    }

    #[test]
    fn keys_are_only_key_names() {
        assert!(Input::parse("key", &json!({ "keys": "ctrl+shift+t" })).is_ok());
        for bad in ["", "a b", "--window", "Return;rm"] {
            assert!(Input::parse("key", &json!({ "keys": bad })).is_err(), "{bad}");
        }
    }

    #[test]
    fn typed_text_stays_out_of_logs() {
        assert!(!Input::Type("hunter2".into()).summary().contains("hunter2"));
    }
}
