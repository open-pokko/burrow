//! The link with the instance.

use crate::actions::Job;
use crate::policy::{judge, Mode, Verdict};
use crate::{desktop, home, web, Config};
use serde_json::{json, Value};
use base64::Engine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// A POST to the instance. Errors come back as readable sentences.
pub fn post(url: &str, path: &str, token: Option<&str>, body: Value, timeout: u64) -> Result<Value, (u16, String)> {
    let mut request = agent(timeout).post(&format!("{url}{path}"));
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.send_json(body).map_err(|e| (0, format!("Cannot reach the server ({e}).")))?;
    let status = response.status().as_u16();
    let json: Value = response.body_mut().with_config().limit(20_000_000).read_json().unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        Ok(json)
    } else {
        let message = json["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("The server answered {status}. Is it up to date?"));
        Err((status, message))
    }
}

/// An answer, sent again while Open-Pokko restarts: it waits for it more than two minutes. `waits`: the pauses between tries.
fn send_answer(url: &str, token: &str, body: Value, waits: &[u64]) {
    for wait in waits {
        std::thread::sleep(Duration::from_millis(*wait));
        match post(url, "/api/nest/result", Some(token), body.clone(), 60) {
            Err((status, _)) if status == 0 || status >= 500 => continue,
            _ => return,
        }
    }
}

fn handle(mode: Mode, job: &Value, instance: &str) -> Value {
    let home = home();
    let kind = job["kind"].as_str().unwrap_or("");
    // Typed or clicked by the owner on the web: it's their burrow.
    let from_user = job["from"] == "user";
    let parsed = match Job::parse(kind, &job["args"], &home) {
        Ok(parsed) => parsed,
        Err(error) => return json!({ "error": error }),
    };
    // The browser is for Poks: the owner uses the live desktop.
    if from_user && matches!(parsed, Job::Web(_)) {
        return json!({ "error": "Le navigateur est réservé aux Poks : utilise le bureau en direct." });
    }
    let verdict = judge(mode, &parsed.action(), &home);
    // The server only wants to know whether it has to ask first.
    if job["check"] == true {
        let mut answer = match verdict {
            Verdict::Allow => json!({ "verdict": "allow" }),
            Verdict::Ask => json!({ "verdict": "ask" }),
            Verdict::Deny(reason) => json!({ "verdict": "deny", "error": reason }),
        };
        // So the user sees what they are agreeing to.
        if let Job::Web(web) = &parsed {
            if let Some((page, element)) = web.subject() {
                answer["page"] = page.into();
                answer["element"] = element.into();
            }
        }
        return answer;
    }
    if !from_user {
        match verdict {
            Verdict::Deny(reason) => return json!({ "error": reason }),
            Verdict::Ask if job["approved"] != true => return json!({ "error": "Cette action demande l'accord de l'utilisateur." }),
            _ => {}
        }
    }
    // The live view asks for a picture every second: not worth a log line.
    if kind != "screen" && !(kind == "web_say" || kind == "web_read" && job["args"]["quiet"] == true) {
        println!("{} {}", if from_user { "you:" } else { "pok:" }, parsed.summary());
    }
    let acts_on_screen = matches!(parsed, Job::Input(_) | Job::Open(_) | Job::Text(crate::screen::Screen::ClickText { .. } | crate::screen::Screen::App { .. }));
    let opens = matches!(parsed, Job::Open(_));
    let mut result = parsed.execute(&home, instance).unwrap_or_else(|error| json!({ "error": error }));
    // A Pok needs to see what its action did.
    if acts_on_screen && !from_user && result["error"].is_null() {
        std::thread::sleep(Duration::from_millis(if opens { 3000 } else { 900 }));
        if let Ok(screen) = desktop::screenshot() {
            result["image"] = screen["image"].clone();
        }
    }
    result
}

/// The live desktop: while someone watches it on the web, send a picture whenever the screen changes
/// (and one every few seconds anyway, so the page knows we are alive). Stops when nobody watches.
static STREAMING: AtomicBool = AtomicBool::new(false);

fn stream(config: Config) {
    if STREAMING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let mut last = Vec::new();
        let mut sent = Instant::now() - Duration::from_secs(60);
        let started = Instant::now();
        loop {
            let tick = Instant::now();
            let Ok(out) = std::process::Command::new("maim").args(["--format=jpg", "--quality=6"]).output() else { break };
            if out.status.success() && (out.stdout != last || sent.elapsed() > Duration::from_secs(3)) {
                let image = base64::engine::general_purpose::STANDARD.encode(&out.stdout);
                match post(&config.url, "/api/nest/frame", Some(&config.token), json!({ "image": image }), 10) {
                    Ok(answer) if answer["watching"] == true => {}
                    // Nobody left, or an old server: stop (the next poll restarts us if needed).
                    _ => break,
                }
                last = out.stdout;
                sent = Instant::now();
            }
            // Safety net: a stream never runs more than an hour without a fresh request.
            if started.elapsed() > Duration::from_secs(3600) {
                break;
            }
            // About ten pictures a second at most.
            std::thread::sleep(Duration::from_millis(100).saturating_sub(tick.elapsed()));
        }
        STREAMING.store(false, Ordering::SeqCst);
    });
}

pub fn listen(config: Config, mode: Mode) {
    // New mail, sent to Open-Pokko as it arrives (once Thunderbird is set up).
    let (url, token) = (config.url.clone(), config.token.clone());
    std::thread::spawn(move || crate::mail::watch(url, token));
    let mut greeted = false;
    let mut last_error = String::new();
    loop {
        let state = json!({ "mode": mode, "remote": true, "paused": false, "web": web::find().is_some(), "hello": !greeted });
        match post(&config.url, "/api/nest/poll", Some(&config.token), state, 40) {
            Ok(answer) => {
                if !greeted {
                    println!("Connected.");
                }
                greeted = true;
                last_error.clear();
                if answer["stream"] == true {
                    stream(config.clone());
                }
                let job = answer["job"].clone();
                if job.is_object() {
                    let config = config.clone();
                    // Each job on its own thread: a long command doesn't block the next one.
                    std::thread::spawn(move || {
                        let result = handle(mode, &job, &config.url);
                        let body = json!({ "id": job["id"], "result": result });
                        send_answer(&config.url, &config.token, body, &[0, 2_000, 5_000, 10_000, 20_000, 30_000]);
                    });
                }
            }
            Err((status, message)) => {
                greeted = false;
                if message != last_error {
                    eprintln!("{}", if status == 401 { "This burrow was removed from Open-Pokko. Create it again." } else { &message });
                    last_error = message;
                }
                std::thread::sleep(Duration::from_secs(if status == 401 { 300 } else { 5 }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn an_answer_survives_a_restart_of_open_pokko() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let tries = std::thread::spawn(move || {
            let mut tries = 0;
            for status in ["503 Service Unavailable", "200 OK"] {
                let (mut client, _) = server.accept().unwrap();
                let mut request = [0u8; 4096];
                let _ = client.read(&mut request);
                let _ = write!(client, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
                tries += 1;
            }
            tries
        });
        send_answer(&url, "token", json!({ "id": "a", "result": {} }), &[0, 10, 10]);
        assert_eq!(tries.join().unwrap(), 2);
    }
}
