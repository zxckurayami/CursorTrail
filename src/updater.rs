use eframe::egui;
use semver::Version;
use serde::Deserialize;
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{Networking::WinHttp::*, Security::Cryptography::*},
    core::{PCWSTR, w},
};

pub const RELEASES_URL: &str = "https://github.com/zxckurayami/CursorTrail/releases";
const REPOSITORY_PATH: &str = "/repos/zxckurayami/CursorTrail/releases/latest";
const DOWNLOAD_PREFIX: &str = "/zxckurayami/CursorTrail/releases/download/";
const MAX_RELEASE_JSON: usize = 1024 * 1024;
const MAX_INSTALLER: u64 = 64 * 1024 * 1024;
const READY: &str = "update-ready";
const CANCELLED: &str = "update-cancelled";

#[derive(Clone)]
pub struct Release {
    pub version: String,
    asset: String,
    path: String,
    size: u64,
    sha256: [u8; 32],
}

pub struct Downloaded {
    pub version: String,
    directory: PathBuf,
    installer: PathBuf,
    size: u64,
    sha256: [u8; 32],
    handed_off: bool,
}

impl Drop for Downloaded {
    fn drop(&mut self) {
        if !self.handed_off {
            let _ = fs::remove_file(&self.installer);
            let _ = fs::remove_file(self.directory.join(READY));
            let _ = fs::remove_file(self.directory.join(CANCELLED));
            let _ = fs::remove_dir(&self.directory);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Network,
    InvalidRelease,
    MissingInstaller,
    Integrity,
    Storage,
    Launch,
    UnsupportedExecutable,
}

impl Error {
    pub fn key(self) -> &'static str {
        match self {
            Self::Network => "update_error_network",
            Self::InvalidRelease => "update_error_release",
            Self::MissingInstaller => "update_error_installer",
            Self::Integrity => "update_error_integrity",
            Self::Storage => "update_error_storage",
            Self::Launch => "update_error_launch",
            Self::UnsupportedExecutable => "update_error_executable",
        }
    }
}

pub enum Event {
    Checked(Option<Release>),
    Progress {
        downloaded: u64,
        total: u64,
    },
    Downloaded(Downloaded),
    /// The installer has staged every file and is waiting for this process to exit.
    InstallerStarted,
    Failed(Error),
}

struct Worker {
    sender: Sender<Event>,
    ctx: egui::Context,
}

impl Worker {
    fn notify(&self, event: Event) -> bool {
        if self.sender.send(event).is_ok() {
            self.ctx.request_repaint();
            true
        } else {
            false
        }
    }
}

fn start(
    work: impl FnOnce(&Worker) -> Result<(), Error> + Send + 'static,
    ctx: egui::Context,
) -> Receiver<Event> {
    let (sender, receiver) = mpsc::channel();
    let worker = Worker {
        sender: sender.clone(),
        ctx: ctx.clone(),
    };
    if thread::Builder::new()
        .name("cursor-trail-updater".into())
        .spawn(move || {
            if let Err(error) = work(&worker) {
                worker.notify(Event::Failed(error));
            }
        })
        .is_err()
    {
        let _ = sender.send(Event::Failed(Error::Storage));
        ctx.request_repaint();
    }
    receiver
}

pub fn check(ctx: egui::Context) -> Receiver<Event> {
    start(
        |worker| {
            worker.notify(Event::Checked(check_release(env!("CARGO_PKG_VERSION"))?));
            Ok(())
        },
        ctx,
    )
}

pub fn download(release: Release, ctx: egui::Context) -> Receiver<Event> {
    start(
        move |worker| {
            supported_executable()?;
            let root = std::env::var_os("LOCALAPPDATA").ok_or(Error::Storage)?;
            let root = PathBuf::from(root).join("CursorTrail").join("updates");
            worker.notify(Event::Downloaded(download_release(release, worker, &root)?));
            Ok(())
        },
        ctx,
    )
}

pub fn launch(downloaded: Downloaded, language: String, ctx: egui::Context) -> Receiver<Event> {
    start(
        move |worker| launch_installer(downloaded, &language, worker),
        ctx,
    )
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    state: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

fn parse_release(json: &[u8], current: &str) -> Result<Option<Release>, Error> {
    let release: GithubRelease = serde_json::from_slice(json).map_err(|_| Error::InvalidRelease)?;
    let version = Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .ok_or(Error::InvalidRelease)?,
    )
    .map_err(|_| Error::InvalidRelease)?;
    let current = Version::parse(current).map_err(|_| Error::InvalidRelease)?;
    if release.draft || release.prerelease || !version.pre.is_empty() || !version.build.is_empty() {
        return Err(Error::InvalidRelease);
    }
    if version <= current {
        return Ok(None);
    }

    let expected_name = format!("CursorTrail-Installer-{version}-x64.exe");
    let mut assets = release
        .assets
        .iter()
        .filter(|asset| asset.name == expected_name);
    let asset = assets.next().ok_or(Error::MissingInstaller)?;
    let path = format!("{DOWNLOAD_PREFIX}v{version}/{expected_name}");
    if assets.next().is_some()
        || asset.state != "uploaded"
        || asset.size == 0
        || asset.size > MAX_INSTALLER
        || asset.browser_download_url != format!("https://github.com{path}")
    {
        return Err(Error::MissingInstaller);
    }
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(parse_digest)
        .ok_or(Error::Integrity)?;
    Ok(Some(Release {
        version: version.to_string(),
        asset: expected_name,
        path,
        size: asset.size,
        sha256,
    }))
}

fn parse_digest(value: &str) -> Option<[u8; 32]> {
    let hex = value.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut output = [0; 32];
    for (index, byte) in output.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(output)
}

fn check_release(current: &str) -> Result<Option<Release>, Error> {
    let response = HttpResponse::get(w!("api.github.com"), REPOSITORY_PATH, true)?;
    let mut data = Vec::new();
    response.stream(Duration::from_secs(30), |bytes| {
        if data.len() + bytes.len() > MAX_RELEASE_JSON {
            return Err(Error::InvalidRelease);
        }
        data.extend_from_slice(bytes);
        Ok(())
    })?;
    parse_release(&data, current)
}

fn supported_executable() -> Result<(), Error> {
    let exe = std::env::current_exe().map_err(|_| Error::UnsupportedExecutable)?;
    if exe
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("Cursor Trail.exe"))
    {
        Ok(())
    } else {
        Err(Error::UnsupportedExecutable)
    }
}

