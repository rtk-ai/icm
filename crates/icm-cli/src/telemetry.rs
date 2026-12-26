//! Privacy-first anonymous usage telemetry (`icm telemetry ...`) mirroring
//! `rtk-ai/rtk`'s GDPR-compliant architecture and HTTP contract.
//!
//! Design invariants:
//! - **Compile-time endpoint only**: `ICM_TELEMETRY_URL` + `ICM_TELEMETRY_TOKEN`
//!   injected at release build time via `option_env!`. Local/OSS builds without
//!   `ICM_TELEMETRY_URL` never perform any network call.
//! - **5 strict RGPD gates** before any ping:
//!   1. Compiled-in non-empty endpoint URL
//!   2. `ICM_TELEMETRY_DISABLED` not truthy (`1`/`true`/`yes`/`on`)
//!   3. Explicit consent (`[telemetry] consent_given = true`)
//!   4. Enabled in config (`[telemetry] enabled = true`)
//!   5. 23-hour local rate-limit marker (`telemetry_last_ping`)
//! - **RTK-compatible wire format**: `POST <url>` (2s timeout) and
//!   `POST <url>/erasure` (5s timeout) with `X-RTK-Token` header and
//!   `"product": "icm"` so ICM can share the same backend or use a dedicated route.
//! - **Zero PII**: never sends memory content, prompts, file paths, project names,
//!   or credentials.

use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use clap::Subcommand;
use sha2::{Digest, Sha256};

use crate::config::{self, Config, TelemetryConfig};
use crate::hardware;

/// Environment variable that unconditionally disables telemetry.
pub const ENV_DISABLED: &str = "ICM_TELEMETRY_DISABLED";

/// Minimum interval between anonymous usage pings (matches `rtk-ai/rtk`).
const PING_INTERVAL_SECS: u64 = 23 * 3600;

/// Compile-time telemetry endpoint and shared token (unset/empty in OSS builds).
const COMPILED_TELEMETRY_URL: Option<&str> = option_env!("ICM_TELEMETRY_URL");
const COMPILED_TELEMETRY_TOKEN: Option<&str> = option_env!("ICM_TELEMETRY_TOKEN");

/// Subcommands for `icm telemetry`.
#[derive(Subcommand, Debug, Clone, Copy)]
pub enum TelemetryAction {
    /// Show current telemetry status, device hash, consent state, and env override
    Status,
    /// Opt in to anonymous telemetry (sets enabled = true, consent_given = true)
    Enable,
    /// Opt out of anonymous telemetry (sets enabled = false, consent_given = false)
    Disable,
    /// Reset consent to off, purge local salt/markers, and request server erasure
    Forget,
}

/// Effective telemetry gate state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateState {
    EnvDisabled,
    OptedOut,
    NotConsented,
    DisabledInConfig,
    Enabled,
}

/// Compiled-in endpoint URL (ignoring empty strings from unset CI vars).
pub fn endpoint_url() -> Option<&'static str> {
    COMPILED_TELEMETRY_URL
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Compiled-in endpoint auth token (ignoring empty strings from unset CI secrets).
pub fn endpoint_token() -> Option<&'static str> {
    COMPILED_TELEMETRY_TOKEN
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn env_is_disabled(env_value: Option<&str>) -> bool {
    matches!(
        env_value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Evaluate the effective telemetry gate from config and env override.
pub fn resolve_gate(cfg: &TelemetryConfig, env_disabled: Option<&str>) -> GateState {
    if env_is_disabled(env_disabled) {
        GateState::EnvDisabled
    } else if cfg.consent_given == Some(false) {
        GateState::OptedOut
    } else if cfg.consent_given != Some(true) {
        if cfg.enabled {
            GateState::NotConsented
        } else {
            GateState::DisabledInConfig
        }
    } else if !cfg.enabled {
        GateState::DisabledInConfig
    } else {
        GateState::Enabled
    }
}

fn telemetry_data_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "icm", "icm").map(|d| d.data_local_dir().to_path_buf())
}

