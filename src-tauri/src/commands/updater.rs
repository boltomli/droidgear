//! Custom updater commands for portable Windows builds.

use std::str::FromStr;

#[cfg(any(target_os = "windows", test))]
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
#[cfg(any(target_os = "windows", test))]
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::AppHandle;
#[cfg(target_os = "windows")]
use tauri::Manager;

const PORTABLE_MANIFEST_URL: &str =
    "https://github.com/Sunshow/droidgear/releases/latest/download/latest-portable.json";
const PORTABLE_MANIFEST_SIGNATURE_URL: &str =
    "https://github.com/Sunshow/droidgear/releases/latest/download/latest-portable.json.sig";
const RELEASES_TAG_URL: &str = "https://github.com/Sunshow/droidgear/releases/tag/";
const RELEASES_REPOSITORY_PATH: &str = "/Sunshow/droidgear/";
/// Hosts an update document or artifact may come from. GitHub serves release
/// downloads itself and redirects to these asset hosts.
const UPDATE_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
/// A portable build is ~40 MB; the cap only has to stop a hostile response
/// from exhausting memory, so it is deliberately generous.
const MAX_PORTABLE_UPDATE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PORTABLE_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_UPDATE_REDIRECTS: usize = 3;
/// Attempts to create a file name that no other process holds.
const MAX_UPDATE_FILE_ATTEMPTS: u32 = 8;
#[cfg(any(target_os = "windows", test))]
const PORTABLE_WINDOWS_FILENAME: &str = "droidgear_windows_x64.exe";
#[cfg(target_os = "windows")]
const UPDATE_CHANNEL_MARKER_FILENAME: &str = "update-channel.json";
const UPDATER_USER_AGENT: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UpdateChannel {
    Managed,
    Portable,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PortableUpdateInfo {
    pub version: String,
    pub body: Option<String>,
    pub pub_date: Option<String>,
    pub url: String,
    pub signature: String,
    pub sha256: String,
    pub release_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortableUpdateManifest {
    version: String,
    #[serde(default, alias = "body")]
    notes: Option<String>,
    #[serde(default, alias = "pubDate")]
    pub_date: Option<String>,
    url: String,
    signature: String,
    sha256: String,
    #[serde(default, alias = "releaseUrl")]
    release_url: Option<String>,
}

#[cfg(target_os = "windows")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateChannelMarker {
    exe_path: String,
    channel: UpdateChannel,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Default)]
struct WindowsInstallDirs {
    program_files: Option<PathBuf>,
    program_files_x86: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
}

