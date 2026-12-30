//! Signing in with a browser of this computer, without copying anything by hand.
//!
//! A browser that is already installed opens Google's own page in a separate,
//! empty profile. The user signs in there. When the page leaves its one-time
//! `oauth_token`, it is read over the browser's debugging interface on this
//! computer, the browser closes, and the profile with its session is deleted.
//! Nothing is typed, clicked or read for the user besides that one cookie.

use crate::{Hub, HubError};
use domain::Profile;
use futures_util::{SinkExt as _, StreamExt as _};
use photos_protocol::endpoints::EMBEDDED_SETUP_URL;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "oauth_token";
/// The browser starts within this.
const START: Duration = Duration::from_secs(30);
/// Passwords and second factors take their time.
const PATIENCE: Duration = Duration::from_secs(15 * 60);

type Line = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The browsers that offer the interface, in the order they are tried.
#[cfg(windows)]
fn candidates() -> Vec<PathBuf> {
    let places: Vec<_> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).collect();
    let programs = [
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
        r"BraveSoftware\Brave-Browser\Application\brave.exe",
        r"Vivaldi\Application\vivaldi.exe",
        r"Chromium\Application\chrome.exe",
    ];
    programs.iter().flat_map(|program| places.iter().map(move |place| Path::new(place).join(program))).collect()
}

#[cfg(target_os = "macos")]
fn candidates() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
    let places: Vec<_> = std::iter::once(PathBuf::from("/Applications")).chain(home).collect();
    let programs = ["Google Chrome", "Microsoft Edge", "Brave Browser", "Vivaldi", "Chromium"];
    let program = |name: &str, place: &PathBuf| place.join(format!("{name}.app/Contents/MacOS/{name}"));
    programs.iter().flat_map(|name| places.iter().map(move |place| program(name, place))).collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn candidates() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let places: Vec<_> = std::env::split_paths(&path).collect();
    let programs = [
        "google-chrome",
        "google-chrome-stable",
        "microsoft-edge",
        "microsoft-edge-stable",
        "brave-browser",
        "vivaldi",
        "vivaldi-stable",
        "chromium",
        "chromium-browser",
    ];
    programs.iter().flat_map(|program| places.iter().map(move |place| place.join(program))).collect()
}

/// A running browser and the profile made for it. Both are gone after it.
struct Guest {
    /// It was asked to close and may still write its files.
    closing: bool,
    process: Child,
    profile: PathBuf,
}

impl Guest {
    fn open(program: &Path, profile: PathBuf, port: u16, page: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(&profile)?;
        let process = Command::new(program)
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .args(["--no-first-run", "--no-default-browser-check", "--disable-sync", "--new-window"])
            .arg(page)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match process {
            Ok(process) => Ok(Self { closing: false, process, profile }),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&profile);
                Err(error)
            }
        }
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        for _ in 0..20 {
            if !self.closing || !matches!(self.process.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
        remove(&self.profile);
    }
}