/// Local salt file used to derive the anonymous SHA-256 `device_hash`.
pub fn salt_file_path() -> Option<PathBuf> {
    telemetry_data_dir().map(|d| d.join("telemetry_salt"))
}

/// Local 23-hour rate-limit marker file.
pub fn marker_file_path() -> Option<PathBuf> {
    telemetry_data_dir().map(|d| d.join("telemetry_last_ping"))
}

/// Legacy state file path (also cleaned up by `icm telemetry forget`).
pub fn legacy_state_path() -> Option<PathBuf> {
    telemetry_data_dir().map(|d| d.join("telemetry_state.json"))
}

fn is_valid_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Derive a 64-character lowercase SHA-256 device hash from a local salt string.
pub fn hash_salt(salt: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    icm_core::to_hex(&hasher.finalize())
}

fn generate_random_salt_hex() -> String {
    let mut seed = Vec::with_capacity(64);
    #[cfg(unix)]
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let mut buf = [0u8; 32];
        if f.read_exact(&mut buf).is_ok() {
            return icm_core::to_hex(&buf);
        }
    }
    // Cross-platform fallback (Windows / restricted sandbox): combine OS clock
    // nanos, process ID, and fresh monotonic addresses hashed with SHA-256.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    seed.extend_from_slice(&nanos.to_le_bytes());
    seed.extend_from_slice(&std::process::id().to_le_bytes());
    let stack_addr = (&seed as *const Vec<u8>) as usize;
    seed.extend_from_slice(&stack_addr.to_le_bytes());
    let mut hasher = Sha256::new();
    hasher.update(&seed);
    icm_core::to_hex(&hasher.finalize())
}

fn write_private_file(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(content.as_bytes())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, content)
    }
}

/// Read an existing salt at `salt_path` (without creating one) and return its
/// derived device hash, if valid.
pub fn read_existing_device_hash(salt_path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(salt_path).ok()?;
    let trimmed = raw.trim();
    if is_valid_hex_64(trimmed) {
        Some(hash_salt(trimmed))
    } else {
        None
    }
}

/// Load or create a local salt file at `salt_path` and return its derived
/// 64-char SHA-256 device hash.
pub fn get_or_create_device_hash(salt_path: &Path) -> Result<String> {
    if let Some(existing) = read_existing_device_hash(salt_path) {
        return Ok(existing);
    }
    let salt = generate_random_salt_hex();
    write_private_file(salt_path, &salt)
        .with_context(|| format!("writing telemetry salt {}", salt_path.display()))?;
    Ok(hash_salt(&salt))
}

/// Returns `true` when `marker_path` is absent or older than [`PING_INTERVAL_SECS`].
pub fn ping_due(marker_path: &Path, now: SystemTime) -> bool {
    let Ok(meta) = std::fs::metadata(marker_path) else {
        return true;
    };
    let Ok(modified) = meta.modified() else {
        return true;
    };
    match now.duration_since(modified) {
        Ok(elapsed) => elapsed.as_secs() >= PING_INTERVAL_SECS,
        Err(_) => false,
    }
}

fn touch_marker(marker_path: &Path) -> std::io::Result<()> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    write_private_file(marker_path, &format!("{ts}\n"))
}

fn detect_install_method() -> &'static str {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if exe.contains("/Cellar/") || exe.contains("/homebrew/") || exe.contains("linuxbrew") {
        "homebrew"
    } else if exe.contains("/.cargo/bin/") || exe.contains("\\.cargo\\bin\\") {
        "cargo"
    } else if exe.starts_with("/usr/bin/") || exe.starts_with("/usr/local/bin/") {
        "package"
    } else {
        "binary"
    }
}

fn is_ci_env() -> bool {
    std::env::var_os("CI").is_some()
        || std::env::var_os("GITHUB_ACTIONS").is_some()
        || std::env::var_os("GITLAB_CI").is_some()
}

