use std::{
    ffi::c_void,
    fs,
    io::Write,
    path::{Path, PathBuf},
    ptr,
    sync::atomic::{AtomicU64, Ordering},
};

use serde::Deserialize;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError, NTSTATUS};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_FLAG_NUMBER64, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_OBJECT_LENGTH,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM, BCryptCloseAlgorithmProvider,
    BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptGetProperty, BCryptHashData,
    BCryptOpenAlgorithmProvider,
};
use windows::core::{HSTRING, PCWSTR, w};

pub(crate) const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Aekkalak667/rust-space/releases/latest";
pub(crate) const MSI_ASSET_NAME: &str = "RustSpace-x64.msi";
pub(crate) const SHA256_ASSET_NAME: &str = "RustSpace-x64.msi.sha256";
pub(crate) const CHECK_INTERVAL_SECS: u64 = 86_400;

const MAX_RELEASE_JSON_BYTES: usize = 1024 * 1024;
const MAX_SHA256_SIDECAR_BYTES: usize = 4 * 1024;
const MAX_MSI_BYTES: u64 = 64 * 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 5;
const CONNECT_TIMEOUT_MS: i32 = 8_000;
const SEND_TIMEOUT_MS: i32 = 10_000;
const RECEIVE_TIMEOUT_MS: i32 = 15_000;
const DOWNLOAD_CHUNK_SIZE: usize = 64 * 1024;

static DOWNLOAD_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReleaseInfo {
    pub(crate) version: String,
    pub(crate) html_url: String,
    pub(crate) msi_url: String,
    pub(crate) sha256_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CheckResult {
    UpToDate,
    Available(ReleaseInfo),
    Failed(String),
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ParsedHttpsUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

struct TempFileGuard {
    path: PathBuf,
    active: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct AlgHandle(BCRYPT_ALG_HANDLE);

impl Drop for AlgHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptCloseAlgorithmProvider(self.0, 0);
        }
    }
}

struct HashHandle(BCRYPT_HASH_HANDLE);

impl Drop for HashHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

/// Streaming Windows CNG SHA-256 hasher with strict RAII cleanup ordering:
/// `hash` is dropped before `_object` and `_alg`.
pub(crate) struct Sha256Hasher {
    hash: HashHandle,
    _object: Vec<u8>,
    _alg: AlgHandle,
}

fn check_ntstatus(status: NTSTATUS, context: &str) -> Result<(), String> {
    if status.is_ok() {
        Ok(())
    } else {
        Err(format!("{context} failed (NTSTATUS 0x{:08x})", status.0))
    }
}

impl Sha256Hasher {
    pub(crate) fn new() -> Result<Self, String> {
        let mut raw_alg = BCRYPT_ALG_HANDLE::default();
        check_ntstatus(
            unsafe {
                BCryptOpenAlgorithmProvider(
                    &mut raw_alg,
                    BCRYPT_SHA256_ALGORITHM,
                    PCWSTR::null(),
                    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
                )
            },
            "BCryptOpenAlgorithmProvider",
        )?;
        let alg = AlgHandle(raw_alg);

        let mut obj_len_bytes = [0u8; 4];
        let mut written = 0u32;
        check_ntstatus(
            unsafe {
                BCryptGetProperty(
                    alg.0.into(),
                    BCRYPT_OBJECT_LENGTH,
                    Some(&mut obj_len_bytes),
                    &mut written,
                    0,
                )
            },
            "BCryptGetProperty(ObjectLength)",
        )?;
        let obj_len = u32::from_ne_bytes(obj_len_bytes) as usize;
        if written != 4 || obj_len == 0 || obj_len > 1024 * 1024 {
            return Err("invalid CNG hash object length".into());
        }

        let mut object = vec![0u8; obj_len];
        let mut raw_hash = BCRYPT_HASH_HANDLE::default();
        check_ntstatus(
            unsafe { BCryptCreateHash(alg.0, &mut raw_hash, Some(&mut object), None, 0) },
            "BCryptCreateHash",
        )?;
        Ok(Self {
            hash: HashHandle(raw_hash),
            _object: object,
            _alg: alg,
        })
    }