/// The profile holds a session of Google: it does not stay. A file can be in
/// use for a moment after its program ended.
fn remove(profile: &Path) {
    for _ in 0..30 {
        if !profile.exists() || std::fs::remove_dir_all(profile).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    tracing::warn!("the profile of the sign-in could not be deleted; it is tried again at the next start");
}

async fn call(line: &mut Line, id: u64, method: &str) -> Option<Value> {
    line.send(Message::text(json!({ "id": id, "method": method }).to_string())).await.ok()?;
    while let Some(Ok(message)) = line.next().await {
        let Message::Text(text) = message else { continue };
        let Ok(answer) = serde_json::from_str::<Value>(&text) else { continue };
        if answer["id"] == id {
            return Some(answer);
        }
    }
    None
}

/// The token among the cookies, if Google's page has already left it.
fn token_in(answer: &Value) -> Option<String> {
    let cookies = answer["result"]["cookies"].as_array()?;
    let ours = cookies.iter().find(|cookie| {
        let domain = cookie["domain"].as_str().unwrap_or_default().trim_start_matches('.');
        cookie["name"] == TOKEN && (domain == "google.com" || domain == "accounts.google.com")
    })?;
    ours["value"].as_str().filter(|value| !value.is_empty()).map(str::to_owned)
}

/// Asks until the page has left the token. `None` when the window was closed.
async fn wait_for_token(line: &mut Line, pause: Duration) -> Option<String> {
    for id in 1.. {
        if let Some(token) = token_in(&call(line, id, "Storage.getCookies").await?) {
            return Some(token);
        }
        tokio::time::sleep(pause).await;
    }
    None
}

/// Where the browser that listens on a port of this computer takes commands.
async fn reach(port: u16) -> Option<Line> {
    // Never through a proxy: this is the same computer.
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().ok()?;
    let answer = client.get(format!("http://127.0.0.1:{port}/json/version")).send().await.ok()?;
    let answer: Value = serde_json::from_str(&answer.text().await.ok()?).ok()?;
    let address = answer["webSocketDebuggerUrl"].as_str()?;
    if !address.starts_with(&format!("ws://127.0.0.1:{port}/")) {
        return None;
    }
    Some(tokio_tungstenite::connect_async(address).await.ok()?.0)
}

async fn token_from(program: &Path, profile: PathBuf, page: &str) -> Result<String, HubError> {
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
    let mut guest = Guest::open(program, profile, port, page)?;
    let reached = tokio::time::timeout(START, async {
        loop {
            if let Some(line) = reach(port).await {
                return line;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
    let answer = match reached.await {
        Err(_) => Err(HubError::Refused("browser_silent")),
        Ok(mut line) => {
            let token = tokio::time::timeout(PATIENCE, wait_for_token(&mut line, Duration::from_secs(1))).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), call(&mut line, 0, "Browser.close")).await;
            token.ok().flatten().ok_or(HubError::Refused("browser_closed"))
        }
    };
    // Waits for the browser and for its files.
    guest.closing = true;
    let _ = tokio::task::spawn_blocking(move || drop(guest)).await;
    answer
}

impl Hub {
    fn guest_profiles(&self) -> PathBuf {
        self.paths.data.join("sign-in")
    }

    /// Deletes what a sign-in that was cut off, by a power failure for
    /// example, left behind.
    pub(crate) fn forget_browser_sessions(&self) {
        let left = self.guest_profiles();
        if left.exists() {
            remove(&left);
        }
    }

    /// Whether this computer has a browser for [`Hub::sign_in_with_browser`].
    pub fn has_browser(&self) -> bool {
        candidates().iter().any(|program| program.is_file())
    }

    /// Opens Google's page in a browser and signs in with what it leaves.
    /// `None` when the user gave up in the program.
    pub async fn sign_in_with_browser(self: &Arc<Self>) -> Result<Option<Profile>, HubError> {
        let program = candidates().into_iter().find(|program| program.is_file()).ok_or(HubError::Refused("browser_missing"))?;
        let name = format!("{:016x}", rand::random::<u64>());
        let token = tokio::select! {
            token = token_from(&program, self.guest_profiles().join(name), EMBEDDED_SETUP_URL) => token?,
            () = self.give_up.notified() => return Ok(None),
        };
        self.sign_in(&token).await.map(Some)
    }

    /// Closes the browser of a sign-in that is not done.
    pub fn stop_browser_sign_in(&self) {
        self.give_up.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// A browser that has the token at the third question, or closes.
    async fn answers(closes: bool) -> Option<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("ws://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut line = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0).await.unwrap();
            for asked in 0.. {
                let Some(Ok(Message::Text(question))) = line.next().await else { return };
                let question: Value = serde_json::from_str(&question).unwrap();
                assert_eq!(question["method"], "Storage.getCookies");
                let mut cookies = vec![json!({ "name": TOKEN, "value": "stolen", "domain": "google.com.example.org" })];
                if asked == 2 {
                    if closes {
                        return;
                    }
                    cookies.push(json!({ "name": TOKEN, "value": "oauth2_4/made-up", "domain": "accounts.google.com" }));
                }
                line.send(Message::text(json!({ "method": "Some.event" }).to_string())).await.unwrap();
                line.send(Message::text(json!({ "id": question["id"], "result": { "cookies": cookies } }).to_string())).await.unwrap();
            }
        });
        let (mut line, _) = tokio_tungstenite::connect_async(address).await.unwrap();
        wait_for_token(&mut line, Duration::from_millis(1)).await
    }

    #[tokio::test]
    async fn the_token_is_waited_for_and_only_taken_from_google() {
        assert_eq!(answers(false).await.as_deref(), Some("oauth2_4/made-up"));
        assert_eq!(answers(true).await, None);
    }

    /// Needs a browser and shows its window:
    /// `cargo test -p application the_browser_of -- --ignored`
    #[tokio::test]
    #[ignore = "opens a real browser"]
    async fn the_browser_of_this_computer_answers_and_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let profile = folder.path().join("sign-in").join("one");
        let program = candidates().into_iter().find(|program| program.is_file()).unwrap();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let mut guest = Guest::open(&program, profile.clone(), port, EMBEDDED_SETUP_URL).unwrap();
        let mut line = None;
        for _ in 0..80 {
            line = reach(port).await;
            if line.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let mut line = line.expect("the browser answers");
        tokio::time::sleep(Duration::from_secs(6)).await;
        let answer = call(&mut line, 1, "Storage.getCookies").await.unwrap();
        assert!(answer["result"]["cookies"].is_array() && token_in(&answer).is_none());
        let pages = call(&mut line, 2, "Target.getTargets").await.unwrap();
        println!("{}", pages["result"]["targetInfos"]);
        call(&mut line, 3, "Browser.close").await;
        guest.closing = true;
        tokio::task::spawn_blocking(move || drop(guest)).await.unwrap();
        assert!(!profile.exists());
    }
}