fn download_release(release: Release, worker: &Worker, root: &Path) -> Result<Downloaded, Error> {
    fs::create_dir_all(root).map_err(|_| Error::Storage)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Storage)?
        .as_nanos();
    let directory = root.join(format!("{}-{nonce}", std::process::id()));
    fs::create_dir(&directory).map_err(|_| Error::Storage)?;
    let downloaded = Downloaded {
        version: release.version,
        installer: directory.join(release.asset),
        directory,
        size: release.size,
        sha256: release.sha256,
        handed_off: false,
    };

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&downloaded.installer)
        .map_err(|_| Error::Storage)?;
    let mut hash = Sha256::new()?;
    let response = HttpResponse::get(w!("github.com"), &release.path, false)?;
    let mut bytes_written = 0u64;
    let mut last_progress = Instant::now();
    response.stream(Duration::from_secs(180), |bytes| {
        bytes_written += bytes.len() as u64;
        if bytes_written > release.size {
            return Err(Error::Integrity);
        }
        hash.update(bytes)?;
        file.write_all(bytes).map_err(|_| Error::Storage)?;
        if bytes_written == release.size || last_progress.elapsed() >= Duration::from_millis(100) {
            if !worker.notify(Event::Progress {
                downloaded: bytes_written,
                total: release.size,
            }) {
                return Err(Error::Network);
            }
            last_progress = Instant::now();
        }
        Ok(())
    })?;
    if bytes_written != release.size || hash.finish()? != release.sha256 {
        return Err(Error::Integrity);
    }
    file.sync_all().map_err(|_| Error::Storage)?;
    drop(file);
    Ok(downloaded)
}