impl PortableUpdateManifest {
    fn into_update_info(self) -> PortableUpdateInfo {
        let version = normalize_version(&self.version);

        PortableUpdateInfo {
            version: version.clone(),
            body: normalize_optional_text(self.notes),
            pub_date: normalize_optional_text(self.pub_date),
            url: self.url,
            signature: self.signature,
            sha256: self.sha256,
            release_url: sanitize_release_url(self.release_url.as_deref(), &version),
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_update_channel(app: AppHandle) -> Result<UpdateChannel, String> {
    resolve_update_channel(&app)
}

#[tauri::command]
#[specta::specta]
pub async fn check_portable_update(app: AppHandle) -> Result<Option<PortableUpdateInfo>, String> {
    if resolve_update_channel(&app)? != UpdateChannel::Portable {
        return Ok(None);
    }

    let Some(manifest) = fetch_portable_manifest().await? else {
        return Ok(None);
    };

    if !is_newer_version(env!("CARGO_PKG_VERSION"), &manifest.version)? {
        return Ok(None);
    }

    Ok(Some(manifest.into_update_info()))
}

#[tauri::command]
#[specta::specta]
pub async fn install_portable_update(
    app: AppHandle,
    update: PortableUpdateInfo,
) -> Result<(), String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        let _ = update;
        Err("Portable updates are only supported on Windows".to_string())
    }

    #[cfg(target_os = "windows")]
    {
        if resolve_update_channel(&app)? != UpdateChannel::Portable {
            return Err("Portable update requested for a managed installation".to_string());
        }

        if !is_newer_version(env!("CARGO_PKG_VERSION"), &update.version)? {
            return Err("No newer portable update is available".to_string());
        }

        // The renderer's copy of the metadata is not trusted: re-read the signed
        // manifest and install what it names, so the version, URL and hashes the
        // user was shown cannot be swapped between the check and the install.
        let manifest = fetch_portable_manifest()
            .await?
            .ok_or_else(|| "The portable update manifest is no longer available".to_string())?;

        if normalize_version(&manifest.version) != normalize_version(&update.version) {
            return Err(
                "The available portable update changed; check for updates again".to_string(),
            );
        }

        if !is_newer_version(env!("CARGO_PKG_VERSION"), &manifest.version)? {
            return Err("No newer portable update is available".to_string());
        }

        let bytes = download_update_bytes(&manifest.url).await?;
        let (install_path, written) = write_exclusive_update_file(&update_scratch_dir(), &bytes)?;

        // Verify the bytes that are on disk now, not the bytes that were in
        // memory before the write: the file that gets replaced is the file that
        // was verified.
        if let Err(error) = verify_update_hash(&written, &manifest.sha256)
            .and_then(|()| verify_update_signature(&written, &manifest.signature))
        {
            let _ = std::fs::remove_file(&install_path);
            return Err(error);
        }

        if let Err(error) = self_replace::self_replace(&install_path) {
            let _ = std::fs::remove_file(&install_path);
            return Err(format!("Failed to replace executable: {error}"));
        }

        let _ = std::fs::remove_file(&install_path);

        app.restart();
    }
}

/// Whether this client refuses to install from a manifest that is not signed.
///
/// Whether a release publishes `latest-portable.json.sig` is the release
/// owner's decision, not this client's: an unsigned manifest is accepted, but
/// its fields then rest on the HTTPS host allow-list alone. A signature is
/// always verified when the release publishes one, so signing can be adopted
/// upstream without another client change.
const REQUIRE_SIGNED_PORTABLE_MANIFEST: bool = false;

/// The update documents are signed with the same key as the artifact, so the
/// version, the artifact URL and the hashes all come from a verified document
/// when the release publishes `latest-portable.json.sig`.
async fn fetch_portable_manifest() -> Result<Option<PortableUpdateManifest>, String> {
    let manifest_bytes = match fetch_update_document(
        PORTABLE_MANIFEST_URL,
        MAX_PORTABLE_MANIFEST_BYTES,
        StatusCode::NO_CONTENT,
    )
    .await?
    {
        Some(bytes) => bytes,
        None => return Ok(None),
    };

    let signature_bytes = fetch_update_document(
        PORTABLE_MANIFEST_SIGNATURE_URL,
        MAX_PORTABLE_MANIFEST_BYTES,
        StatusCode::NO_CONTENT,
    )
    .await?;

    let signature = signature_bytes
        .map(|bytes| {
            String::from_utf8(bytes)
                .map(|text| text.trim().to_string())
                .map_err(|e| format!("Portable update manifest signature is not valid UTF-8: {e}"))
        })
        .transpose()?;

    let signature = check_manifest_signature_policy(signature, REQUIRE_SIGNED_PORTABLE_MANIFEST)?;

    parse_manifest_with_optional_signature(&manifest_bytes, signature.as_deref()).map(Some)
}

/// Applies the signing policy: a signature is required only when the release
/// owner has turned that requirement on.
fn check_manifest_signature_policy(
    signature: Option<String>,
    required: bool,
) -> Result<Option<String>, String> {
    match signature {
        Some(signature) if !signature.is_empty() => Ok(Some(signature)),
        _ if required => Err(
            "The published portable update manifest is not signed; refusing to install".to_string(),
        ),
        _ => {
            log::warn!(
                "Portable update manifest is not signed; its integrity rests on the GitHub host allow-list"
            );
            Ok(None)
        }
    }
}

fn parse_manifest_with_optional_signature(
    manifest_bytes: &[u8],
    signature: Option<&str>,
) -> Result<PortableUpdateManifest, String> {
    if let Some(signature) = signature {
        verify_update_signature(manifest_bytes, signature)?;
    }

    parse_portable_manifest(manifest_bytes)
}

/// Parses and range-checks a manifest document (signature checked separately).
fn parse_portable_manifest(manifest_bytes: &[u8]) -> Result<PortableUpdateManifest, String> {
    let manifest: PortableUpdateManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|e| format!("Failed to parse portable update manifest: {e}"))?;