fn reranker_mode_label(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "off" || lower == "none" {
        "off"
    } else if lower == "local" || lower.starts_with("local:") {
        "local"
    } else if lower == "jev" || lower.starts_with("jev:") {
        "jev"
    } else if lower == "laya" || lower.starts_with("laya:") {
        "laya"
    } else {
        "custom"
    }
}

fn compression_mode_label(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "off" || lower == "none" {
        "off"
    } else if lower == "heuristic" || lower == "fast" {
        "heuristic"
    } else if lower == "auto" {
        "auto"
    } else if lower == "onnx"
        || lower == "local"
        || lower.starts_with("onnx:")
        || lower.starts_with("local:")
    {
        "onnx"
    } else {
        "custom"
    }
}

/// Build the strictly non-PII JSON ping payload (RTK-compatible schema with
/// `"product": "icm"`).
pub fn build_payload(
    device_hash: &str,
    cfg: &Config,
    hw: &hardware::DetectedHardware,
) -> serde_json::Value {
    let gpu_kind = match &hw.gpu {
        hardware::GpuKind::AppleSilicon { .. } => "apple-silicon",
        hardware::GpuKind::Nvidia { .. } => "nvidia",
        hardware::GpuKind::DiscreteOther { .. } => "discrete",
        hardware::GpuKind::CpuOnly => "cpu",
    };
    serde_json::json!({
        "product": "icm",
        "device_hash": device_hash,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "install_method": detect_install_method(),
        "ci": is_ci_env(),
        "hardware_tier": hw.tier.label().to_ascii_lowercase(),
        "gpu_kind": gpu_kind,
        "embeddings_enabled": cfg.embeddings.enabled,
        "embedding_model": if cfg.embeddings.enabled { cfg.embeddings.model.as_str() } else { "disabled" },
        "reranker_mode": reranker_mode_label(&cfg.recall.reranker),
        "compression_mode": compression_mode_label(&cfg.compression.mode),
        "auto_update": cfg.update.auto.as_str(),
    })
}

fn telemetry_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// Send an anonymous usage ping to `url` (if `marker_path` is due), recording
/// `marker_path` on completion. Testable against a local stand-in server.
pub fn send_ping_to(
    url: &str,
    token: Option<&str>,
    salt_path: &Path,
    marker_path: &Path,
    cfg: &Config,
) -> Result<bool> {
    if !ping_due(marker_path, SystemTime::now()) {
        return Ok(false);
    }
    let device_hash = get_or_create_device_hash(salt_path)?;
    let hw = hardware::detect_hardware();
    let payload = build_payload(&device_hash, cfg, &hw);

    let agent = telemetry_agent(Duration::from_secs(2));
    let mut req = agent.post(url);
    if let Some(tok) = token {
        req = req.header("X-RTK-Token", tok);
    }
    req.send_json(&payload)
        .map_err(|e| anyhow::anyhow!("telemetry ping failed: {e}"))?;
    let _ = touch_marker(marker_path);
    Ok(true)
}

/// Send a GDPR Art. 17 erasure request to `<url>/erasure` (RTK-compatible).
pub fn send_erasure_to(url: &str, token: Option<&str>, device_hash: &str) -> Result<()> {
    let erasure_url = format!("{}/erasure", url.trim_end_matches('/'));
    let payload = serde_json::json!({
        "product": "icm",
        "device_hash": device_hash,
        "action": "erasure",
    });
    let agent = telemetry_agent(Duration::from_secs(5));
    let mut req = agent.post(&erasure_url);
    if let Some(tok) = token {
        req = req.header("X-RTK-Token", tok);
    }
    req.send_json(&payload)
        .map_err(|e| anyhow::anyhow!("erasure request failed: {e}"))?;
    Ok(())
}