    pub(crate) fn update(&mut self, data: &[u8]) -> Result<(), String> {
        for chunk in data.chunks(1 << 20) {
            if chunk.is_empty() {
                continue;
            }
            check_ntstatus(
                unsafe { BCryptHashData(self.hash.0, chunk, 0) },
                "BCryptHashData",
            )?;
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<[u8; 32], String> {
        let mut digest = [0u8; 32];
        check_ntstatus(
            unsafe { BCryptFinishHash(self.hash.0, &mut digest, 0) },
            "BCryptFinishHash",
        )?;
        Ok(digest)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn sha256_bytes(data: &[u8]) -> Result<[u8; 32], String> {
    let mut hasher = Sha256Hasher::new()?;
    hasher.update(data)?;
    hasher.finish()
}

pub(crate) fn parse_semver(text: &str) -> Option<(u64, u64, u64)> {
    let trimmed = text.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let major_str = parts.next()?;
    let minor_str = parts.next()?;
    let patch_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let parse_part = |segment: &str| -> Option<u64> {
        if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        segment.parse::<u64>().ok()
    };
    Some((
        parse_part(major_str)?,
        parse_part(minor_str)?,
        parse_part(patch_str)?,
    ))
}

pub(crate) fn is_newer(latest: &str, current: &str) -> bool {
    matches!(
        (parse_semver(latest), parse_semver(current)),
        (Some(latest), Some(current)) if latest > current
    )
}

fn is_valid_dns_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

fn parse_https_url(url: &str) -> Option<ParsedHttpsUrl> {
    if url
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let (authority, path_and_query) = match rest.find(['/', '?', '#']) {
        Some(idx) => {
            let auth = &rest[..idx];
            let tail = &rest[idx..];
            let without_fragment = tail.split('#').next().unwrap_or("");
            let path = if without_fragment.is_empty() {
                "/".to_owned()
            } else if without_fragment.starts_with('/') {
                without_fragment.to_owned()
            } else {
                format!("/{without_fragment}")
            };
            (auth, path)
        }
        None => (rest, "/".to_owned()),
    };
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return None;
    }
    let (host_raw, port) = match authority.split_once(':') {
        Some((host, port_str)) => {
            if port_str != "443" {
                return None;
            }
            (host, 443u16)
        }
        None => (authority, 443u16),
    };
    let host = host_raw.to_ascii_lowercase();
    if !is_valid_dns_host(&host) {
        return None;
    }
    Some(ParsedHttpsUrl {
        host,
        port,
        path_and_query,
    })
}

fn is_trusted_host(host: &str) -> bool {
    matches!(
        host,
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    ) || host.ends_with(".githubusercontent.com")
        || host.ends_with(".github.com")
}

pub(crate) fn is_trusted_download_url(url: &str) -> bool {
    parse_https_url(url).is_some_and(|parsed| is_trusted_host(&parsed.host))
}

fn is_trusted_release_page_url(url: &str) -> bool {
    parse_https_url(url).is_some_and(|parsed| parsed.host == "github.com")
}

fn resolve_redirect_url(current: &ParsedHttpsUrl, location: &str) -> Option<String> {
    let location = location.trim();
    if location.is_empty()
        || location
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    if location.starts_with("https://") {
        return is_trusted_download_url(location).then(|| location.to_owned());
    }
    if location.starts_with('/') && !location.starts_with("//") {
        let candidate = format!("https://{}{}", current.host, location);
        return is_trusted_download_url(&candidate).then_some(candidate);
    }
    None
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn parse_sha256_sidecar(text: &str) -> Option<[u8; 32]> {
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    let token = cleaned.split_whitespace().next()?;
    let bytes = token.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (idx, pair) in bytes.chunks_exact(2).enumerate() {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out[idx] = (hi << 4) | lo;
    }
    Some(out)
}

pub(crate) fn parse_release_json(
    bytes: &[u8],
    current_version: &str,
) -> Result<Option<ReleaseInfo>, String> {
    let release: GithubRelease =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid release JSON: {error}"))?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let Some((major, minor, patch)) = parse_semver(&release.tag_name) else {
        return Ok(None);
    };
    if !is_newer(&release.tag_name, current_version) {
        return Ok(None);
    }
    if !is_trusted_release_page_url(&release.html_url) {
        return Err("untrusted release page URL".into());
    }
    let msi_asset = release
        .assets
        .iter()
        .find(|asset| asset.name == MSI_ASSET_NAME)
        .ok_or_else(|| format!("release missing {MSI_ASSET_NAME}"))?;
    let sha256_asset = release
        .assets
        .iter()
        .find(|asset| asset.name == SHA256_ASSET_NAME)
        .ok_or_else(|| format!("release missing {SHA256_ASSET_NAME}"))?;
    if !is_trusted_download_url(&msi_asset.browser_download_url) {
        return Err("untrusted MSI download URL".into());
    }
    if !is_trusted_download_url(&sha256_asset.browser_download_url) {
        return Err("untrusted SHA-256 download URL".into());
    }
    Ok(Some(ReleaseInfo {
        version: format!("{major}.{minor}.{patch}"),
        html_url: release.html_url,
        msi_url: msi_asset.browser_download_url.clone(),
        sha256_url: sha256_asset.browser_download_url.clone(),
    }))
}

fn digests_equal(left: &[u8; 32], right: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (&a, &b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn open_winhttp_session() -> Result<WinHttpHandle, String> {
    let agent = HSTRING::from(format!("RustSpace/{CURRENT_VERSION}"));
    let raw = unsafe {
        WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if raw.is_null() {
        return Err(format!("WinHttpOpen failed ({:?})", unsafe {
            GetLastError()
        }));
    }
    let session = WinHttpHandle(raw);

    let tls12_13 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
    let tls12_only = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
    if unsafe {
        WinHttpSetOption(
            Some(session.0.cast_const()),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&tls12_13.to_ne_bytes()),
        )
    }
    .is_err()
    {
        unsafe {
            WinHttpSetOption(
                Some(session.0.cast_const()),
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                Some(&tls12_only.to_ne_bytes()),
            )
        }
        .map_err(|error| format!("WinHttpSetOption(TLS 1.2) failed: {error}"))?;
    }

    unsafe {
        WinHttpSetOption(
            Some(session.0.cast_const()),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
        )
    }
    .map_err(|error| format!("WinHttpSetOption(redirect policy) failed: {error}"))?;

    unsafe {
        WinHttpSetTimeouts(
            session.0,
            CONNECT_TIMEOUT_MS,
            CONNECT_TIMEOUT_MS,
            SEND_TIMEOUT_MS,
            RECEIVE_TIMEOUT_MS,
        )
    }
    .map_err(|error| format!("WinHttpSetTimeouts failed: {error}"))?;

    Ok(session)
}

fn query_status_code(request: *mut c_void) -> Result<u32, String> {
    let mut status = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut index = 0u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(ptr::from_mut(&mut status).cast()),
            &mut size,
            &mut index,
        )
    }
    .map_err(|error| format!("WinHttpQueryHeaders(status) failed: {error}"))?;
    Ok(status)
}

fn query_content_length(request: *mut c_void) -> Option<u64> {
    let mut length = 0u64;
    let mut size = std::mem::size_of::<u64>() as u32;
    let mut index = 0u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64,
            PCWSTR::null(),
            Some(ptr::from_mut(&mut length).cast()),
            &mut size,
            &mut index,
        )
    }
    .ok()
    .map(|()| length)
}

fn query_location_header(request: *mut c_void) -> Result<String, String> {
    let mut bytes_needed = 0u32;
    let mut index = 0u32;
    let probe = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            None,
            &mut bytes_needed,
            &mut index,
        )
    };
    if probe.is_ok() || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || bytes_needed == 0
    {
        return Err("redirect missing Location header".into());
    }
    if bytes_needed > 16 * 1024 {
        return Err("redirect Location header too large".into());
    }
    let mut wide = vec![0u16; (bytes_needed as usize).div_ceil(2) + 1];
    let mut actual_bytes = (wide.len() * 2) as u32;
    let mut index = 0u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(wide.as_mut_ptr().cast()),
            &mut actual_bytes,
            &mut index,
        )
    }
    .map_err(|error| format!("WinHttpQueryHeaders(Location) failed: {error}"))?;
    let units = (actual_bytes as usize / 2).min(wide.len());
    let trimmed = wide[..units]
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units);
    String::from_utf16(&wide[..trimmed])
        .map_err(|_| "invalid UTF-16 in redirect Location header".into())
}

