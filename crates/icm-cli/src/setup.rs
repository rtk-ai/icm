//! Interactive guided setup for `icm init`.
//!
//! When built with `tui` and invoked from an interactive terminal (both stdin
//! and stderr are TTYs and `--no-prompt` was not passed), `icm init` launches
//! a 4-step `ratatui` setup wizard inspired by `rtk-ai/rtk`:
//!
//! 1. **AI Tools** (checkbox list pre-selecting detected tools on this machine)
//! 2. **Mode & Scope** (`standard` / `hook` / `cli` / `all` / `mcp` + Global vs Per-project)
//! 3. **Local ONNX Models** (hardware-detected preset: `High` / `Balanced` / `Light` / `Keep`)
//! 4. **Auto-Update, Telemetry & Review** (apply only after explicit confirmation)
//!
//! Non-TTY, CI, hook, and `--no-prompt` runs skip all prompts completely.
//! Builds without `tui` fall back to lightweight line-based stderr/stdin prompts.

use std::collections::HashSet;
use std::io::{self, BufRead, IsTerminal, Write};

use anyhow::Result;

use crate::InitMode;
use crate::config::{self, Config};
use crate::hardware::{self, HardwareTier, ModelPreset};

/// Canonical list of AI tools supported by `icm init`, matching the exact names
/// accepted by `detect_tool` in `main.rs`.
#[cfg(feature = "tui")]
pub const ALL_INIT_TOOLS: &[(&str, &str)] = &[
    ("Claude Code", "hooks + skills + CLAUDE.md + MCP"),
    ("Codex CLI", "hooks + AGENTS.md + MCP"),
    ("Gemini", "hooks + GEMINI.md + MCP"),
    ("Copilot CLI", "hooks + copilot-instructions + MCP"),
    ("Cursor", "skills + rules + MCP"),
    ("Windsurf", "rules + MCP"),
    ("OpenCode", "plugin + skills + MCP"),
    ("Antigravity", "GEMINI.md + MCP"),
    ("Hermes", "hooks + AGENTS.md"),
    ("Factory Droid", "hooks + AGENTS.md"),
    ("Trae", "hooks + rules"),
    ("Kimi", "AGENTS.md (project)"),
    ("Mistral Vibe", "hooks + skills + MCP"),
    ("Pi", "extension + skills + AGENTS.md"),
    ("Aider", "conventions (project)"),
    ("Cline", ".clinerules + MCP"),
    ("Kilo Code", "skills + rules + MCP"),
    ("Roo Code", "skills + MCP"),
    ("Amp", "skills + MCP"),
    ("VS Code", "MCP"),
    ("Zed", "MCP"),
    ("Continue.dev", "MCP"),
    ("Amazon Q", "MCP"),
    ("Claude Desktop", "MCP (macOS)"),
];

/// Result returned when the interactive TUI setup wizard completes.
#[derive(Debug, Clone)]
pub struct WizardOutcome {
    pub selected_tools: HashSet<String>,
    pub mode: InitMode,
    pub per_project: bool,
    pub model_preset: Option<ModelPreset>,
    pub auto_update: &'static str,
    pub telemetry_enabled: Option<bool>,
}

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

/// Parse a model-preset menu choice, using `default_tier` when the user
/// presses Enter on an empty line.
///
/// Accepts `""` (hardware-recommended tier), `"1"` / `"high"`, `"2"` /
/// `"balanced"`, `"3"` / `"light"`, or `"4"` / `"skip"` / `"keep"` (`None`
/// inside `Some(None)` = skip without modifying `config.toml`).
pub fn parse_model_preset_choice(
    input: &str,
    default_tier: HardwareTier,
) -> Option<Option<ModelPreset>> {
    match input.trim().to_ascii_lowercase().as_str() {
        "" => Some(Some(default_tier.preset())),
        "1" | "high" | "gpu" => Some(Some(HardwareTier::High.preset())),
        "2" | "balanced" | "medium" | "cpu" => Some(Some(HardwareTier::Balanced.preset())),
        "3" | "light" | "fast" => Some(Some(HardwareTier::Light.preset())),
        "4" | "skip" | "keep" | "none" => Some(None),
        _ => None,
    }
}