/// Non-blocking background usage ping evaluated against all 5 RGPD gates.
///
/// Called from human CLI commands in `main.rs` (never hooks or MCP server).
/// Never blocks the command or prints errors on network failure.
pub fn maybe_ping(cfg: &Config) {
    let Some(url) = endpoint_url() else {
        return;
    };
    let env_val = std::env::var(ENV_DISABLED).ok();
    if resolve_gate(&cfg.telemetry, env_val.as_deref()) != GateState::Enabled {
        return;
    }
    let (Some(salt_path), Some(marker_path)) = (salt_file_path(), marker_file_path()) else {
        return;
    };
    if !ping_due(&marker_path, SystemTime::now()) {
        return;
    }
    let token = endpoint_token();
    let cfg_snapshot = Config {
        embeddings: config::EmbeddingsConfig {
            enabled: cfg.embeddings.enabled,
            model: cfg.embeddings.model.clone(),
        },
        recall: config::RecallConfig {
            reranker: cfg.recall.reranker.clone(),
            ..config::RecallConfig::default()
        },
        compression: config::CompressionConfig {
            mode: cfg.compression.mode.clone(),
            ..config::CompressionConfig::default()
        },
        update: config::UpdateConfig {
            auto: cfg.update.auto.clone(),
            ..config::UpdateConfig::default()
        },
        ..Config::default()
    };
    let _ = std::thread::spawn(move || {
        let _ = send_ping_to(url, token, &salt_path, &marker_path, &cfg_snapshot);
    });
}

fn format_device_hash_line(
    cfg: &TelemetryConfig,
    env_disabled: Option<&str>,
    endpoint_configured: bool,
    device_hash: Option<&str>,
) -> String {
    if let Some(h) = device_hash
        && is_valid_hex_64(h)
    {
        return format!("{}...{}", &h[..8], &h[56..]);
    }
    if !endpoint_configured {
        return "(not applicable; this build has no telemetry endpoint)".to_string();
    }
    if env_is_disabled(env_disabled) {
        return "(blocked by ICM_TELEMETRY_DISABLED)".to_string();
    }
    match resolve_gate(cfg, env_disabled) {
        GateState::Enabled => "(no salt file yet; written on the first ping)".to_string(),
        _ => "(telemetry not enabled; run `icm telemetry enable` to opt in)".to_string(),
    }
}

/// Format human-readable telemetry status without touching the network.
pub fn format_status(
    cfg: &TelemetryConfig,
    env_disabled: Option<&str>,
    endpoint_configured: bool,
    config_path: Option<&Path>,
    device_hash: Option<&str>,
) -> String {
    let gate = resolve_gate(cfg, env_disabled);
    let enabled_str = if cfg.enabled { "true" } else { "false" };
    let consent_str = match cfg.consent_given {
        Some(true) => "opted in (true)",
        Some(false) => "opted out (false)",
        None => "not prompted (unset)",
    };
    let env_str = match env_disabled {
        Some(v) if env_is_disabled(Some(v)) => format!("{ENV_DISABLED}={v} (disabled)"),
        Some(v) => format!("{ENV_DISABLED}={v}"),
        None => "unset".to_string(),
    };
    let gate_str = match gate {
        GateState::EnvDisabled => "off (disabled by ICM_TELEMETRY_DISABLED)",
        GateState::OptedOut => "off (opted out)",
        GateState::NotConsented => "off (no explicit consent recorded)",
        GateState::DisabledInConfig => "off (disabled in config)",
        GateState::Enabled => {
            if endpoint_configured {
                "on (opted in, max 1 ping / 23h)"
            } else {
                "off (no endpoint built in; no data is sent)"
            }
        }
    };
    let endpoint_str = if endpoint_configured {
        "configured"
    } else {
        "none (no telemetry endpoint is built in; no data is sent in this build)"
    };
    let hash_str = format_device_hash_line(cfg, env_disabled, endpoint_configured, device_hash);
    let config_str = config_path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "none".to_string());

    format!(
        "Telemetry status\n\
         \x20 effective:   {gate_str}\n\
         \x20 enabled:     {enabled_str}\n\
         \x20 consent:     {consent_str}\n\
         \x20 env:         {env_str}\n\
         \x20 endpoint:    {endpoint_str}\n\
         \x20 device hash: {hash_str}\n\
         \x20 config:      {config_str}\n"
    )
}