    validate_update_url(&manifest.url)?;
    validate_sha256(&manifest.sha256)?;

    if normalize_version(&manifest.version).is_empty() {
        return Err("Portable update manifest has no version".to_string());
    }

    Ok(manifest)
}

/// Fetches one document from an allow-listed host, capped in size.
///
/// `missing_status` is returned as `None` so a release without a manifest is not
/// an error.
async fn fetch_update_document(
    url: &str,
    max_bytes: u64,
    missing_status: StatusCode,
) -> Result<Option<Vec<u8>>, String> {
    let client = update_client()?;
    let url = validate_update_url(url)?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Failed to fetch update document: {e}"))?;

    match response.status() {
        status if status == missing_status || status == StatusCode::NOT_FOUND => Ok(None),
        status if status.is_success() => read_capped_body(response, max_bytes).await.map(Some),
        status => Err(format!(
            "Update document request failed with status {status}"
        )),
    }
}

/// A client that refuses a redirect to a host outside the allow-list, so a
/// hijacked or hostile response cannot move the download to another origin.
fn update_client() -> Result<Client, String> {
    Client::builder()
        .user_agent(UPDATER_USER_AGENT)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= MAX_UPDATE_REDIRECTS {
                return attempt.stop();
            }

            match validate_update_url(attempt.url().as_str()) {
                Ok(_) => attempt.follow(),
                Err(_) => attempt.stop(),
            }
        }))
        .build()
        .map_err(|e| format!("Failed to build update client: {e}"))
}

/// Reads a body into memory, refusing anything above `max_bytes`.
async fn read_capped_body(
    mut response: reqwest::Response,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    if let Some(length) = response.content_length() {
        if length > max_bytes {
            return Err(format!(
                "Update document exceeds the {max_bytes} byte limit"
            ));
        }
    }

    let mut buffer: Vec<u8> = Vec::new();

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Failed to read update document: {e}"))?
    {
        if buffer.len() as u64 + chunk.len() as u64 > max_bytes {
            return Err(format!(
                "Update document exceeds the {max_bytes} byte limit"
            ));
        }

        buffer.extend_from_slice(&chunk);
    }

    Ok(buffer)
}

/// The only hosts an update document or artifact may be fetched from: `https`
/// on GitHub, never a caller-chosen origin.
fn validate_update_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw.trim()).map_err(|e| format!("Invalid update URL: {e}"))?;

    if url.scheme() != "https" {
        return Err(format!("Update URL must use https, got {}", url.scheme()));
    }

    if !url.username().is_empty() || url.password().is_some() {
        return Err("Update URL must not carry credentials".to_string());
    }

    let host = url
        .host_str()
        .ok_or_else(|| "Update URL has no host".to_string())?;

    if !UPDATE_HOSTS
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(host))
    {
        return Err(format!("Update URL host {host} is not allowed"));
    }

    Ok(url)
}

fn validate_sha256(value: &str) -> Result<(), String> {
    let trimmed = value.trim();

    if trimmed.len() != 64 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Portable update manifest has an invalid sha256".to_string());
    }

    Ok(())
}

/// A release page is the only URL the renderer may open: anything else falls
/// back to the canonical page of this version.
fn sanitize_release_url(candidate: Option<&str>, version: &str) -> String {
    let canonical = release_url_for_version(version);

    let Some(candidate) = candidate else {
        return canonical;
    };

    let Ok(url) = Url::parse(candidate.trim()) else {
        return canonical;
    };

    let host_ok = url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("github.com"));
    let path_ok = url.path().starts_with(RELEASES_REPOSITORY_PATH);

    if url.scheme() == "https" && host_ok && path_ok {
        url.to_string()
    } else {
        canonical
    }
}

#[cfg(any(target_os = "windows", test))]
fn update_scratch_dir() -> PathBuf {
    std::env::temp_dir().join("droidgear-updates")
}