/// Apply a [`ModelPreset`] to the user's `config.toml` (embedding, local
/// reranker, and ONNX extractive compressor).
pub fn apply_model_preset(preset: ModelPreset) -> Result<std::path::PathBuf> {
    let emb_val = toml::Value::String(preset.embedding_model_id.to_string()).to_string();
    let path = config::set_user_config_value("embeddings", "model", &emb_val)?;
    let _ = config::set_user_config_value("embeddings", "enabled", "true")?;
    let rerank_val = toml::Value::String(format!("local:{}", preset.reranker_alias)).to_string();
    let _ = config::set_user_config_value("recall", "reranker", &rerank_val)?;
    let comp_val = toml::Value::String(format!("onnx:{}", preset.compressor_alias)).to_string();
    let _ = config::set_user_config_value("compression", "mode", &comp_val)?;
    Ok(path)
}

/// Apply the config preferences chosen in the interactive wizard (`config.toml`).
pub fn apply_wizard_config(outcome: &WizardOutcome) -> Result<()> {
    if let Some(preset) = outcome.model_preset {
        let path = apply_model_preset(preset)?;
        println!(
            "[config] models preset {} ({}, {}, {}) -> {}",
            preset.tier.label(),
            preset.embedding_alias,
            preset.reranker_alias,
            preset.compressor_alias,
            path.display()
        );
    }
    let path =
        config::set_user_config_value("update", "auto", &format!("\"{}\"", outcome.auto_update))?;
    println!(
        "[config] [update] auto = \"{}\" -> {}",
        outcome.auto_update,
        path.display()
    );
    if let Some(enabled) = outcome.telemetry_enabled {
        let val = if enabled { "true" } else { "false" };
        let path = config::set_user_config_value("telemetry", "enabled", val)?;
        config::set_user_config_value("telemetry", "consent_given", val)?;
        println!(
            "[config] [telemetry] enabled = {val}, consent_given = {val} -> {}",
            path.display()
        );
    }
    Ok(())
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

/// Fallback line-based interactive setup questions used when built without the
/// `tui` feature.
#[allow(dead_code)] // Used when compiled without `--features tui`.
pub fn run_guided_setup(cfg: &Config, no_prompt: bool) -> Result<()> {
    if !should_prompt(no_prompt) {
        return Ok(());
    }

    let mut stderr = io::stderr();
    writeln!(stderr)?;
    writeln!(stderr, "Guided setup (press Enter to keep safe defaults):")?;

    // 1. Hardware detection & local ONNX model preset.
    let hw = hardware::detect_hardware();
    let rec = hw.recommended_preset();
    writeln!(stderr, "  Detected hardware: {}", hw.summary())?;
    writeln!(
        stderr,
        "  Recommended models ({}): embed={}, reranker={}, compressor={} ({})",
        hw.tier.label(),
        rec.embedding_alias,
        rec.reranker_alias,
        rec.compressor_alias,
        rec.approx_total_size
    )?;
    let tag = |t: HardwareTier| if t == hw.tier { " (recommended)" } else { "" };
    let models_prompt = format!(
        "  Local models preset [1] High{}  [2] Balanced{}  [3] Light{}  [4] Keep current: ",
        tag(HardwareTier::High),
        tag(HardwareTier::Balanced),
        tag(HardwareTier::Light)
    );
    if let Ok(Some(line)) = read_prompt_line(&models_prompt) {
        match parse_model_preset_choice(&line, hw.tier) {
            Some(Some(preset)) => {
                let path = apply_model_preset(preset)?;
                writeln!(
                    stderr,
                    "  [config] models preset {} ({}, {}, {}) written to {}",
                    preset.tier.label(),
                    preset.embedding_alias,
                    preset.reranker_alias,
                    preset.compressor_alias,
                    path.display()
                )?;
                writeln!(
                    stderr,
                    "  [tip] run `icm models --tui` to download, compare, or benchmark local models"
                )?;
            }
            Some(None) => {
                writeln!(stderr, "  [config] keeping current model configuration")?;
            }
            None => {
                writeln!(
                    stderr,
                    "  [config] unrecognized choice; keeping current model configuration"
                )?;
            }
        }
    }

    // 2. Auto-update preference.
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

    // 3. Telemetry preference (only prompt when never answered before).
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

// ---------------------------------------------------------------------------
// Interactive 4-step Setup Wizard TUI (`#[cfg(feature = "tui")]`)
// ---------------------------------------------------------------------------

#[cfg(feature = "tui")]
pub(crate) mod wizard_tui {
    use std::collections::HashSet;
    use std::io;
    use std::time::Duration;

    use anyhow::Result;
    use crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    };
    use ratatui::{
        Frame, Terminal,
        layout::{Constraint, Direction, Layout, Rect},
        prelude::CrosstermBackend,
        style::{Color, Modifier, Style},
        text::{Line, Span},
        widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    };

    use super::{ALL_INIT_TOOLS, WizardOutcome};
    use crate::InitMode;
    use crate::config::Config;
    use crate::hardware::{self, DetectedHardware, HardwareTier, ModelPreset};

    /// Wizard steps in order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WizardStep {
        Tools,
        ModeAndScope,
        Models,
        Review,
    }

    impl WizardStep {
        pub fn index(self) -> usize {
            match self {
                Self::Tools => 0,
                Self::ModeAndScope => 1,
                Self::Models => 2,
                Self::Review => 3,
            }
        }

        pub fn next(self) -> Option<Self> {
            match self {
                Self::Tools => Some(Self::ModeAndScope),
                Self::ModeAndScope => Some(Self::Models),
                Self::Models => Some(Self::Review),
                Self::Review => None,
            }
        }

        pub fn prev(self) -> Option<Self> {
            match self {
                Self::Tools => None,
                Self::ModeAndScope => Some(Self::Tools),
                Self::Models => Some(Self::ModeAndScope),
                Self::Review => Some(Self::Models),
            }
        }
    }

    #[derive(Debug, Clone)]
    pub struct ToolRow {
        pub name: &'static str,
        pub capability: &'static str,
        pub detected: bool,
        pub selected: bool,
    }

    const MODE_CHOICES: &[(InitMode, &str, &str)] = &[
        (
            InitMode::Standard,
            "standard",
            "CLI instructions + skills + hooks (recommended, no MCP server)",
        ),
        (InitMode::Hook, "hook", "Register hooks only"),
        (InitMode::Cli, "cli", "Write instruction blocks only"),
        (
            InitMode::All,
            "all",
            "Everything including MCP server registration",
        ),
        (InitMode::Mcp, "mcp", "MCP server registration only"),
    ];

    const UPDATE_CHOICES: &[(&str, &str)] = &[
        ("off", "Never check automatically (safe default)"),
        ("notify", "Check in background once/24h and print a notice"),
        ("apply", "Check and install verified updates automatically"),
    ];

    /// Pure state machine driving the 4-step `icm init` setup wizard.
    pub struct SetupWizardState {
        pub step: WizardStep,
        pub tools: Vec<ToolRow>,
        pub tools_state: ListState,
        pub mode_idx: usize,
        pub per_project: bool,
        pub hardware: DetectedHardware,
        /// 0 = High, 1 = Balanced, 2 = Light, 3 = Keep current.
        pub preset_idx: usize,
        /// 0 = off, 1 = notify, 2 = apply.
        pub update_idx: usize,
        pub telemetry_enabled: bool,
        pub telemetry_touched: bool,
        pub cancelled: bool,
        pub confirmed: bool,
    }

    impl SetupWizardState {
        pub fn new(
            detected_map: &HashSet<&'static str>,
            initial_mode: InitMode,
            initial_per_project: bool,
            cfg: &Config,
            hardware: DetectedHardware,
        ) -> Self {
            // Sort detected tools first so the user sees their installed AI
            // tools immediately at the top, pre-checked.
            let mut tools: Vec<ToolRow> = ALL_INIT_TOOLS
                .iter()
                .map(|&(name, capability)| {
                    let detected = detected_map.contains(name);
                    ToolRow {
                        name,
                        capability,
                        detected,
                        selected: detected,
                    }
                })
                .collect();
            tools.sort_by_key(|t| !t.detected);

            let mut tools_state = ListState::default();
            if !tools.is_empty() {
                tools_state.select(Some(0));
            }

            let mode_idx = MODE_CHOICES
                .iter()
                .position(|(m, _, _)| {
                    std::mem::discriminant(m) == std::mem::discriminant(&initial_mode)
                })
                .unwrap_or(0);

            let preset_idx = match hardware.tier {
                HardwareTier::High => 0,
                HardwareTier::Balanced => 1,
                HardwareTier::Light => 2,
            };

            let update_idx = match cfg.update.auto.trim().to_ascii_lowercase().as_str() {
                "notify" => 1,
                "apply" => 2,
                _ => 0,
            };

            Self {
                step: WizardStep::Tools,
                tools,
                tools_state,
                mode_idx,
                per_project: initial_per_project,
                hardware,
                preset_idx,
                update_idx,
                telemetry_enabled: cfg.telemetry.enabled
                    && cfg.telemetry.consent_given == Some(true),
                telemetry_touched: cfg.telemetry.consent_given.is_none(),
                cancelled: false,
                confirmed: false,
            }
        }

        pub fn selected_tool_count(&self) -> usize {
            self.tools.iter().filter(|t| t.selected).count()
        }

        pub fn selected_preset(&self) -> Option<ModelPreset> {
            match self.preset_idx {
                0 => Some(hardware::PRESET_HIGH),
                1 => Some(hardware::PRESET_BALANCED),
                2 => Some(hardware::PRESET_LIGHT),
                _ => None,
            }
        }

        pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
            if matches!(code, KeyCode::Esc | KeyCode::Char('q'))
                || (code == KeyCode::Char('c') && modifiers.contains(KeyModifiers::CONTROL))
            {
                self.cancelled = true;
                return;
            }

            match self.step {
                WizardStep::Tools => match code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        let len = self.tools.len();
                        if len > 0 {
                            let next = self
                                .tools_state
                                .selected()
                                .map_or(0, |i| (i + 1).min(len - 1));
                            self.tools_state.select(Some(next));
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        let prev = self
                            .tools_state
                            .selected()
                            .map_or(0, |i| i.saturating_sub(1));
                        self.tools_state.select(Some(prev));
                    }
                    KeyCode::Char(' ') => {
                        if let Some(i) = self.tools_state.selected()
                            && let Some(row) = self.tools.get_mut(i)
                        {
                            row.selected = !row.selected;
                        }
                    }
                    KeyCode::Char('a') => {
                        let all_selected = self.tools.iter().all(|t| t.selected);
                        for row in &mut self.tools {
                            row.selected = !all_selected;
                        }
                    }
                    KeyCode::Char('d') => {
                        for row in &mut self.tools {
                            row.selected = row.detected;
                        }
                    }
                    KeyCode::Enter | KeyCode::Right => {
                        if let Some(next) = self.step.next() {
                            self.step = next;
                        }
                    }
                    _ => {}
                },
                WizardStep::ModeAndScope => match code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.mode_idx = (self.mode_idx + 1).min(MODE_CHOICES.len() - 1);
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.mode_idx = self.mode_idx.saturating_sub(1);
                    }
                    KeyCode::Char(' ') | KeyCode::Char('s') => {
                        self.per_project = !self.per_project;
                    }
                    KeyCode::Backspace | KeyCode::Left => {
                        if let Some(prev) = self.step.prev() {
                            self.step = prev;
                        }
                    }
                    KeyCode::Enter | KeyCode::Right => {
                        if let Some(next) = self.step.next() {
                            self.step = next;
                        }
                    }
                    _ => {}
                },
                WizardStep::Models => match code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.preset_idx = (self.preset_idx + 1).min(3);
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.preset_idx = self.preset_idx.saturating_sub(1);
                    }
                    KeyCode::Char('1') => self.preset_idx = 0,
                    KeyCode::Char('2') => self.preset_idx = 1,
                    KeyCode::Char('3') => self.preset_idx = 2,
                    KeyCode::Char('4') => self.preset_idx = 3,
                    KeyCode::Backspace | KeyCode::Left => {
                        if let Some(prev) = self.step.prev() {
                            self.step = prev;
                        }
                    }
                    KeyCode::Enter | KeyCode::Right => {
                        if let Some(next) = self.step.next() {
                            self.step = next;
                        }
                    }
                    _ => {}
                },
                WizardStep::Review => match code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.update_idx = (self.update_idx + 1).min(UPDATE_CHOICES.len() - 1);
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.update_idx = self.update_idx.saturating_sub(1);
                    }
                    KeyCode::Char('1') => self.update_idx = 0,
                    KeyCode::Char('2') => self.update_idx = 1,
                    KeyCode::Char('3') => self.update_idx = 2,
                    KeyCode::Char(' ') | KeyCode::Char('t') => {
                        self.telemetry_enabled = !self.telemetry_enabled;
                        self.telemetry_touched = true;
                    }
                    KeyCode::Backspace | KeyCode::Left => {
                        if let Some(prev) = self.step.prev() {
                            self.step = prev;
                        }
                    }
                    KeyCode::Enter => {
                        self.confirmed = true;
                    }
                    _ => {}
                },
            }
        }

        pub fn into_outcome(self) -> WizardOutcome {
            let selected_tools: HashSet<String> = self
                .tools
                .iter()
                .filter(|t| t.selected)
                .map(|t| t.name.to_string())
                .collect();
            let mode = MODE_CHOICES
                .get(self.mode_idx)
                .map(|(m, _, _)| m.clone())
                .unwrap_or(InitMode::Standard);
            let auto_update = UPDATE_CHOICES
                .get(self.update_idx)
                .map(|(k, _)| *k)
                .unwrap_or("off");
            let telemetry_enabled = self.telemetry_touched.then_some(self.telemetry_enabled);
            WizardOutcome {
                selected_tools,
                mode,
                per_project: self.per_project,
                model_preset: self.selected_preset(),
                auto_update,
                telemetry_enabled,
            }
        }
    }

    pub fn draw_wizard(f: &mut Frame, state: &mut SetupWizardState) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Stepper header
                Constraint::Min(8),    // Step body
                Constraint::Length(1), // Footer help bar
            ])
            .split(f.area());

        // 1. Stepper header
        let labels = [
            "1. AI Tools",
            "2. Mode & Scope",
            "3. Local Models",
            "4. Review & Apply",
        ];
        let mut step_spans: Vec<Span> = vec![Span::raw(" ")];
        for (i, label) in labels.iter().enumerate() {
            if i > 0 {
                step_spans.push(Span::styled("  →  ", Style::default().fg(Color::DarkGray)));
            }
            let style = if i == state.step.index() {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else if i < state.step.index() {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            step_spans.push(Span::styled(*label, style));
        }
        let header = Paragraph::new(Line::from(step_spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" ICM Setup Wizard v{} ", env!("CARGO_PKG_VERSION"))),
        );
        f.render_widget(header, chunks[0]);

        // 2. Step body
        match state.step {
            WizardStep::Tools => draw_step_tools(f, state, chunks[1]),
            WizardStep::ModeAndScope => draw_step_mode(f, state, chunks[1]),
            WizardStep::Models => draw_step_models(f, state, chunks[1]),
            WizardStep::Review => draw_step_review(f, state, chunks[1]),
        }

        // 3. Footer help bar
        let help = match state.step {
            WizardStep::Tools => {
                " ↑/↓: move | Space: toggle | a: toggle all | d: detected only | Enter: next | q/Esc: cancel"
            }
            WizardStep::ModeAndScope => {
                " ↑/↓: pick mode | Space/s: toggle per-project | ←/Bksp: back | Enter: next | q/Esc: cancel"
            }
            WizardStep::Models => {
                " ↑/↓ or 1-4: pick model preset | ←/Bksp: back | Enter: next | q/Esc: cancel"
            }
            WizardStep::Review => {
                " ↑/↓ or 1-3: auto-update | Space/t: toggle telemetry | ←/Bksp: back | Enter: APPLY | q/Esc: cancel"
            }
        };
        f.render_widget(
            Paragraph::new(help).style(Style::default().fg(Color::DarkGray).bg(Color::Black)),
            chunks[2],
        );
    }

    fn draw_step_tools(f: &mut Frame, state: &mut SetupWizardState, area: Rect) {
        let items: Vec<ListItem> = state
            .tools
            .iter()
            .map(|row| {
                let box_span = if row.selected {
                    Span::styled(
                        "[x] ",
                        Style::default()
                            .fg(Color::Green)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::styled("[ ] ", Style::default().fg(Color::DarkGray))
                };
                let badge = if row.detected {
                    Span::styled(" detected ", Style::default().fg(Color::Green))
                } else {
                    Span::styled("          ", Style::default().fg(Color::DarkGray))
                };
                ListItem::new(Line::from(vec![
                    Span::raw(" "),
                    box_span,
                    Span::styled(
                        format!("{:<16}", row.name),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    badge,
                    Span::styled(
                        format!("  {}", row.capability),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]))
            })
            .collect();

        let title = format!(
            " Select AI tools to configure ({}/{} selected) ",
            state.selected_tool_count(),
            state.tools.len()
        );
        let list = List::new(items)
            .block(Block::default().borders(Borders::ALL).title(title))
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");
        f.render_stateful_widget(list, area, &mut state.tools_state);
    }

    fn draw_step_mode(f: &mut Frame, state: &SetupWizardState, area: Rect) {
        let mut lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                " Integration mode:",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
        ];
        for (i, &(_, name, desc)) in MODE_CHOICES.iter().enumerate() {
            let active = i == state.mode_idx;
            let radio = if active { "●" } else { "○" };
            let style = if active {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            lines.push(Line::from(vec![
                Span::styled(format!("  {radio} {name:<10}"), style),
                Span::styled(format!("  {desc}"), Style::default().fg(Color::DarkGray)),
            ]));
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " Project scope (Space or `s` to toggle):",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
        let scope_box = if state.per_project { "[x]" } else { "[ ]" };
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {scope_box} Per-project mode "),
                Style::default()
                    .fg(if state.per_project {
                        Color::Cyan
                    } else {
                        Color::White
                    })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "(also write cwd instruction files & create local .icm/ DB)",
                Style::default().fg(Color::DarkGray),
            ),
        ]));

        let para = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Integration Mode & Scope "),
        );
        f.render_widget(para, area);
    }

    fn draw_step_models(f: &mut Frame, state: &SetupWizardState, area: Rect) {
        let presets = [
            (Some(hardware::PRESET_HIGH), "1", HardwareTier::High),
            (Some(hardware::PRESET_BALANCED), "2", HardwareTier::Balanced),
            (Some(hardware::PRESET_LIGHT), "3", HardwareTier::Light),
        ];

        let mut lines = vec![
            Line::from(""),
            Line::from(vec![
                Span::styled(" Detected hardware: ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    state.hardware.summary(),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                " Local ONNX models preset (Embeddings + Reranker + Compressor):",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
        ];

        for (idx, (preset_opt, num, tier)) in presets.iter().enumerate() {
            let Some(preset) = preset_opt else { continue };
            let active = state.preset_idx == idx;
            let rec = *tier == state.hardware.tier;
            let radio = if active { "●" } else { "○" };
            let style = if active {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let mut row = vec![
                Span::styled(format!("  {radio} [{num}] {}", preset.label), style),
                Span::styled(
                    format!("  ({})", preset.approx_total_size),
                    Style::default().fg(Color::DarkGray),
                ),
            ];
            if rec {
                row.push(Span::styled(
                    "  ✦ recommended",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            lines.push(Line::from(row));
            lines.push(Line::from(Span::styled(
                format!(
                    "        embed: {}  |  reranker: {}  |  compressor: {}",
                    preset.embedding_alias, preset.reranker_alias, preset.compressor_alias
                ),
                Style::default().fg(Color::DarkGray),
            )));
        }

        let keep_active = state.preset_idx == 3;
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!(
                "  {} [4] Keep current config.toml model settings",
                if keep_active { "●" } else { "○" }
            ),
            if keep_active {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            },
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  Tip: models download lazily on first use, or anytime via `icm models --tui`.",
            Style::default().fg(Color::DarkGray),
        )));

        let para = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Local ONNX Models "),
        );
        f.render_widget(para, area);
    }

    fn draw_step_review(f: &mut Frame, state: &SetupWizardState, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(11), Constraint::Min(6)])
            .split(area);

        // Top: Auto-update & Telemetry controls
        let mut ctrl = vec![Line::from(Span::styled(
            " Auto-update (↑/↓ or 1-3):",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ))];
        for (i, &(name, desc)) in UPDATE_CHOICES.iter().enumerate() {
            let active = i == state.update_idx;
            let radio = if active { "●" } else { "○" };
            ctrl.push(Line::from(vec![
                Span::styled(
                    format!("  {radio} [{}] {name:<8}", i + 1),
                    if active {
                        Style::default()
                            .fg(Color::Green)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                    },
                ),
                Span::styled(format!("  {desc}"), Style::default().fg(Color::DarkGray)),
            ]));
        }
        ctrl.push(Line::from(""));
        ctrl.push(Line::from(Span::styled(
            " Anonymous telemetry (Space or `t` to toggle, GDPR opt-in):",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        let tel_box = if state.telemetry_enabled {
            "[x]"
        } else {
            "[ ]"
        };
        ctrl.push(Line::from(vec![
            Span::styled(
                format!("  {tel_box} Enable anonymous usage ping "),
                Style::default()
                    .fg(if state.telemetry_enabled {
                        Color::Green
                    } else {
                        Color::White
                    })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "(max 1/23h, zero prompts/memories/paths, `icm telemetry forget` anytime)",
                Style::default().fg(Color::DarkGray),
            ),
        ]));
        f.render_widget(
            Paragraph::new(ctrl).wrap(Wrap { trim: true }).block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Preferences "),
            ),
            chunks[0],
        );

        // Bottom: Summary of what will be applied
        let picked_names: Vec<&str> = state
            .tools
            .iter()
            .filter(|t| t.selected)
            .map(|t| t.name)
            .collect();
        let tools_summary = if picked_names.is_empty() {
            "(none — config.toml only)".to_string()
        } else {
            picked_names.join(", ")
        };
        let mode_label = MODE_CHOICES
            .get(state.mode_idx)
            .map(|(_, name, _)| *name)
            .unwrap_or("standard");
        let preset_summary = match state.selected_preset() {
            Some(p) => format!(
                "{} ({}, {}, {})",
                p.tier.label(),
                p.embedding_alias,
                p.reranker_alias,
                p.compressor_alias
            ),
            None => "keep current".to_string(),
        };
        let update_label = UPDATE_CHOICES
            .get(state.update_idx)
            .map(|(k, _)| *k)
            .unwrap_or("off");
        let scope_label = if state.per_project {
            "global + per-project (.icm/)"
        } else {
            "global"
        };

        let summary = vec![
            Line::from(vec![
                Span::styled(" AI tools:    ", Style::default().fg(Color::DarkGray)),
                Span::styled(tools_summary, Style::default().fg(Color::White)),
            ]),
            Line::from(vec![
                Span::styled(" Mode/scope:  ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    format!("{mode_label} ({scope_label})"),
                    Style::default().fg(Color::Cyan),
                ),
            ]),
            Line::from(vec![
                Span::styled(" Models:      ", Style::default().fg(Color::DarkGray)),
                Span::styled(preset_summary, Style::default().fg(Color::Green)),
            ]),
            Line::from(vec![
                Span::styled(" Update/Tel:  ", Style::default().fg(Color::DarkGray)),
                Span::raw(format!(
                    "auto-update={update_label}, telemetry={}",
                    if state.telemetry_enabled { "on" } else { "off" }
                )),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                " Press Enter to apply configuration, or Esc/q to cancel.",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
        ];
        f.render_widget(
            Paragraph::new(summary).wrap(Wrap { trim: true }).block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Review & Confirm "),
            ),
            chunks[1],
        );
    }

    fn restore_terminal() {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }

    struct TerminalRestoreGuard;

    impl Drop for TerminalRestoreGuard {
        fn drop(&mut self) {
            restore_terminal();
        }
    }

    /// Launch the interactive 4-step TUI setup wizard. Returns `Ok(None)` if
    /// the user cancelled without applying changes.
    pub fn run_setup_wizard_tui(
        detected_tools: &HashSet<&'static str>,
        initial_mode: InitMode,
        initial_per_project: bool,
        cfg: &Config,
    ) -> Result<Option<WizardOutcome>> {
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous_hook(info);
        }));

        enable_raw_mode()?;
        let _guard = TerminalRestoreGuard;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;

        let hw = hardware::detect_hardware();
        let mut state =
            SetupWizardState::new(detected_tools, initial_mode, initial_per_project, cfg, hw);

        loop {
            terminal.draw(|f| draw_wizard(f, &mut state))?;

            if event::poll(Duration::from_millis(200))?
                && let Event::Key(key) = event::read()?
            {
                if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                    continue;
                }
                state.handle_key(key.code, key.modifiers);
                if state.cancelled {
                    return Ok(None);
                }
                if state.confirmed {
                    return Ok(Some(state.into_outcome()));
                }
            }
        }
    }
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

    #[test]
    fn parse_model_preset_choice_defaults_to_detected_tier_and_supports_skip() {
        assert_eq!(
            parse_model_preset_choice("", HardwareTier::High),
            Some(Some(hardware::PRESET_HIGH))
        );
        assert_eq!(
            parse_model_preset_choice("  \n", HardwareTier::Balanced),
            Some(Some(hardware::PRESET_BALANCED))
        );
        assert_eq!(
            parse_model_preset_choice("", HardwareTier::Light),
            Some(Some(hardware::PRESET_LIGHT))
        );
        assert_eq!(
            parse_model_preset_choice("1", HardwareTier::Light),
            Some(Some(hardware::PRESET_HIGH))
        );
        assert_eq!(
            parse_model_preset_choice("balanced", HardwareTier::High),
            Some(Some(hardware::PRESET_BALANCED))
        );
        assert_eq!(
            parse_model_preset_choice("3", HardwareTier::High),
            Some(Some(hardware::PRESET_LIGHT))
        );
        assert_eq!(
            parse_model_preset_choice("4", HardwareTier::High),
            Some(None)
        );
        assert_eq!(
            parse_model_preset_choice("skip", HardwareTier::High),
            Some(None)
        );
        assert_eq!(
            parse_model_preset_choice("invalid", HardwareTier::High),
            None
        );
    }

    #[cfg(feature = "tui")]
    #[test]
    fn setup_wizard_state_machine_walks_all_steps_and_renders_cleanly() {
        use crossterm::event::{KeyCode, KeyModifiers};
        use ratatui::{Terminal, backend::TestBackend};

        use wizard_tui::{SetupWizardState, WizardStep, draw_wizard};

        let mut detected = HashSet::new();
        detected.insert("Claude Code");
        detected.insert("Codex CLI");

        let hw = hardware::DetectedHardware {
            os: "macOS",
            arch: "aarch64",
            cpu_cores: 12,
            ram_gb: Some(24),
            gpu: hardware::GpuKind::AppleSilicon {
                chip: "Apple M3 Pro".into(),
            },
            tier: HardwareTier::High,
        };

        let mut state =
            SetupWizardState::new(&detected, InitMode::Standard, false, &Config::default(), hw);
        assert_eq!(state.step, WizardStep::Tools);
        assert_eq!(state.selected_tool_count(), 2);
        assert_eq!(state.preset_idx, 0); // High pre-selected for M3 Pro 24GB

        // Render every step on both normal and tiny terminals (zero panics).
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut tiny = Terminal::new(TestBackend::new(30, 10)).unwrap();

        // Step 1: toggle first tool off then back on, advance to Step 2.
        term.draw(|f| draw_wizard(f, &mut state)).unwrap();
        tiny.draw(|f| draw_wizard(f, &mut state)).unwrap();
        state.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert_eq!(state.selected_tool_count(), 1);
        state.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert_eq!(state.selected_tool_count(), 2);
        state.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(state.step, WizardStep::ModeAndScope);

        // Step 2: move to `hook` mode and toggle per_project.
        term.draw(|f| draw_wizard(f, &mut state)).unwrap();
        state.handle_key(KeyCode::Down, KeyModifiers::NONE);
        state.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert!(state.per_project);
        state.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(state.step, WizardStep::Models);

        // Step 3: pick Balanced (2), go back and forward to verify back-nav.
        term.draw(|f| draw_wizard(f, &mut state)).unwrap();
        state.handle_key(KeyCode::Char('2'), KeyModifiers::NONE);
        assert_eq!(state.selected_preset(), Some(hardware::PRESET_BALANCED));
        state.handle_key(KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(state.step, WizardStep::ModeAndScope);
        state.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        state.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(state.step, WizardStep::Review);

        // Step 4: select notify (2), toggle telemetry on, confirm!
        term.draw(|f| draw_wizard(f, &mut state)).unwrap();
        tiny.draw(|f| draw_wizard(f, &mut state)).unwrap();
        state.handle_key(KeyCode::Char('2'), KeyModifiers::NONE);
        state.handle_key(KeyCode::Char('t'), KeyModifiers::NONE);
        state.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(state.confirmed);

        let outcome = state.into_outcome();
        assert!(outcome.selected_tools.contains("Claude Code"));
        assert!(outcome.selected_tools.contains("Codex CLI"));
        assert!(matches!(outcome.mode, InitMode::Hook));
        assert!(outcome.per_project);
        assert_eq!(outcome.model_preset, Some(hardware::PRESET_BALANCED));
        assert_eq!(outcome.auto_update, "notify");
        assert_eq!(outcome.telemetry_enabled, Some(true));
    }
}