fn send_trusted_get(
    url: &str,
    max_bytes: u64,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    if !is_trusted_download_url(url) {
        return Err("untrusted HTTPS URL".into());
    }
    let session = open_winhttp_session()?;
    let mut current_url = url.to_owned();

    for hop in 0..=MAX_REDIRECT_HOPS {
        let parsed = parse_https_url(&current_url)
            .filter(|item| is_trusted_host(&item.host))
            .ok_or_else(|| "untrusted HTTPS URL".to_owned())?;

        let host_wide = HSTRING::from(parsed.host.as_str());
        let raw_connect = unsafe { WinHttpConnect(session.0, &host_wide, parsed.port, 0) };
        if raw_connect.is_null() {
            return Err(format!("WinHttpConnect failed ({:?})", unsafe {
                GetLastError()
            }));
        }
        let connect = WinHttpHandle(raw_connect);

        let path_wide = HSTRING::from(parsed.path_and_query.as_str());
        let raw_request = unsafe {
            WinHttpOpenRequest(
                connect.0,
                w!("GET"),
                &path_wide,
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if raw_request.is_null() {
            return Err(format!("WinHttpOpenRequest failed ({:?})", unsafe {
                GetLastError()
            }));
        }
        let request = WinHttpHandle(raw_request);

        unsafe {
            WinHttpSetOption(
                Some(request.0.cast_const()),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
            )
        }
        .map_err(|error| format!("WinHttpSetOption(request redirect policy) failed: {error}"))?;

        if parsed.host == "api.github.com" {
            let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n"
                .encode_utf16()
                .collect();
            unsafe {
                WinHttpAddRequestHeaders(
                    request.0,
                    &headers,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
            }
            .map_err(|error| format!("WinHttpAddRequestHeaders failed: {error}"))?;
        }

        unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }
            .map_err(|error| format!("WinHttpSendRequest failed: {error}"))?;
        unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) }
            .map_err(|error| format!("WinHttpReceiveResponse failed: {error}"))?;

        let status = query_status_code(request.0)?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECT_HOPS {
                return Err("too many HTTP redirects".into());
            }
            let location = query_location_header(request.0)?;
            let next_url = resolve_redirect_url(&parsed, &location)
                .ok_or_else(|| "redirect target rejected by URL trust policy".to_owned())?;
            current_url = next_url;
            continue;
        }
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        if let Some(content_length) = query_content_length(request.0)
            && content_length > max_bytes
        {
            return Err("response exceeds maximum allowed size".into());
        }

        let mut buffer = vec![0u8; DOWNLOAD_CHUNK_SIZE];
        let mut total = 0u64;
        loop {
            let mut bytes_read = 0u32;
            unsafe {
                WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut bytes_read,
                )
            }
            .map_err(|error| format!("WinHttpReadData failed: {error}"))?;
            if bytes_read == 0 {
                break;
            }
            total = total.saturating_add(u64::from(bytes_read));
            if total > max_bytes {
                return Err("response exceeds maximum allowed size".into());
            }
            on_chunk(&buffer[..bytes_read as usize])?;
        }
        return Ok(total);
    }

    Err("too many HTTP redirects".into())
}

