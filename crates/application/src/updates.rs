//! New versions of the program, from its releases on GitHub.
//!
//! Nothing is replaced before the whole package arrived with the size and the
//! SHA-256 that GitHub states, and the program inside it started once on this
//! computer. If replacing fails, the version in use stays.

use crate::error::HubError;
use crate::hub::Hub;
use futures_util::StreamExt as _;
use photos_client::ApiError;
use reqwest::redirect::Policy;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt as _;

/// Given to a program that was just updated: the former one may still be
/// closing.
pub const UPDATED: &str = "--updated";
/// Makes the program end at once, which shows that it can start.
pub const TRIAL: &str = "--version";

const NAME: &str = "GPhotosUnlimitedDesktop";
/// Far above any package; stops a runaway download.
const LARGEST: u64 = 1 << 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub page: String,
    /// `None` when this copy cannot replace itself: the page is all there is.
    pub package: Option<Package>,
}

/// The file of a release that fits this copy of the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub size: u64,
    url: String,
    sha256: String,
    place: Place,
}

/// How this copy of the program was installed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// By the Windows installer, which also updates it.
    Installer,
    /// Unpacked into a folder that has nothing else but the user's data.
    Folder(PathBuf),
    /// Only the program, among those of others.
    Program(PathBuf),
    /// A macOS application.
    Bundle(PathBuf),
}

impl Place {
    /// `None` for a copy that was built here or that cannot be written to.
    fn of(program: &Path) -> Option<Self> {
        let folder = program.parent()?;
        let has = |name: &str| folder.join(name).exists();
        if cfg!(windows) {
            if has("unins000.exe") {
                return Some(Self::Installer);
            }
            return (has("portable") && has("LICENSE")).then(|| Self::Folder(program.to_owned()));
        }
        if cfg!(target_os = "macos") {
            let bundle = folder.parent()?.parent()?;
            // macOS runs an application that was not moved yet from a copy
            // that cannot be changed.
            let moved = !bundle.components().any(|part| part.as_os_str() == "AppTranslocation");
            return (bundle.extension()? == "app" && moved).then(|| Self::Bundle(bundle.to_owned()));
        }
        if folder.ends_with(".local/bin") {
            return Some(Self::Program(program.to_owned()));
        }
        (has("install.sh") && has("LICENSE")).then(|| Self::Folder(program.to_owned()))
    }

