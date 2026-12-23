//! Privacy-first telemetry controls (`icm telemetry ...`).
//!
//! Mirrors `rtk-ai/rtk`'s `telemetry_cmd.rs` design:
//! - Opt-in only (off by default, `consent_given = None`).
//! - Hard env kill-switch: `ICM_TELEMETRY_DISABLED=1`.
//! - No telemetry endpoint is built in and no network calls are made here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;

use crate::config::{self, TelemetryConfig};

/// Environment variable that unconditionally disables telemetry.
pub const ENV_DISABLED: &str = "ICM_TELEMETRY_DISABLED";

/// Subcommands for `icm telemetry`.
#[derive(Subcommand, Debug, Clone, Copy)]
pub enum TelemetryAction {
    /// Show current telemetry status, consent state, and env override
    Status,
    /// Opt in to anonymous telemetry (sets enabled = true, consent_given = true)
    Enable,
    /// Opt out of anonymous telemetry (sets enabled = false, consent_given = false)
    Disable,
    /// Reset consent to off and remove any local telemetry state file
    Forget,
}

/// Effective telemetry gate state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateState {
    EnvDisabled,
    OptedOut,
    DisabledInConfig,
    Enabled,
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
    } else if !cfg.enabled {
        GateState::DisabledInConfig
    } else {
        GateState::Enabled
    }
}

/// Local telemetry state file path (removed by `icm telemetry forget`).
pub fn telemetry_state_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "icm", "icm")
        .map(|dirs| dirs.data_local_dir().join("telemetry_state.json"))
}

/// Format human-readable telemetry status without touching the network or disk.
pub fn format_status(
    cfg: &TelemetryConfig,
    env_disabled: Option<&str>,
    endpoint_configured: bool,
    config_path: Option<&Path>,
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
        GateState::DisabledInConfig => "off (disabled in config)",
        GateState::Enabled => {
            if endpoint_configured {
                "on (opted in)"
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
    let config_str = config_path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "none".to_string());

    format!(
        "Telemetry status\n\
         \x20 effective: {gate_str}\n\
         \x20 enabled:   {enabled_str}\n\
         \x20 consent:   {consent_str}\n\
         \x20 env:       {env_str}\n\
         \x20 endpoint:  {endpoint_str}\n\
         \x20 config:    {config_str}\n"
    )
}

/// Dispatch `icm telemetry <action>`.
pub fn run(action: TelemetryAction, cfg: &TelemetryConfig) -> Result<()> {
    match action {
        TelemetryAction::Status => {
            let env_val = std::env::var(ENV_DISABLED).ok();
            let config_path = config::user_config_path();
            print!(
                "{}",
                format_status(cfg, env_val.as_deref(), false, config_path.as_deref())
            );
            Ok(())
        }
        TelemetryAction::Enable => {
            let path = config::set_user_config_value("telemetry", "enabled", "true")?;
            config::set_user_config_value("telemetry", "consent_given", "true")?;
            println!("Telemetry enabled in {}.", path.display());
            println!("Note: no telemetry endpoint is built into this build; no data is sent.");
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
            let removed = remove_state_file_if_present(telemetry_state_path().as_deref())?;
            println!("Telemetry reset to off in {}.", path.display());
            if removed {
                println!("Removed local telemetry state file.");
            }
            Ok(())
        }
    }
}

fn remove_state_file_if_present(path: Option<&Path>) -> Result<bool> {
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
    use super::*;

    #[test]
    fn resolve_gate_covers_all_states() {
        let default_cfg = TelemetryConfig::default();
        assert_eq!(
            resolve_gate(&default_cfg, None),
            GateState::DisabledInConfig
        );
        assert_eq!(
            resolve_gate(&default_cfg, Some("1")),
            GateState::EnvDisabled
        );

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
    fn format_status_reflects_each_gate_state() {
        let path = Path::new("/tmp/config.toml");

        let env_disabled = format_status(
            &TelemetryConfig {
                enabled: true,
                consent_given: Some(true),
            },
            Some("1"),
            false,
            Some(path),
        );
        assert!(env_disabled.contains("disabled by ICM_TELEMETRY_DISABLED"));
        assert!(env_disabled.contains("no telemetry endpoint is built in"));

        let opted_out = format_status(
            &TelemetryConfig {
                enabled: false,
                consent_given: Some(false),
            },
            None,
            false,
            Some(path),
        );
        assert!(opted_out.contains("off (opted out)"));
        assert!(opted_out.contains("opted out (false)"));

        let disabled_cfg = format_status(&TelemetryConfig::default(), None, false, Some(path));
        assert!(disabled_cfg.contains("off (disabled in config)"));
        assert!(disabled_cfg.contains("not prompted (unset)"));

        let enabled_no_endpoint = format_status(
            &TelemetryConfig {
                enabled: true,
                consent_given: Some(true),
            },
            None,
            false,
            Some(path),
        );
        assert!(enabled_no_endpoint.contains("enabled:   true"));
        assert!(enabled_no_endpoint.contains("opted in (true)"));
        assert!(enabled_no_endpoint.contains("no endpoint built in; no data is sent"));

        let enabled_with_endpoint = format_status(
            &TelemetryConfig {
                enabled: true,
                consent_given: Some(true),
            },
            None,
            true,
            Some(path),
        );
        assert!(enabled_with_endpoint.contains("on (opted in)"));
        assert!(enabled_with_endpoint.contains("endpoint:  configured"));
    }

    #[test]
    fn remove_state_file_handles_missing_and_existing() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("telemetry_state.json");
        assert!(!remove_state_file_if_present(Some(&state)).unwrap());
        std::fs::write(&state, "{}").unwrap();
        assert!(remove_state_file_if_present(Some(&state)).unwrap());
        assert!(!state.exists());
    }
}
