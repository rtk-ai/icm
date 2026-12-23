//! Interactive guided setup prompts run at the end of `icm init` when
//! both stdin and stderr are interactive terminals.
//!
//! Non-TTY, CI, hook, and `--no-prompt` runs skip all prompts completely.

use std::io::{self, BufRead, IsTerminal, Write};

use anyhow::Result;

use crate::config::{self, Config};

/// Returns `true` only when guided prompts are allowed and both stdin and
/// stderr are interactive TTYs.
pub fn should_prompt(no_prompt: bool) -> bool {
    !no_prompt && io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// Parse an auto-update menu choice.
///
/// Accepts `""` (default `off`), `"1"` / `"off"`, `"2"` / `"notify"`,
/// `"3"` / `"apply"`.
pub fn parse_update_choice(input: &str) -> Option<&'static str> {
    match input.trim().to_ascii_lowercase().as_str() {
        "" | "1" | "off" => Some("off"),
        "2" | "notify" => Some("notify"),
        "3" | "apply" => Some("apply"),
        _ => None,
    }
}

/// Parse a yes/no response with a fallback default for empty input.
pub fn parse_yes_no(input: &str, default: bool) -> Option<bool> {
    match input.trim().to_ascii_lowercase().as_str() {
        "" => Some(default),
        "y" | "yes" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

fn read_prompt_line(prompt: &str) -> io::Result<Option<String>> {
    let mut stderr = io::stderr();
    write!(stderr, "{prompt}")?;
    stderr.flush()?;
    let mut line = String::new();
    let bytes = io::stdin().lock().read_line(&mut line)?;
    if bytes == 0 {
        return Ok(None);
    }
    Ok(Some(line))
}

/// Run interactive setup questions for auto-update and telemetry when in an
/// interactive terminal and `--no-prompt` was not passed.
pub fn run_guided_setup(cfg: &Config, no_prompt: bool) -> Result<()> {
    if !should_prompt(no_prompt) {
        return Ok(());
    }

    let mut stderr = io::stderr();
    writeln!(stderr)?;
    writeln!(stderr, "Guided setup (press Enter to keep safe defaults):")?;

    // 1. Auto-update preference.
    let update_prompt = "  Auto-update mode [1] off (default)  [2] notify  [3] apply: ";
    if let Ok(Some(line)) = read_prompt_line(update_prompt) {
        match parse_update_choice(&line) {
            Some(mode) => {
                let path = config::set_user_config_value("update", "auto", &format!("\"{mode}\""))?;
                writeln!(
                    stderr,
                    "  [config] [update] auto = \"{mode}\" ({})",
                    path.display()
                )?;
            }
            None => {
                writeln!(
                    stderr,
                    "  [config] unrecognized choice; keeping [update] auto unchanged"
                )?;
            }
        }
    }

    // 2. Telemetry preference (only prompt when never answered before).
    if cfg.telemetry.consent_given.is_none() {
        let telemetry_prompt = "  Enable anonymous telemetry? [y/N]: ";
        if let Ok(Some(line)) = read_prompt_line(telemetry_prompt) {
            match parse_yes_no(&line, false) {
                Some(enabled) => {
                    let val = if enabled { "true" } else { "false" };
                    let path = config::set_user_config_value("telemetry", "enabled", val)?;
                    config::set_user_config_value("telemetry", "consent_given", val)?;
                    writeln!(
                        stderr,
                        "  [config] [telemetry] enabled = {val}, consent_given = {val} ({})",
                        path.display()
                    )?;
                }
                None => {
                    writeln!(
                        stderr,
                        "  [config] unrecognized answer; keeping telemetry disabled"
                    )?;
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_update_choice_accepts_numbers_names_and_default() {
        assert_eq!(parse_update_choice(""), Some("off"));
        assert_eq!(parse_update_choice("  \n"), Some("off"));
        assert_eq!(parse_update_choice("1"), Some("off"));
        assert_eq!(parse_update_choice("off"), Some("off"));
        assert_eq!(parse_update_choice("OFF"), Some("off"));
        assert_eq!(parse_update_choice("2"), Some("notify"));
        assert_eq!(parse_update_choice("notify"), Some("notify"));
        assert_eq!(parse_update_choice("3"), Some("apply"));
        assert_eq!(parse_update_choice("APPLY"), Some("apply"));
        assert_eq!(parse_update_choice("4"), None);
        assert_eq!(parse_update_choice("auto"), None);
    }

    #[test]
    fn parse_yes_no_handles_default_and_variants() {
        assert_eq!(parse_yes_no("", false), Some(false));
        assert_eq!(parse_yes_no("   \n", true), Some(true));
        assert_eq!(parse_yes_no("y", false), Some(true));
        assert_eq!(parse_yes_no("YES", false), Some(true));
        assert_eq!(parse_yes_no("n", true), Some(false));
        assert_eq!(parse_yes_no("No\n", true), Some(false));
        assert_eq!(parse_yes_no("maybe", false), None);
    }

    #[test]
    fn should_prompt_respects_no_prompt_flag() {
        assert!(!should_prompt(true));
    }
}