fn http_get_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    send_trusted_get(url, max_bytes as u64, |chunk| {
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(body)
}

fn http_download_verified(url: &str, dest_tmp: &Path, max_bytes: u64) -> Result<[u8; 32], String> {
    let mut file = fs::File::create(dest_tmp)
        .map_err(|error| format!("could not create temporary file: {error}"))?;
    let mut hasher = Sha256Hasher::new()?;
    let total = send_trusted_get(url, max_bytes, |chunk| {
        file.write_all(chunk)
            .map_err(|error| format!("could not write installer file: {error}"))?;
        hasher.update(chunk)
    })?;
    if total == 0 {
        return Err("downloaded installer is empty".into());
    }
    file.sync_all()
        .map_err(|error| format!("could not flush installer file: {error}"))?;
    drop(file);
    hasher.finish()
}

pub(crate) fn check_latest(
    reply: impl FnOnce(CheckResult) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("rust-space-update-check".into())
        .spawn(move || {
            let result = match http_get_bytes(LATEST_RELEASE_URL, MAX_RELEASE_JSON_BYTES) {
                Ok(bytes) => match parse_release_json(&bytes, CURRENT_VERSION) {
                    Ok(Some(info)) => CheckResult::Available(info),
                    Ok(None) => CheckResult::UpToDate,
                    Err(error) => CheckResult::Failed(error),
                },
                Err(error) => CheckResult::Failed(error),
            };
            reply(result);
        })?;
    Ok(())
}

pub(crate) fn download_and_verify(
    release: ReleaseInfo,
    updates_dir: PathBuf,
    reply: impl FnOnce(Result<PathBuf, String>) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("rust-space-update-download".into())
        .spawn(move || {
            let result = download_and_verify_blocking(&release, &updates_dir);
            reply(result);
        })?;
    Ok(())
}

fn download_and_verify_blocking(
    release: &ReleaseInfo,
    updates_dir: &Path,
) -> Result<PathBuf, String> {
    let (major, minor, patch) =
        parse_semver(&release.version).ok_or_else(|| "invalid release version".to_owned())?;
    let safe_version = format!("{major}.{minor}.{patch}");
    if !is_trusted_download_url(&release.sha256_url) || !is_trusted_download_url(&release.msi_url) {
        return Err("untrusted update download URL".into());
    }

    fs::create_dir_all(updates_dir)
        .map_err(|error| format!("could not create updates directory: {error}"))?;

    let sidecar_bytes = http_get_bytes(&release.sha256_url, MAX_SHA256_SIDECAR_BYTES)?;
    let sidecar_text = std::str::from_utf8(&sidecar_bytes)
        .map_err(|_| "invalid UTF-8 in SHA-256 sidecar".to_owned())?;
    let expected = parse_sha256_sidecar(sidecar_text)
        .ok_or_else(|| "invalid SHA-256 sidecar format".to_owned())?;

    let pid = std::process::id();
    let nonce = DOWNLOAD_NONCE.fetch_add(1, Ordering::Relaxed);
    let temp_name = if nonce == 0 {
        format!("RustSpace-{safe_version}.{pid}.msi.tmp")
    } else {
        format!("RustSpace-{safe_version}.{pid}.{nonce}.msi.tmp")
    };
    let mut guard = TempFileGuard::new(updates_dir.join(temp_name));

    let actual = http_download_verified(&release.msi_url, &guard.path, MAX_MSI_BYTES)?;
    if !digests_equal(&actual, &expected) {
        return Err("SHA-256 verification failed".into());
    }

    let final_path = updates_dir.join(format!("RustSpace-{safe_version}.msi"));
    fs::rename(&guard.path, &final_path)
        .map_err(|error| format!("could not finalize installer file: {error}"))?;
    guard.disarm();
    Ok(final_path)
}

pub(crate) fn launch_msi_upgrade(msi_path: &Path) -> std::io::Result<()> {
    std::process::Command::new("msiexec.exe")
        .arg("/i")
        .arg(msi_path)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_digest(bytes: &[u8; 32]) -> String {
        let mut out = String::with_capacity(64);
        for b in bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    #[test]
    fn semver_parsing_and_comparison() {
        assert_eq!(parse_semver("0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("  V12.0.34 \r\n"), Some((12, 0, 34)));

        assert_eq!(parse_semver(""), None);
        assert_eq!(parse_semver("0.2"), None);
        assert_eq!(parse_semver("0.2.0.1"), None);
        assert_eq!(parse_semver("v0.3.0-beta"), None);
        assert_eq!(parse_semver("0.3.0-rc.1"), None);
        assert_eq!(parse_semver("0.3.0+build.5"), None);
        assert_eq!(parse_semver("v0.+3.0"), None);
        assert_eq!(parse_semver("0.a.0"), None);

        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(is_newer("0.3.0", "0.2.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("v0.3.0-beta", "0.2.0"));
    }

    #[test]
    fn sidecar_sha256_parsing() {
        let expected_hex = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let line = format!("{expected_hex}  RustSpace-x64.msi\n");
        let parsed = parse_sha256_sidecar(&line).expect("valid sidecar");
        assert_eq!(hex_digest(&parsed), expected_hex);

        let upper_bom = format!(
            "\u{feff}  {} *RustSpace-x64.msi",
            expected_hex.to_uppercase()
        );
        let parsed_upper = parse_sha256_sidecar(&upper_bom).expect("valid uppercase BOM sidecar");
        assert_eq!(hex_digest(&parsed_upper), expected_hex);

        assert_eq!(parse_sha256_sidecar(""), None);
        assert_eq!(parse_sha256_sidecar("not-a-hash RustSpace-x64.msi"), None);
        assert_eq!(
            parse_sha256_sidecar(&format!("{expected_hex}aa RustSpace-x64.msi")),
            None
        );
        assert_eq!(parse_sha256_sidecar(&expected_hex[..63]), None);
    }

    #[test]
    fn cng_sha256_matches_nist_vectors() {
        let empty = sha256_bytes(b"").expect("sha256 empty");
        assert_eq!(
            hex_digest(&empty),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let abc = sha256_bytes(b"abc").expect("sha256 abc");
        assert_eq!(
            hex_digest(&abc),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // Streaming multi-chunk NIST vector
        let mut hasher = Sha256Hasher::new().expect("new hasher");
        hasher
            .update(b"abcdbcdecdefdefgefghfghighij")
            .expect("chunk 1");
        hasher.update(b"").expect("empty chunk");
        hasher
            .update(b"hijkijkljklmklmnlmnomnopnopq")
            .expect("chunk 2");
        let streamed = hasher.finish().expect("finish");
        assert_eq!(
            hex_digest(&streamed),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn url_trust_policy_validates_scheme_and_host() {
        assert!(is_trusted_download_url(LATEST_RELEASE_URL));
        assert!(is_trusted_download_url(
            "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi"
        ));
        assert!(is_trusted_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/abc?sig=1"
        ));
        assert!(is_trusted_download_url(
            "https://release-assets.githubusercontent.com/assets/RustSpace-x64.msi"
        ));
        assert!(is_trusted_download_url(
            "https://codeload.github.com/Aekkalak667/rust-space"
        ));

        // Reject non-HTTPS, userinfo, untrusted hosts, lookalikes, bad ports, control chars.
        assert!(!is_trusted_download_url(
            "http://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url(
            "https://github.com@evil.example/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url(
            "https://user:pass@github.com/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url(
            "https://evilgithub.com/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url(
            "https://github.com.evil.example/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url(
            "https://github.com:8443/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url(
            "https://github.com\\@evil.example/RustSpace-x64.msi"
        ));
        assert!(!is_trusted_download_url("https://github.com/a b"));

        let base = parse_https_url(
            "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi",
        )
        .expect("base parsed");
        assert_eq!(
            resolve_redirect_url(&base, "/new/path"),
            Some("https://github.com/new/path".to_owned())
        );
        assert_eq!(resolve_redirect_url(&base, "//evil.example/a"), None);
        assert_eq!(resolve_redirect_url(&base, "http://github.com/a"), None);
        assert_eq!(
            resolve_redirect_url(&base, "https://evil.example/RustSpace-x64.msi"),
            None
        );
    }

    #[test]
    fn parse_release_json_handles_available_up_to_date_draft_prerelease_and_untrusted() {
        let valid_json = br#"{
            "tag_name": "v0.3.0",
            "html_url": "https://github.com/Aekkalak667/rust-space/releases/tag/v0.3.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "RustSpace-x64.msi",
                    "browser_download_url": "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi"
                },
                {
                    "name": "RustSpace-x64.msi.sha256",
                    "browser_download_url": "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi.sha256"
                }
            ]
        }"#;

        let available = parse_release_json(valid_json, "0.2.0")
            .expect("valid release")
            .expect("newer available");
        assert_eq!(available.version, "0.3.0");
        assert_eq!(
            available.html_url,
            "https://github.com/Aekkalak667/rust-space/releases/tag/v0.3.0"
        );
        assert!(available.msi_url.ends_with("RustSpace-x64.msi"));
        assert!(available.sha256_url.ends_with("RustSpace-x64.msi.sha256"));

        // Up-to-date returns Ok(None)
        assert_eq!(parse_release_json(valid_json, "0.3.0").unwrap(), None);
        assert_eq!(parse_release_json(valid_json, "0.4.0").unwrap(), None);

        // Draft and prerelease skipped
        let draft_json = br#"{
            "tag_name": "v0.9.0",
            "html_url": "https://github.com/Aekkalak667/rust-space/releases/tag/v0.9.0",
            "draft": true,
            "prerelease": false,
            "assets": []
        }"#;
        assert_eq!(parse_release_json(draft_json, "0.2.0").unwrap(), None);

        let prerelease_json = br#"{
            "tag_name": "v0.9.0",
            "html_url": "https://github.com/Aekkalak667/rust-space/releases/tag/v0.9.0",
            "draft": false,
            "prerelease": true,
            "assets": []
        }"#;
        assert_eq!(parse_release_json(prerelease_json, "0.2.0").unwrap(), None);

        // Untrusted asset download URL is rejected
        let untrusted_asset = br#"{
            "tag_name": "v0.3.0",
            "html_url": "https://github.com/Aekkalak667/rust-space/releases/tag/v0.3.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "RustSpace-x64.msi",
                    "browser_download_url": "https://evil.example/RustSpace-x64.msi"
                },
                {
                    "name": "RustSpace-x64.msi.sha256",
                    "browser_download_url": "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi.sha256"
                }
            ]
        }"#;
        assert!(parse_release_json(untrusted_asset, "0.2.0").is_err());

        // Untrusted html_url is rejected
        let untrusted_html = br#"{
            "tag_name": "v0.3.0",
            "html_url": "https://evil.example/releases/tag/v0.3.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "RustSpace-x64.msi",
                    "browser_download_url": "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi"
                },
                {
                    "name": "RustSpace-x64.msi.sha256",
                    "browser_download_url": "https://github.com/Aekkalak667/rust-space/releases/download/v0.3.0/RustSpace-x64.msi.sha256"
                }
            ]
        }"#;
        assert!(parse_release_json(untrusted_html, "0.2.0").is_err());
    }
}