    /// The end of the name of its package.
    fn package(&self) -> String {
        let arch = std::env::consts::ARCH;
        match self {
            Self::Installer => "windows-x64-setup.exe".into(),
            Self::Folder(_) if cfg!(windows) => "windows-x64-portable.zip".into(),
            Self::Folder(_) | Self::Program(_) => format!("linux-{arch}.tar.gz"),
            Self::Bundle(_) => format!("macos-{}.zip", if arch == "aarch64" { "arm64" } else { arch }),
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    /// "sha256:" and the hash, as GitHub calculated it.
    digest: Option<String>,
    browser_download_url: String,
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|part| part.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// Where releases come from. Only tests use another one.
struct Source {
    latest: String,
    repository: String,
    /// Only HTTPS and the hosts of GitHub.
    strict: bool,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            latest: "https://api.github.com/repos/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop/releases/latest".into(),
            repository: "https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop".into(),
            strict: true,
        }
    }
}

fn is_github(url: &url::Url) -> bool {
    let known = |host: &str| host == "github.com" || host == "api.github.com" || host.ends_with(".githubusercontent.com");
    url.scheme() == "https" && url.port_or_known_default() == Some(443) && url.host_str().is_some_and(known)
}

fn network(_: reqwest::Error) -> HubError {
    HubError::Api(ApiError::Network("update"))
}

impl Source {
    fn client(&self, proxy: Option<&str>) -> Result<reqwest::Client, HubError> {
        let strict = self.strict;
        let policy = Policy::custom(move |attempt| {
            let allowed = attempt.previous().len() < 5 && (!strict || is_github(attempt.url()));
            if allowed { attempt.follow() } else { attempt.stop() }
        });
        let mut builder = reqwest::Client::builder()
            .user_agent("desktop-update-check")
            .https_only(strict)
            .redirect(policy)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60));
        if let Some(proxy) = proxy.filter(|proxy| !proxy.trim().is_empty()) {
            builder = builder.proxy(reqwest::Proxy::all(proxy.trim()).map_err(|_| HubError::Api(ApiError::InvalidProxy))?);
        }
        builder.build().map_err(network)
    }

    async fn find(&self, current: &str, place: Option<Place>, proxy: Option<&str>) -> Result<Option<Update>, HubError> {
        let response = self.client(proxy)?.get(&self.latest).timeout(Duration::from_secs(30)).send().await.map_err(network)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let body = response.error_for_status().map_err(network)?.bytes().await.map_err(network)?;
        let release: Release = serde_json::from_slice(&body).map_err(|_| HubError::Refused("incompatible_answer"))?;
        let newer = numbers(&release.tag_name).zip(numbers(current)).is_some_and(|(latest, current)| latest > current);
        if !newer || !release.html_url.starts_with(&format!("{}/releases/", self.repository)) {
            return Ok(None);
        }
        let package = place.and_then(|place| self.package(&release, place));
        Ok(Some(Update { version: release.tag_name.trim_start_matches('v').to_owned(), page: release.html_url, package }))
    }

    /// The package for `place`, if the release has it with all that is needed
    /// to check it.
    fn package(&self, release: &Release, place: Place) -> Option<Package> {
        let name = format!("{NAME}-{}-{}", release.tag_name.trim_start_matches('v'), place.package());
        let asset = release.assets.iter().find(|asset| asset.name == name)?;
        let sha256 = asset.digest.as_ref()?.strip_prefix("sha256:")?.to_ascii_lowercase();
        let own = asset.browser_download_url == format!("{}/releases/download/{}/{name}", self.repository, release.tag_name);
        let complete = sha256.len() == 64 && (1..=LARGEST).contains(&asset.size);
        (own && complete).then(|| Package { size: asset.size, url: asset.browser_download_url.clone(), sha256, place })
    }

    /// Writes the package to `file`, which exists afterwards only if it is
    /// exactly the one that was announced.
    async fn download(&self, package: &Package, file: &Path, done: &AtomicU64, proxy: Option<&str>) -> Result<(), HubError> {
        let result = self.fetch(package, file, done, proxy).await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(file).await;
        }
        result
    }

    async fn fetch(&self, package: &Package, file: &Path, done: &AtomicU64, proxy: Option<&str>) -> Result<(), HubError> {
        let response = self.client(proxy)?.get(&package.url).send().await.map_err(network)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(HubError::Refused("update_unavailable"));
        }
        let mut output = tokio::fs::File::create(file).await?;
        let (mut body, mut hash, mut received) = (response.bytes_stream(), Sha256::new(), 0);
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(network)?;
            received += chunk.len() as u64;
            if received > package.size {
                return Err(HubError::Refused("update_damaged"));
            }
            hash.update(&chunk);
            output.write_all(&chunk).await?;
            done.store(received, Ordering::Relaxed);
        }
        output.sync_all().await?;
        if received != package.size || hex::encode(hash.finalize()) != package.sha256 {
            return Err(HubError::Refused("update_damaged"));
        }
        Ok(())
    }
}

/// Where the package and what is inside it wait.
fn workshop(data: &Path) -> PathBuf {
    data.join("update")
}

/// The former version, until the program that ran from it is gone.
fn former(current: &Path) -> PathBuf {
    let name = current.file_name().unwrap_or_default().to_string_lossy();
    current.with_file_name(format!(".{name}.old"))
}

fn remove(path: &Path) -> io::Result<()> {
    if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

/// Puts `new` in the place of `current`, or leaves `current` as it was. Both
/// must be on the same disk.
fn swap(new: &Path, current: &Path) -> io::Result<()> {
    let old = former(current);
    if old.exists() {
        remove(&old)?;
    }
    std::fs::rename(current, &old)?;
    if let Err(error) = std::fs::rename(new, current) {
        std::fs::rename(&old, current)?;
        return Err(error);
    }
    // Windows keeps the file of a running program; `tidy` removes it later.
    let _ = remove(&old);
    Ok(())
}

fn unpack(package: &Path, folder: &Path) -> Result<(), HubError> {
    std::fs::create_dir_all(folder)?;
    let mut command = if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/ditto");
        command.args(["-x", "-k"]).arg(package).arg(folder);
        command
    } else {
        // Part of Windows since 2018; it also reads ZIP files.
        let system = std::env::var_os("SystemRoot").map(|root| Path::new(&root).join(r"System32\tar.exe"));
        let mut command = Command::new(system.filter(|_| cfg!(windows)).unwrap_or_else(|| "tar".into()));
        command.arg("-xf").arg(package).arg("-C").arg(folder);
        command
    };
    let finished = quietly(&mut command).status()?;
    if finished.success() { Ok(()) } else { Err(HubError::Refused("update_damaged")) }
}