fn launch_installer(
    mut downloaded: Downloaded,
    language: &str,
    worker: &Worker,
) -> Result<(), Error> {
    supported_executable()?;
    let language = match language {
        "ru" | "en" | "zh" | "ja" => language,
        _ => "en",
    };
    // Lock out writes and deletion while verifying the same path Windows will
    // execute. A cached file is never trusted solely because it was downloaded.
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&downloaded.installer)
        .map_err(|_| Error::Storage)?;
    verify_file(&mut file, downloaded.size, downloaded.sha256)?;
    let mut child = Command::new(&downloaded.installer)
        .arg("--update-current")
        .arg(std::process::id().to_string())
        .arg(language)
        .current_dir(&downloaded.directory)
        .spawn()
        .map_err(|_| Error::Launch)?;
    drop(file);

    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(_)) => return Err(Error::Launch),
            Err(_) => break,
        }
        if downloaded.directory.join(READY).is_file() {
            if worker.notify(Event::InstallerStarted) {
                downloaded.handed_off = true;
                return Ok(());
            }
            break;
        }
        if started.elapsed() >= Duration::from_secs(30) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    // Let the installer unwind its staging files without killing the process.
    let _ = File::create(downloaded.directory.join(CANCELLED));
    worker.notify(Event::Failed(Error::Launch));
    let _ = child.wait();
    Ok(())
}

fn verify_file(file: &mut File, size: u64, digest: [u8; 32]) -> Result<(), Error> {
    if file.metadata().map_err(|_| Error::Storage)?.len() != size {
        return Err(Error::Integrity);
    }
    let mut hash = Sha256::new()?;
    let mut buffer = [0u8; 65536];
    loop {
        let read = file.read(&mut buffer).map_err(|_| Error::Storage)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read])?;
    }
    if hash.finish()? != digest {
        return Err(Error::Integrity);
    }
    Ok(())
}

struct Sha256(BCRYPT_HASH_HANDLE);