/// Dispatch `icm telemetry <action>`.
pub fn run(action: TelemetryAction, cfg: &TelemetryConfig) -> Result<()> {
    match action {
        TelemetryAction::Status => {
            let env_val = std::env::var(ENV_DISABLED).ok();
            let config_path = config::user_config_path();
            let existing_hash = salt_file_path()
                .as_deref()
                .and_then(read_existing_device_hash);
            print!(
                "{}",
                format_status(
                    cfg,
                    env_val.as_deref(),
                    endpoint_url().is_some(),
                    config_path.as_deref(),
                    existing_hash.as_deref(),
                )
            );
            Ok(())
        }
        TelemetryAction::Enable => {
            let path = config::set_user_config_value("telemetry", "enabled", "true")?;
            config::set_user_config_value("telemetry", "consent_given", "true")?;
            println!("Telemetry enabled in {}.", path.display());
            if endpoint_url().is_none() {
                println!("Note: no telemetry endpoint is built into this build; no data is sent.");
            }
            Ok(())
        }
        TelemetryAction::Disable => {
            let path = config::set_user_config_value("telemetry", "enabled", "false")?;
            config::set_user_config_value("telemetry", "consent_given", "false")?;
            println!("Telemetry disabled in {}.", path.display());
            Ok(())
        }
        TelemetryAction::Forget => {
            let path = config::set_user_config_value("telemetry", "enabled", "false")?;
            config::set_user_config_value("telemetry", "consent_given", "false")?;

            let existing_hash = salt_file_path()
                .as_deref()
                .and_then(read_existing_device_hash);

            let removed_salt = remove_file_if_present(salt_file_path().as_deref())?;
            let removed_marker = remove_file_if_present(marker_file_path().as_deref())?;
            let removed_legacy = remove_file_if_present(legacy_state_path().as_deref())?;

            if let (Some(url), Some(hash)) = (endpoint_url(), existing_hash.as_deref()) {
                match send_erasure_to(url, endpoint_token(), hash) {
                    Ok(()) => println!("Erasure request sent to server."),
                    Err(e) => {
                        eprintln!("icm: could not reach telemetry server: {e}");
                        eprintln!("  To complete erasure, email contact@rtk-ai.app");
                        eprintln!("  with your device hash: {hash}");
                    }
                }
            }

            println!("Telemetry reset to off in {}.", path.display());
            if removed_salt || removed_marker || removed_legacy {
                println!("Removed local telemetry state files.");
            }
            Ok(())
        }
    }
}