#[cfg(any(target_os = "windows", test))]
async fn download_update_bytes(url: &str) -> Result<Vec<u8>, String> {
    let client = update_client()?;
    let url = validate_update_url(url)?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Failed to download portable update: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Portable update download failed with status {}",
            response.status()
        ));
    }

    read_capped_body(response, MAX_PORTABLE_UPDATE_BYTES).await
}

/// Writes the update to a file this process created, never to a name another
/// process could have prepared, and returns the bytes read back from it.
///
/// The bytes are read back through the same handle that wrote them, so the
/// caller verifies exactly what is on disk before it replaces the executable.
#[cfg(any(target_os = "windows", test))]
fn write_exclusive_update_file(dir: &Path, bytes: &[u8]) -> Result<(PathBuf, Vec<u8>), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Failed to create the update directory: {e}"))?;

    let mut last_error = String::new();

    for attempt in 0..MAX_UPDATE_FILE_ATTEMPTS {
        let path = dir.join(update_file_name(attempt));

        let mut file = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                last_error = error.to_string();
                continue;
            }
            Err(error) => {
                return Err(format!("Failed to create the update file: {error}"));
            }
        };

        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = std::fs::remove_file(&path);
            return Err(format!("Failed to write downloaded update: {error}"));
        }

        let read_back = (|| -> std::io::Result<Vec<u8>> {
            file.seek(SeekFrom::Start(0))?;
            let mut written = Vec::with_capacity(bytes.len());
            file.read_to_end(&mut written)?;
            Ok(written)
        })();

        match read_back {
            Ok(written) if written == bytes => return Ok((path, written)),
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
                return Err("Failed to write downloaded update: file content changed".to_string());
            }
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(format!("Failed to read back downloaded update: {error}"));
            }
        }
    }

    Err(format!(
        "Failed to create a unique update file after {MAX_UPDATE_FILE_ATTEMPTS} attempts: {last_error}"
    ))
}

#[cfg(any(target_os = "windows", test))]
fn update_file_name(attempt: u32) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();

    format!(
        "droidgear-portable-update-{}-{nanos}-{attempt}.exe",
        std::process::id()
    )
}

fn verify_update_hash(bytes: &[u8], expected_sha256: &str) -> Result<(), String> {
    let actual_sha256 = format!("{:x}", Sha256::digest(bytes));

    if !actual_sha256.eq_ignore_ascii_case(expected_sha256.trim()) {
        return Err("Portable update hash verification failed".to_string());
    }

    Ok(())
}

fn verify_update_signature(bytes: &[u8], signature: &str) -> Result<(), String> {
    let public_key = updater_public_key()?;
    let decoded_public_key = base64_to_string(&public_key)?;
    let decoded_signature = base64_to_string(signature)?;

    let public_key = PublicKey::decode(&decoded_public_key)
        .map_err(|e| format!("Failed to decode updater public key: {e}"))?;
    let signature = Signature::decode(&decoded_signature)
        .map_err(|e| format!("Failed to decode portable update signature: {e}"))?;

    public_key
        .verify(bytes, &signature, true)
        .map_err(|e| format!("Portable update signature verification failed: {e}"))?;

    Ok(())
}

fn updater_public_key() -> Result<String, String> {
    let config = include_str!("../../tauri.conf.json");
    let json = serde_json::from_str::<serde_json::Value>(config)
        .map_err(|e| format!("Failed to parse embedded Tauri config: {e}"))?;

    json.get("plugins")
        .and_then(|plugins| plugins.get("updater"))
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|pubkey| pubkey.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| "Updater public key missing from Tauri config".to_string())
}

fn base64_to_string(value: &str) -> Result<String, String> {
    let decoded = STANDARD
        .decode(value)
        .map_err(|e| format!("Failed to decode base64 value: {e}"))?;

    std::str::from_utf8(&decoded)
        .map(|value| value.to_string())
        .map_err(|e| format!("Decoded base64 value is not valid UTF-8: {e}"))
}