impl Sha256 {
    fn new() -> Result<Self, Error> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, None, None, 0) }
            .ok()
            .map_err(|_| Error::Integrity)?;
        Ok(Self(hash))
    }

    fn update(&mut self, bytes: &[u8]) -> Result<(), Error> {
        unsafe { BCryptHashData(self.0, bytes, 0) }
            .ok()
            .map_err(|_| Error::Integrity)
    }

    fn finish(self) -> Result<[u8; 32], Error> {
        let mut digest = [0; 32];
        unsafe { BCryptFinishHash(self.0, &mut digest, 0) }
            .ok()
            .map_err(|_| Error::Integrity)?;
        Ok(digest)
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(handle: *mut c_void) -> Result<Self, Error> {
        if handle.is_null() {
            Err(Error::Network)
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

struct HttpResponse {
    // WinHTTP child handles must close before their parent handles.
    request: HttpHandle,
    _connection: HttpHandle,
    _session: HttpHandle,
}

impl HttpResponse {
    fn get(host: PCWSTR, path: &str, api: bool) -> Result<Self, Error> {
        let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let agent: Vec<u16> = concat!("CursorTrail/", env!("CARGO_PKG_VERSION"))
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let empty = PCWSTR::null();
        unsafe {
            let session = HttpHandle::new(WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                empty,
                empty,
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 5000, 10000, 10000, 15000).map_err(|_| Error::Network)?;
            let connection = HttpHandle::new(WinHttpConnect(session.0, host, 443, 0))?;
            let request = HttpHandle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                PCWSTR(path.as_ptr()),
                empty,
                empty,
                null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            // GitHub installer assets redirect to an HTTPS CDN. Reject
            // downgrades; release API responses need no redirects at all.
            let redirect = if api {
                WINHTTP_OPTION_REDIRECT_POLICY_NEVER
            } else {
                WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
            };
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&redirect.to_ne_bytes()),
            )
            .map_err(|_| Error::Network)?;
            let headers: Vec<u16> = if api {
                "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                    .encode_utf16()
                    .collect()
            } else {
                Vec::new()
            };
            WinHttpSendRequest(
                request.0,
                (!headers.is_empty()).then_some(headers.as_slice()),
                None,
                0,
                0,
                0,
            )
            .map_err(|_| Error::Network)?;
            WinHttpReceiveResponse(request.0, null_mut()).map_err(|_| Error::Network)?;
            let mut status = 0u32;
            let mut size = 4u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                empty,
                Some((&mut status as *mut u32).cast()),
                &mut size,
                null_mut(),
            )
            .map_err(|_| Error::Network)?;
            if status != 200 {
                return Err(Error::Network);
            }
            Ok(Self {
                request,
                _connection: connection,
                _session: session,
            })
        }
    }

    fn stream(
        &self,
        timeout: Duration,
        mut write: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let started = Instant::now();
        let mut buffer = [0u8; 65536];
        loop {
            if started.elapsed() >= timeout {
                return Err(Error::Network);
            }
            let mut read = 0;
            unsafe {
                WinHttpReadData(
                    self.request.0,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut read,
                )
            }
            .map_err(|_| Error::Network)?;
            if read == 0 {
                return Ok(());
            }
            write(&buffer[..read as usize])?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn metadata() -> Value {
        json!({
            "tag_name": "v2.10.0", "draft": false, "prerelease": false,
            "assets": [{
                "name": "CursorTrail-Installer-2.10.0-x64.exe", "state": "uploaded", "size": 123,
                "browser_download_url": "https://github.com/zxckurayami/CursorTrail/releases/download/v2.10.0/CursorTrail-Installer-2.10.0-x64.exe",
                "digest": format!("sha256:{}", "ab".repeat(32)),
            }]
        })
    }

    #[test]
    fn stable_versions_are_compared_numerically() {
        let release = metadata().to_string();
        assert_eq!(
            parse_release(release.as_bytes(), "2.2.0")
                .unwrap()
                .unwrap()
                .version,
            "2.10.0"
        );
        assert!(
            parse_release(release.as_bytes(), "2.10.0")
                .unwrap()
                .is_none()
        );
        assert!(
            parse_release(release.as_bytes(), "3.0.0")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn refuses_unverified_or_non_official_assets() {
        let mut release = metadata();
        release["assets"][0]["digest"] = Value::Null;
        assert!(matches!(
            parse_release(release.to_string().as_bytes(), "2.1.1"),
            Err(Error::Integrity)
        ));
        let mut release = metadata();
        release["assets"][0]["browser_download_url"] = json!("https://example.com/update.exe");
        assert!(matches!(
            parse_release(release.to_string().as_bytes(), "2.1.1"),
            Err(Error::MissingInstaller)
        ));
        release = metadata();
        release["prerelease"] = json!(true);
        assert!(matches!(
            parse_release(release.to_string().as_bytes(), "2.1.1"),
            Err(Error::InvalidRelease)
        ));
    }

    #[test]
    fn sha256_matches_the_standard_known_digest() {
        let mut hash = Sha256::new().unwrap();
        hash.update(b"a").unwrap();
        hash.update(b"bc").unwrap();
        assert_eq!(
            hash.finish().unwrap(),
            parse_digest("sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
                .unwrap()
        );
    }

    #[test]
    #[ignore = "requires HTTPS access to GitHub"]
    fn public_github_installer_download_passes_size_and_sha256_verification() {
        let release = check_release("2.0.0").unwrap().unwrap();
        let root = std::env::temp_dir().join(format!(
            "cursor-trail-update-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let (sender, _receiver) = mpsc::channel();
        let worker = Worker {
            sender,
            ctx: egui::Context::default(),
        };
        let result = download_release(release, &worker, &root);
        let downloaded = result.unwrap_or_else(|error| {
            let _ = fs::remove_dir(&root);
            panic!("GitHub installer could not be verified: {error:?}");
        });
        assert!(downloaded.installer.is_file());
        drop(downloaded);
        fs::remove_dir(root).unwrap();
    }
}
