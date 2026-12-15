//! Pokko Burrow: a computer of their own for your Poks.
//!
//! The burrow calls the Open-Pokko instance (never the other way round, so no port is opened),
//! waits for something to do, does it, and sends the answer back.

mod actions;
mod desktop;
mod link;
mod mail;
mod policy;
mod screen;
mod web;

use policy::Mode;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    url: String,
    token: String,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/home/pok".into())
}

fn config_path() -> PathBuf {
    home().join(".config/pokko-burrow/config.json")
}

/// The mode is set where the burrow runs, never from the web. Inside a sandbox, the default is no limit.
fn mode() -> Mode {
    match std::env::var("BURROW_MODE").as_deref() {
        Ok("plan") => Mode::Plan,
        Ok("ask") => Mode::Ask,
        Ok("auto") => Mode::Auto,
        Ok("bypass") | Ok("") | Err(_) => Mode::Bypass,
        Ok(other) => {
            eprintln!("Unknown BURROW_MODE \"{other}\": asking before every action.");
            Mode::Ask
        }
    }
}

/// A password must not travel in clear over the internet.
fn check_address(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    if let Some(rest) = url.strip_prefix("http://") {
        let host = rest.split(['/', ':']).next().unwrap_or("");
        let local = host == "localhost"
            || host == "host.docker.internal"
            || host.ends_with(".local")
            || !host.contains('.') // another container
            || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback() || ip.is_private());
        if !local {
            return Err("Use https:// for this address: over http your password would travel in clear.".into());
        }
    } else if !url.starts_with("https://") {
        return Err("The address must start with http:// or https://".into());
    }
    Ok(url.into())
}

fn ask(question: &str, secret: bool) -> String {
    print!("{question}: ");
    let _ = std::io::stdout().flush();
    let echo = |on: bool| {
        let _ = std::process::Command::new("stty").arg(if on { "echo" } else { "-echo" }).status();
    };
    if secret {
        echo(false);
    }
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    if secret {
        echo(true);
        println!();
    }
    line.trim_end_matches(['\r', '\n']).to_string()
}

/// Signs in once and keeps a token that can only receive work.
fn pair(url: &str, name: &str) -> Result<(), String> {
    let url = check_address(url)?;
    let email = std::env::var("BURROW_EMAIL").unwrap_or_else(|_| ask("Open-Pokko email", false));
    let password = std::env::var("BURROW_PASSWORD").unwrap_or_else(|_| ask("Password", true));
    let body = serde_json::json!({ "email": email, "password": password, "name": name, "platform": "burrow" });
    let answer = link::post(&url, "/api/nest/pair", None, body, 20).map_err(|e| e.1)?;
    let token = answer["token"].as_str().ok_or("Unexpected answer. Is your Open-Pokko up to date?")?.to_string();
    let path = config_path();
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&Config { url, token }).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(|e| e.to_string())?;
    println!("Burrow \"{name}\" is connected.");
    Ok(())
}

/// A burrow that Open-Pokko made itself arrives with its address and token: written once, then kept.
fn adopt() -> Result<(), String> {
    let (Ok(url), Ok(token)) = (std::env::var("BURROW_URL"), std::env::var("BURROW_TOKEN")) else { return Ok(()) };
    let path = config_path();
    if path.exists() || token.len() != 64 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(());
    }
    let url = check_address(&url)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&Config { url, token }).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(|e| e.to_string())
}

fn run() -> Result<(), String> {
    adopt()?;
    let text = std::fs::read_to_string(config_path()).map_err(|_| "This burrow is not connected yet: run `pokko-burrow pair <url> <name>`.")?;
    let config: Config = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    println!("Pokko Burrow is listening to {} (mode: {:?}).", config.url, mode());
    link::listen(config, mode());
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["pair", url, name] => pair(url, name),
        ["run"] | [] => run(),
        _ => Err("Usage: pokko-burrow pair <url> <name> | pokko-burrow run".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_only_stays_on_the_local_network() {
        for ok in ["http://localhost:3000", "http://192.168.1.10:3000", "http://host.docker.internal:4040", "http://web:3000", "https://pok.example.com/"] {
            assert!(check_address(ok).is_ok(), "{ok}");
        }
        for bad in ["http://pok.example.com", "http://8.8.8.8", "pok.example.com"] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
    }
}