fn resolve_update_channel(app: &AppHandle) -> Result<UpdateChannel, String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Ok(UpdateChannel::Managed)
    }

    #[cfg(target_os = "windows")]
    {
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("Failed to get current executable path: {e}"))?;
        let normalized_current_exe = normalize_windows_path(&current_exe);

        if let Some(marker) = read_update_channel_marker(app) {
            if marker.exe_path == normalized_current_exe {
                return Ok(marker.channel);
            }
        }

        let channel = detect_windows_update_channel(&current_exe, &windows_install_dirs());

        if let Err(error) = write_update_channel_marker(
            app,
            &UpdateChannelMarker {
                exe_path: normalized_current_exe,
                channel,
            },
        ) {
            log::warn!("Failed to persist update channel marker: {error}");
        }

        Ok(channel)
    }
}

#[cfg(target_os = "windows")]
fn read_update_channel_marker(app: &AppHandle) -> Option<UpdateChannelMarker> {
    let marker_path = update_channel_marker_path(app).ok()?;
    if !marker_path.exists() {
        return None;
    }

    let contents = std::fs::read_to_string(marker_path).ok()?;
    serde_json::from_str(&contents).ok()
}

#[cfg(target_os = "windows")]
fn write_update_channel_marker(
    app: &AppHandle,
    marker: &UpdateChannelMarker,
) -> Result<(), String> {
    let marker_path = update_channel_marker_path(app)?;
    let temp_path = marker_path.with_extension("tmp");
    let contents = serde_json::to_string_pretty(marker)
        .map_err(|e| format!("Failed to serialize update channel marker: {e}"))?;

    std::fs::write(&temp_path, contents)
        .map_err(|e| format!("Failed to write update channel marker: {e}"))?;
    std::fs::rename(&temp_path, &marker_path)
        .map_err(|e| format!("Failed to finalize update channel marker: {e}"))?;

    Ok(())
}

#[cfg(target_os = "windows")]
fn update_channel_marker_path(app: &AppHandle) -> Result<PathBuf, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data directory: {e}"))?;

    std::fs::create_dir_all(&app_data_dir)
        .map_err(|e| format!("Failed to create app data directory: {e}"))?;

    Ok(app_data_dir.join(UPDATE_CHANNEL_MARKER_FILENAME))
}

#[cfg(any(target_os = "windows", test))]
fn detect_windows_update_channel(
    executable_path: &Path,
    install_dirs: &WindowsInstallDirs,
) -> UpdateChannel {
    if executable_path
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .is_some_and(|file_name| file_name.eq_ignore_ascii_case(PORTABLE_WINDOWS_FILENAME))
    {
        return UpdateChannel::Portable;
    }

    let executable_path = normalize_windows_path(executable_path);

    if install_dirs
        .program_files
        .as_ref()
        .is_some_and(|dir| executable_path.starts_with(&normalize_windows_path(dir)))
    {
        return UpdateChannel::Managed;
    }

    if install_dirs
        .program_files_x86
        .as_ref()
        .is_some_and(|dir| executable_path.starts_with(&normalize_windows_path(dir)))
    {
        return UpdateChannel::Managed;
    }

    if let Some(local_app_data) = &install_dirs.local_app_data {
        let local_programs = join_windows_path(local_app_data, "Programs");
        if executable_path.starts_with(&local_programs) {
            return UpdateChannel::Managed;
        }
    }

    UpdateChannel::Portable
}

#[cfg(any(target_os = "windows", test))]
fn normalize_windows_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(any(target_os = "windows", test))]
fn join_windows_path(base: &Path, child: &str) -> String {
    let mut path = normalize_windows_path(base);
    if !path.ends_with('\\') {
        path.push('\\');
    }
    path.push_str(child);
    path.to_ascii_lowercase()
}

#[cfg(target_os = "windows")]
fn windows_install_dirs() -> WindowsInstallDirs {
    WindowsInstallDirs {
        program_files: std::env::var_os("ProgramFiles").map(PathBuf::from),
        program_files_x86: std::env::var_os("ProgramFiles(x86)").map(PathBuf::from),
        local_app_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
    }
}

fn normalize_version(version: &str) -> String {
    version.trim().trim_start_matches('v').to_string()
}