fn remove_file_if_present(path: Option<&Path>) -> Result<bool> {
    let Some(path) = path else {
        return Ok(false);
    };
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn resolve_gate_enforces_all_five_rgpd_states() {
        let default_cfg = TelemetryConfig::default();
        assert_eq!(
            resolve_gate(&default_cfg, None),
            GateState::DisabledInConfig
        );
        assert_eq!(
            resolve_gate(&default_cfg, Some("1")),
            GateState::EnvDisabled
        );

        let no_consent = TelemetryConfig {
            enabled: true,
            consent_given: None,
        };
        assert_eq!(resolve_gate(&no_consent, None), GateState::NotConsented);

        let opted_out = TelemetryConfig {
            enabled: true,
            consent_given: Some(false),
        };
        assert_eq!(resolve_gate(&opted_out, None), GateState::OptedOut);
        assert_eq!(
            resolve_gate(&opted_out, Some("true")),
            GateState::EnvDisabled
        );

        let enabled = TelemetryConfig {
            enabled: true,
            consent_given: Some(true),
        };
        assert_eq!(resolve_gate(&enabled, None), GateState::Enabled);
        assert_eq!(resolve_gate(&enabled, Some("0")), GateState::Enabled);
        assert_eq!(resolve_gate(&enabled, Some("1")), GateState::EnvDisabled);
    }

    #[test]
    fn format_status_shows_truncated_hash_and_gate_reasons() {
        let path = Path::new("/tmp/config.toml");
        let sample_hash =
            hash_salt("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");

        let on = format_status(
            &TelemetryConfig {
                enabled: true,
                consent_given: Some(true),
            },
            None,
            true,
            Some(path),
            Some(&sample_hash),
        );
        assert!(on.contains("on (opted in, max 1 ping / 23h)"));
        assert!(on.contains("endpoint:    configured"));
        assert!(on.contains(&format!("{}...{}", &sample_hash[..8], &sample_hash[56..])));

        let no_ep = format_status(
            &TelemetryConfig {
                enabled: true,
                consent_given: Some(true),
            },
            None,
            false,
            Some(path),
            None,
        );
        assert!(no_ep.contains("no endpoint built in; no data is sent"));
        assert!(no_ep.contains("not applicable; this build has no telemetry endpoint"));
    }

    #[test]
    fn salt_persistence_and_ping_interval_behave_deterministically() {
        let dir = tempfile::tempdir().unwrap();
        let salt = dir.path().join("telemetry_salt");
        let marker = dir.path().join("telemetry_last_ping");

        assert!(read_existing_device_hash(&salt).is_none());
        let h1 = get_or_create_device_hash(&salt).unwrap();
        let h2 = get_or_create_device_hash(&salt).unwrap();
        assert_eq!(h1, h2);
        assert!(is_valid_hex_64(&h1));

        assert!(ping_due(&marker, SystemTime::now()));
        touch_marker(&marker).unwrap();
        assert!(!ping_due(&marker, SystemTime::now()));
        assert!(ping_due(
            &marker,
            SystemTime::now() + Duration::from_secs(PING_INTERVAL_SECS + 5)
        ));
    }

    fn spawn_capture_server() -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        let s = String::from_utf8_lossy(&buf);
                        if let Some(idx) = s.find("\r\n\r\n") {
                            let headers = &s[..idx];
                            let body_len = headers
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    k.eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            if buf.len() >= idx + 4 + body_len {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            let _ = stream.flush();
            String::from_utf8_lossy(&buf).into_owned()
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn send_ping_to_posts_rtk_compatible_payload_and_respects_23h_marker() {
        let dir = tempfile::tempdir().unwrap();
        let salt = dir.path().join("telemetry_salt");
        let marker = dir.path().join("telemetry_last_ping");
        let (base_url, server) = spawn_capture_server();

        let cfg = Config::default();
        let sent = send_ping_to(&base_url, Some("secret-tok"), &salt, &marker, &cfg).unwrap();
        assert!(sent);

        // Second call within 23h is skipped without touching the network.
        let sent_again = send_ping_to(&base_url, Some("secret-tok"), &salt, &marker, &cfg).unwrap();
        assert!(!sent_again);

        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST / HTTP/1.1\r\n"), "got: {raw}");
        assert!(
            raw.to_ascii_lowercase().contains("x-rtk-token: secret-tok"),
            "missing X-RTK-Token header: {raw}"
        );
        let body = raw.split_once("\r\n\r\n").unwrap().1;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json["product"], "icm");
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        assert!(is_valid_hex_64(json["device_hash"].as_str().unwrap()));
    }

    #[test]
    fn send_erasure_to_posts_to_erasure_route_with_token() {
        let (base_url, server) = spawn_capture_server();
        let hash = hash_salt("test-salt");
        send_erasure_to(&base_url, Some("tok-123"), &hash).unwrap();

        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /erasure HTTP/1.1\r\n"), "got: {raw}");
        assert!(
            raw.to_ascii_lowercase().contains("x-rtk-token: tok-123"),
            "missing X-RTK-Token header: {raw}"
        );
        let body = raw.split_once("\r\n\r\n").unwrap().1;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json["product"], "icm");
        assert_eq!(json["action"], "erasure");
        assert_eq!(json["device_hash"], hash);
    }
}