/// Without a console window flashing up on Windows.
fn quietly(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

/// Whether the new program starts on this computer at all.
fn try_out(program: &Path) -> Result<(), HubError> {
    let refused = || HubError::Refused("update_does_not_start");
    let mut child = quietly(Command::new(program).arg(TRIAL)).spawn().map_err(|_| refused())?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        if let Some(status) = child.try_wait()? {
            return if status.success() { Ok(()) } else { Err(refused()) };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(refused())
}

/// The only folder inside `folder`: archives have one with everything in it.
fn only_folder(folder: &Path) -> Result<PathBuf, HubError> {
    let folders: Vec<_> = std::fs::read_dir(folder)?.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    if let [one] = folders.as_slice() { Ok(one.clone()) } else { Err(HubError::Refused("update_damaged")) }
}

/// Replaces the program with the one inside `unpacked`.
fn replace_program(unpacked: &Path, program: &Path, papers: bool) -> Result<(), HubError> {
    let name = program.file_name().unwrap_or_default();
    let inside = only_folder(unpacked)?;
    let new = inside.join(if cfg!(windows) { format!("{NAME}.exe") } else { NAME.to_owned() });
    if !new.is_file() {
        return Err(HubError::Refused("update_damaged"));
    }
    try_out(&new)?;
    // Copied beside the old one first: the data may be on another disk.
    let beside = program.with_file_name(format!(".{}.new", name.to_string_lossy()));
    let swapped = std::fs::copy(&new, &beside).and_then(|_| swap(&beside, program));
    if swapped.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    swapped?;
    if papers {
        for paper in ["LICENSE", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.txt", "README.md"] {
            if let Err(error) = std::fs::copy(inside.join(paper), program.with_file_name(paper)) {
                tracing::warn!(%error, paper, "not updated");
            }
        }
    }
    Ok(())
}

/// Replaces a macOS application with the one inside `package`.
fn replace_bundle(package: &Path, bundle: &Path) -> Result<(), HubError> {
    // Unpacked beside it, so that both are on the same disk.
    let beside = bundle.with_file_name(format!(".{NAME}.new"));
    if beside.exists() {
        remove(&beside)?;
    }
    let replaced = unpack(package, &beside).and_then(|()| {
        let new = only_folder(&beside)?;
        try_out(&new.join("Contents/MacOS").join(NAME))?;
        Ok(swap(&new, bundle)?)
    });
    let _ = remove(&beside);
    replaced
}

/// Installs a checked package and starts the new version, which waits for
/// this one to end.
fn install(package: &Path, place: &Place) -> Result<(), HubError> {
    let unpacked = package.with_file_name("unpacked");
    match place {
        Place::Installer => {
            // It waits for this program to end, and starts it again.
            Command::new(package).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"]).spawn()?;
        }
        Place::Folder(program) | Place::Program(program) => {
            unpack(package, &unpacked)?;
            replace_program(&unpacked, program, matches!(place, Place::Folder(_)))?;
            Command::new(program).arg(UPDATED).spawn()?;
        }
        Place::Bundle(bundle) => {
            replace_bundle(package, bundle)?;
            Command::new("/usr/bin/open").arg("-n").arg(bundle).args(["--args", UPDATED]).spawn()?;
        }
    }
    Ok(())
}

/// Removes what an earlier update left. Called at the start, when no other
/// copy runs.
pub fn tidy(data: &Path) {
    let _ = std::fs::remove_dir_all(workshop(data));
    let Ok(program) = std::env::current_exe() else { return };
    if let Some(Place::Folder(current) | Place::Program(current) | Place::Bundle(current)) = Place::of(&program) {
        let old = former(&current);
        // Its last moments may go on for a little.
        std::thread::spawn(move || {
            for _ in 0..20 {
                if !old.exists() || remove(&old).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            tracing::warn!("the former version stays until the next start");
        });
    }
}

impl Hub {
    /// Asks GitHub for the latest release. Sends nothing about the user.
    pub async fn check_for_update(&self, current: &str) -> Result<Option<Update>, HubError> {
        let place = std::env::current_exe().ok().and_then(|program| Place::of(&program));
        Source::default().find(current, place, self.settings().proxy.as_deref()).await
    }

    /// Downloads, checks and installs `package`, then starts the new version.
    /// The caller must end the program after this. `done` counts bytes.
    pub async fn install_update(&self, package: Package, done: Arc<AtomicU64>) -> Result<(), HubError> {
        let folder = workshop(&self.paths().data);
        if folder.exists() {
            tokio::fs::remove_dir_all(&folder).await?;
        }
        tokio::fs::create_dir_all(&folder).await?;
        let file = folder.join(package.url.rsplit('/').next().unwrap_or("package"));
        Source::default().download(&package, &file, &done, self.settings().proxy.as_deref()).await?;
        let installed = tokio::task::spawn_blocking(move || install(&file, &package.place)).await;
        installed.unwrap_or(Err(HubError::Refused("internal")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn versions_compare_by_number() {
        assert!(numbers("v0.10.0") > numbers("0.9.9"));
        assert_eq!(numbers("nightly"), None);
        assert_eq!(numbers("1.2.3-beta"), None);
    }

    #[test]
    fn only_the_hosts_of_github_are_followed() {
        let ok = |text: &str| is_github(&url::Url::parse(text).unwrap());
        assert!(ok("https://github.com/x") && ok("https://release-assets.githubusercontent.com/x"));
        for bad in
            ["http://github.com/x", "https://github.com.example.com/", "https://evilgithubusercontent.com/", "https://github.com:8443/"]
        {
            assert!(!ok(bad), "{bad}");
        }
    }

    const BODY: &[u8] = b"a package";

    fn program() -> Place {
        Place::Folder("program".into())
    }

    fn hash() -> String {
        hex::encode(Sha256::digest(BODY))
    }

    /// A release 2.0.0 whose package has `digest` and is announced with `size`.
    async fn release(digest: Option<String>, size: usize) -> (MockServer, Source) {
        let server = MockServer::start().await;
        let source = Source { latest: format!("{}/latest", server.uri()), repository: format!("{}/own", server.uri()), strict: false };
        let name = format!("{NAME}-2.0.0-{}", program().package());
        let answer = serde_json::json!({
            "tag_name": "v2.0.0",
            "html_url": format!("{}/releases/tag/v2.0.0", source.repository),
            "assets": [{
                "name": name, "size": size, "digest": digest,
                "browser_download_url": format!("{}/releases/download/v2.0.0/{name}", source.repository),
            }],
        });
        Mock::given(method("GET")).and(path("/latest")).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
        Mock::given(method("GET"))
            .and(path(format!("/own/releases/download/v2.0.0/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(BODY))
            .mount(&server)
            .await;
        (server, source)
    }

    #[tokio::test]
    async fn a_newer_version_is_found_and_downloaded() {
        let (_server, source) = release(Some(format!("sha256:{}", hash())), BODY.len()).await;
        for current in ["2.0.0", "2.1.0"] {
            assert_eq!(source.find(current, Some(program()), None).await.unwrap(), None);
        }
        let update = source.find("1.9.9", Some(program()), None).await.unwrap().unwrap();
        assert_eq!(update.version, "2.0.0");
        let (folder, done) = (tempfile::tempdir().unwrap(), AtomicU64::new(0));
        let file = folder.path().join("package");
        source.download(&update.package.unwrap(), &file, &done, None).await.unwrap();
        assert_eq!(std::fs::read(file).unwrap(), BODY);
        assert_eq!(done.into_inner(), BODY.len() as u64);
    }

    #[tokio::test]
    async fn a_package_that_is_not_the_announced_one_is_thrown_away() {
        let other = hex::encode(Sha256::digest(b"another"));
        for (digest, size) in [(other, BODY.len()), (hash(), BODY.len() - 1), (hash(), BODY.len() + 1)] {
            let (_server, source) = release(Some(format!("sha256:{digest}")), size).await;
            let package = source.find("1.0.0", Some(program()), None).await.unwrap().unwrap().package.unwrap();
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("package");
            let error = source.download(&package, &file, &AtomicU64::new(0), None).await.unwrap_err();
            assert_eq!(error.code(), "update_damaged");
            assert!(!file.exists(), "nothing is left to install");
        }
    }

    #[tokio::test]
    async fn without_a_checksum_or_a_known_place_only_the_page_is_offered() {
        for digest in [None, Some("md5:00".to_owned()), Some("sha256:00".to_owned())] {
            let (_server, source) = release(digest, BODY.len()).await;
            assert_eq!(source.find("1.0.0", Some(program()), None).await.unwrap().unwrap().package, None);
        }
        let (_server, source) = release(Some(format!("sha256:{}", hash())), BODY.len()).await;
        assert_eq!(source.find("1.0.0", None, None).await.unwrap().unwrap().package, None);
    }

    #[tokio::test]
    async fn a_release_of_another_repository_is_ignored() {
        let (_server, source) = release(None, BODY.len()).await;
        let source = Source { repository: "https://github.com/someone/else".into(), ..source };
        assert_eq!(source.find("1.0.0", Some(program()), None).await.unwrap(), None);
    }

    #[test]
    fn a_copy_built_here_is_never_replaced() {
        assert_eq!(Place::of(&std::env::current_exe().unwrap()), None);
    }

    #[test]
    fn a_failed_swap_leaves_the_version_in_use() {
        let folder = tempfile::tempdir().unwrap();
        let current = folder.path().join("program");
        std::fs::write(&current, "old").unwrap();
        assert!(swap(&folder.path().join("missing"), &current).is_err());
        assert_eq!(std::fs::read(&current).unwrap(), b"old");
        let new = folder.path().join("new");
        std::fs::write(&new, "new").unwrap();
        swap(&new, &current).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
        // Windows can hold the old one for a moment; it is removed later.
        // Even a removed file stays listed until the last program lets go of it.
        let left = || std::fs::read_dir(folder.path()).unwrap().count();
        for _ in 0..500 {
            if left() == 1 {
                break;
            }
            let _ = remove(&former(&current));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(left(), 1, "nothing else is left");
    }

    #[test]
    fn a_program_that_does_not_start_is_not_installed() {
        let folder = tempfile::tempdir().unwrap();
        let (unpacked, program) = (folder.path().join("unpacked"), folder.path().join("program"));
        let inside = unpacked.join("package");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(&program, "old").unwrap();
        assert_eq!(replace_program(&unpacked, &program, true).unwrap_err().code(), "update_damaged", "nothing inside");
        std::fs::write(inside.join(if cfg!(windows) { format!("{NAME}.exe") } else { NAME.to_owned() }), "not a program").unwrap();
        assert_eq!(replace_program(&unpacked, &program, true).unwrap_err().code(), "update_does_not_start");
        assert_eq!(std::fs::read(&program).unwrap(), b"old");
    }

    /// The whole way of a real archive, with scripts in the place of programs.
    #[cfg(unix)]
    #[test]
    fn an_archive_replaces_the_program_and_nothing_of_the_user() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let script = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("#!/bin/sh\n# {text}\nexit 0\n")).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let (home, build) = (folder.path().join("home"), folder.path().join("build"));
        let package = folder.path().join("package");
        let current = if cfg!(target_os = "macos") {
            script(&build.join(format!("{NAME}.app/Contents/MacOS/{NAME}")), "new");
            script(&home.join(format!("{NAME}.app/Contents/MacOS/{NAME}")), "old");
            let packed = Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(build.join(format!("{NAME}.app")))
                .arg(&package)
                .status();
            assert!(packed.unwrap().success());
            replace_bundle(&package, &home.join(format!("{NAME}.app"))).unwrap();
            home.join(format!("{NAME}.app/Contents/MacOS/{NAME}"))
        } else {
            script(&build.join("package").join(NAME), "new");
            std::fs::write(build.join("package/LICENSE"), "new").unwrap();
            script(&home.join(NAME), "old");
            std::fs::create_dir(home.join("data")).unwrap();
            std::fs::write(home.join("data/library.db"), "mine").unwrap();
            assert!(Command::new("tar").arg("-czf").arg(&package).arg("-C").arg(&build).arg("package").status().unwrap().success());
            let unpacked = folder.path().join("unpacked");
            unpack(&package, &unpacked).unwrap();
            replace_program(&unpacked, &home.join(NAME), true).unwrap();
            assert_eq!(std::fs::read(home.join("data/library.db")).unwrap(), b"mine");
            assert_eq!(std::fs::read(home.join("LICENSE")).unwrap(), b"new");
            home.join(NAME)
        };
        assert!(std::fs::read_to_string(current).unwrap().contains("# new"));
        let hidden = std::fs::read_dir(&home).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with('.'));
        assert_eq!(hidden.count(), 0, "nothing is left behind");
    }
}