fn release_url_for_version(version: &str) -> String {
    format!("{RELEASES_TAG_URL}v{}", normalize_version(version))
}

fn normalize_optional_text(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn is_newer_version(current_version: &str, available_version: &str) -> Result<bool, String> {
    let current_version = Version::from_str(&normalize_version(current_version))
        .map_err(|e| format!("Failed to parse current version: {e}"))?;
    let available_version = Version::from_str(&normalize_version(available_version))
        .map_err(|e| format!("Failed to parse available version: {e}"))?;

    Ok(available_version > current_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_install_dirs() -> WindowsInstallDirs {
        WindowsInstallDirs {
            program_files: Some(PathBuf::from(r"C:\Program Files")),
            program_files_x86: Some(PathBuf::from(r"C:\Program Files (x86)")),
            local_app_data: Some(PathBuf::from(r"C:\Users\Alice\AppData\Local")),
        }
    }

    #[test]
    fn detects_portable_updates_from_release_filename() {
        let channel = detect_windows_update_channel(
            Path::new(r"C:\Users\Alice\Downloads\droidgear_windows_x64.exe"),
            &sample_install_dirs(),
        );

        assert_eq!(channel, UpdateChannel::Portable);
    }

    #[test]
    fn detects_managed_updates_from_program_files_path() {
        let channel = detect_windows_update_channel(
            Path::new(r"C:\Program Files\DroidGear\droidgear.exe"),
            &sample_install_dirs(),
        );

        assert_eq!(channel, UpdateChannel::Managed);
    }

    #[test]
    fn defaults_unknown_windows_paths_to_portable() {
        let channel = detect_windows_update_channel(
            Path::new(r"D:\Tools\droidgear.exe"),
            &sample_install_dirs(),
        );

        assert_eq!(channel, UpdateChannel::Portable);
    }

    #[test]
    fn compares_versions_with_optional_v_prefix() {
        assert!(is_newer_version("0.5.3", "v0.5.4").expect("version comparison should work"));
        assert!(!is_newer_version("0.5.3", "0.5.3").expect("version comparison should work"));
    }

    #[test]
    fn builds_release_url_with_v_prefix() {
        assert_eq!(
            release_url_for_version("0.5.4"),
            "https://github.com/Sunshow/droidgear/releases/tag/v0.5.4"
        );
        assert_eq!(
            release_url_for_version("v0.5.4"),
            "https://github.com/Sunshow/droidgear/releases/tag/v0.5.4"
        );
    }

    #[test]
    fn accepts_the_update_urls_github_serves() {
        for url in [
            "https://github.com/Sunshow/droidgear/releases/download/v1.4.5/droidgear_windows_x64.exe",
            "https://github.com/Sunshow/droidgear/releases/latest/download/latest-portable.json",
            "https://objects.githubusercontent.com/github-production-release-asset/123?X-Amz-Signature=abc",
            "https://release-assets.githubusercontent.com/x/y.exe",
        ] {
            assert!(validate_update_url(url).is_ok(), "{url} should be accepted");
        }
    }

    #[test]
    fn rejects_update_urls_outside_the_allow_list() {
        for url in [
            "http://github.com/Sunshow/droidgear/releases/download/v1.4.5/x.exe",
            "https://evil.example/droidgear.exe",
            "https://github.com.evil.example/Sunshow/droidgear/releases/download/x.exe",
            "https://evil.example/github.com/Sunshow/droidgear/x.exe",
            "https://user:pass@github.com/Sunshow/droidgear/releases/download/x.exe",
            "file:///C:/Windows/System32/calc.exe",
            "not a url",
        ] {
            assert!(
                validate_update_url(url).is_err(),
                "{url} should be rejected"
            );
        }
    }

    #[test]
    fn sanitizes_release_url_to_this_repository() {
        assert_eq!(
            sanitize_release_url(
                Some("https://github.com/Sunshow/droidgear/releases/tag/v1.4.5"),
                "1.4.5"
            ),
            "https://github.com/Sunshow/droidgear/releases/tag/v1.4.5"
        );

        for candidate in [
            Some("https://evil.example/releases/tag/v1.4.5"),
            Some("http://github.com/Sunshow/droidgear/releases/tag/v1.4.5"),
            Some("https://github.com/other/repo/releases/tag/v1.4.5"),
            Some("javascript:alert(1)"),
            None,
        ] {
            assert_eq!(
                sanitize_release_url(candidate, "1.4.5"),
                "https://github.com/Sunshow/droidgear/releases/tag/v1.4.5",
                "{candidate:?} should fall back to the canonical page"
            );
        }
    }

    fn sample_manifest(url: &str, sha256: &str) -> Vec<u8> {
        format!(r#"{{"version":"9.9.9","url":"{url}","signature":"sig","sha256":"{sha256}"}}"#)
            .into_bytes()
    }

    #[test]
    fn a_manifest_signature_is_verified_when_the_release_publishes_one() {
        let error = parse_manifest_with_optional_signature(b"{}", Some("not-base64!"))
            .expect_err("an unusable signature must not be ignored");

        assert!(
            error.contains("base64"),
            "unexpected error message: {error}"
        );
    }

    #[test]
    fn an_unsigned_manifest_is_accepted_unless_the_owner_requires_a_signature() {
        // The release owner decides whether a release publishes a signature.
        assert_eq!(
            check_manifest_signature_policy(None, false).expect("optional"),
            None
        );
        assert_eq!(
            check_manifest_signature_policy(None, true).expect_err("required"),
            "The published portable update manifest is not signed; refusing to install"
        );

        // An empty file is the same as no signature at all.
        assert_eq!(
            check_manifest_signature_policy(Some(String::new()), false).expect("optional"),
            None
        );
        assert!(check_manifest_signature_policy(Some(String::new()), true).is_err());

        // A present signature is always passed on for verification.
        assert_eq!(
            check_manifest_signature_policy(Some("sig".to_string()), false).expect("present"),
            Some("sig".to_string())
        );
    }

    #[test]
    fn accepts_an_unsigned_manifest_from_the_allowed_host() {
        let url = "https://github.com/Sunshow/droidgear/releases/download/v9.9.9/droidgear_windows_x64.exe";
        let manifest =
            parse_manifest_with_optional_signature(&sample_manifest(url, &"a".repeat(64)), None)
                .expect("an unsigned manifest is parsed");

        assert_eq!(manifest.version, "9.9.9");
        assert_eq!(manifest.url, url);
    }

    #[test]
    fn rejects_a_manifest_that_names_another_host_or_a_bad_hash() {
        let foreign = sample_manifest("https://evil.example/x.exe", &"a".repeat(64));
        assert!(parse_portable_manifest(&foreign).is_err());

        let bad_hash = sample_manifest(
            "https://github.com/Sunshow/droidgear/releases/download/v9.9.9/x.exe",
            "deadbeef",
        );
        assert!(parse_portable_manifest(&bad_hash).is_err());

        let no_version = br#"{"version":"","url":"https://github.com/Sunshow/droidgear/releases/download/v9.9.9/x.exe","signature":"sig","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
        assert!(parse_portable_manifest(no_version).is_err());
    }

    #[test]
    fn rejects_a_manifest_with_an_invalid_sha256() {
        assert!(validate_sha256(&"a".repeat(64)).is_ok());
        assert!(validate_sha256("").is_err());
        assert!(validate_sha256(&"a".repeat(63)).is_err());
        assert!(validate_sha256(&"z".repeat(64)).is_err());
    }

    #[test]
    fn writes_a_unique_update_file_and_reads_it_back() {
        let dir = std::env::temp_dir().join(format!(
            "droidgear-update-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));

        let bytes = b"portable update payload".to_vec();
        let (first_path, first_bytes) =
            write_exclusive_update_file(&dir, &bytes).expect("first write");
        let (second_path, second_bytes) =
            write_exclusive_update_file(&dir, &bytes).expect("second write");

        assert_ne!(first_path, second_path, "each install gets its own file");
        assert_eq!(first_bytes, bytes);
        assert_eq!(second_bytes, bytes);
        assert_eq!(std::fs::read(&first_path).expect("read back"), bytes);
        assert!(first_path.starts_with(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
