//! Interactive TUI dashboard for ICM metrics and memory browsing.

// Rust 1.95 promoted collapsible_if and collapsible_match to hard errors
// under -D warnings. Collapsing the affected sites here would require Rust
// 2024 let-chains, but this crate is on edition 2021 — suppress instead.
#![allow(clippy::collapsible_if, clippy::collapsible_match)]

use std::io;
use std::time::{Duration, Instant};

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
    widgets::{
        Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState,
        Tabs, Wrap,
        canvas::{Canvas, Line as CanvasLine, Points},
    },
};

use crate::graph_layout::compute_force_layout;

use icm_core::{
    Embedder, FeedbackStore, Importance, MemoirStore, Memory, MemoryStore, StoreStats, TopicHealth,
    format_local,
};
use icm_store::Store;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Tab indices
const TAB_OVERVIEW: usize = 0;
const TAB_TOPICS: usize = 1;
const TAB_MEMORIES: usize = 2;
const TAB_HEALTH: usize = 3;
const TAB_MEMOIRS: usize = 4;
const TAB_GRAPH: usize = 5;
const TAB_MODELS: usize = 6;
const TAB_COUNT: usize = 7;

/// Most nodes the Graph tab lays out and draws. The layout is O(n^2) and
/// runs on the UI thread (measured: 300 nodes ~50ms, 3300 ~4s, 12500 ~50s
/// of frozen terminal), and a braille canvas a few hundred cells wide
/// can't show more than a few hundred distinct points anyway. Past this
/// the tab shows the highest-weight memories and says so in its title.
const GRAPH_MAX_NODES: usize = 500;

/// Confirmation dialog state
#[derive(Clone)]
enum Confirm {
    None,
    DeleteMemory { id: String, summary: String },
    ConsolidateTopic { topic: String },
    PruneStale,
    DecayAll,
    RemoveModel { alias: String, repo_id: String },
}

/// Status message with auto-clear
struct StatusMsg {
    text: String,
    style: Style,
    expires: Instant,
}

/// Application state
struct App<'a> {
    tab: usize,
    quit: bool,
    stats: StoreStats,
    topics: Vec<(String, usize)>,
    topic_state: ListState,
    memories: Vec<Memory>,
    memory_state: ListState,
    memory_scroll: u16,
    health: Vec<TopicHealth>,
    health_state: TableState,
    memoirs: Vec<(String, String, usize, usize)>,
    memoir_state: TableState,
    db_size: u64,
    db_path_display: String,
    feedback_count: usize,
    search_mode: bool,
    search_input: String,
    search_results: Vec<Memory>,
    search_state: ListState,
    last_refresh: Instant,
    /// Help overlay visible
    show_help: bool,
    /// Confirmation dialog
    confirm: Confirm,
    /// Status bar message
    status: Option<StatusMsg>,
    /// Summarizer config (TOML / CLI override). Honored by the consolidate
    /// confirm path so TUI behavior stays consistent with the CLI.
    summarizer_cfg: crate::config::SummarizerConfig,
    /// Why the config could not be loaded, if it could not. Consolidation is
    /// refused while this is set.
    summarizer_cfg_error: Option<String>,
    /// Manual-testing finding: the TUI's own consolidate action (`c` on the
    /// Topics/Health tab) built its merged Memory directly and never had
    /// an embedder available at all to attach one — a fourth independent
    /// instance of the bug fixed in cmd_consolidate/tool_consolidate/
    /// handle_consolidate (#400, #402).
    embedder: Option<&'a dyn Embedder>,
    /// Memory-relationship graph (all memories + their `related_ids`
    /// links). Loaded lazily the first time the Graph tab is opened,
    /// not eagerly at startup, since it's a full-store scan — no point
    /// paying that cost for a session that never opens the tab.
    graph: GraphViewState,
    /// Local ONNX models tab state (Embeddings, Rerankers, Compressors).
    models_view: crate::models::tui_view::ModelsViewState,
}

/// State for the Graph tab: the node set, precomputed layout, and the
/// pan/zoom/selection the user has applied. Kept separate from the rest of
/// `App` since it has a very different shape (2D coordinates, camera) from
/// every other tab's list/table state.
#[derive(Default)]
struct GraphViewState {
    loaded: bool,
    nodes: Vec<Memory>,
    /// Memories in the store, of which `nodes` is the top
    /// [`GRAPH_MAX_NODES`] by weight.
    total: usize,
    /// `edges.0`/`edges.1` are indices into `nodes`.
    edges: Vec<(usize, usize)>,
    /// Force-directed position per node index, roughly in `[-1.0, 1.0]`.
    positions: Vec<(f64, f64)>,
    selected: usize,
    zoom: f64,
    pan: (f64, f64),
}

impl GraphViewState {
    fn new() -> Self {
        Self {
            zoom: 1.0,
            ..Default::default()
        }
    }
}

impl<'a> App<'a> {
    fn new(
        store: &Store,
        db_path: Option<&str>,
        embedder: Option<&'a dyn Embedder>,
    ) -> Result<Self> {
        let stats = store.stats()?;
        let topics = store.list_topics()?;
        let health = Self::load_health(store, &topics)?;
        let memoirs = Self::load_memoirs(store)?;
        let feedback_count = store.feedback_stats().map(|s| s.total).unwrap_or(0);
        let db_size = db_path
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);

        let mut topic_state = ListState::default();
        if !topics.is_empty() {
            topic_state.select(Some(0));
        }

        let mut app = Self {
            tab: TAB_OVERVIEW,
            quit: false,
            stats,
            topics,
            topic_state,
            memories: Vec::new(),
            memory_state: ListState::default(),
            memory_scroll: 0,
            health,
            health_state: TableState::default(),
            memoirs,
            memoir_state: TableState::default(),
            db_size,
            db_path_display: db_path.unwrap_or("in-memory").to_string(),
            feedback_count,
            search_mode: false,
            search_input: String::new(),
            search_results: Vec::new(),
            search_state: ListState::default(),
            last_refresh: Instant::now(),
            show_help: false,
            confirm: Confirm::None,
            status: None,
            summarizer_cfg: crate::config::SummarizerConfig::default(),
            summarizer_cfg_error: None,
            embedder,
            graph: GraphViewState::new(),
            models_view: crate::models::tui_view::ModelsViewState::new(
                &crate::config::Config::default(),
            ),
        };

        app.load_topic_memories(store);
        Ok(app)
    }

    fn load_health(store: &Store, topics: &[(String, usize)]) -> Result<Vec<TopicHealth>> {
        let mut health = Vec::new();
        for (topic, _) in topics {
            if let Ok(h) = store.topic_health(topic) {
                health.push(h);
            }
        }
        Ok(health)
    }

    fn load_memoirs(store: &Store) -> Result<Vec<(String, String, usize, usize)>> {
        let memoirs = store.list_memoirs()?;
        let mut result = Vec::new();
        for m in memoirs {
            let stats = store.memoir_stats(&m.id).unwrap_or_default();
            result.push((
                m.name,
                m.description,
                stats.total_concepts,
                stats.total_links,
            ));
        }
        Ok(result)
    }

    fn refresh(&mut self, store: &Store, db_path: Option<&str>) {
        // Audit finding: silently keeping stale data on a failed reload gave
        // the user zero indication anything went wrong (unlike the explicit
        // action handlers in execute_confirm, which do call set_status on
        // error). Track what failed and surface it once, instead of
        // swallowing every Err via `if let Ok(...)`.
        let mut failed = Vec::new();
        match store.stats() {
            Ok(s) => self.stats = s,
            Err(_) => failed.push("stats"),
        }
        match store.list_topics() {
            Ok(t) => self.topics = t,
            Err(_) => failed.push("topics"),
        }
        match Self::load_health(store, &self.topics) {
            Ok(h) => self.health = h,
            Err(_) => failed.push("health"),
        }
        match Self::load_memoirs(store) {
            Ok(m) => self.memoirs = m,
            Err(_) => failed.push("memoirs"),
        }
        self.feedback_count = store.feedback_stats().map(|s| s.total).unwrap_or(0);
        self.db_size = db_path
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        self.last_refresh = Instant::now();

        // Audit finding: refresh() never reloaded the open Memories list, so
        // it went stale versus the store after any action (decay, delete,
        // consolidate) applied elsewhere. Reload it if a topic is open.
        if self.topic_state.selected().is_some() {
            self.load_topic_memories(store);
        }

        // The graph is a full-store scan plus a layout (see load_graph's doc
        // comment), and this runs on the 30s auto-refresh tick too. So never
        // rebuild it here: mark it stale and let the next entry into the
        // Graph tab reload it. While the tab is on screen it stays as is —
        // `r` reloads it explicitly (see the key handler) — rather than
        // freezing and redrawing under the user every 30 seconds.
        if self.tab != TAB_GRAPH {
            self.graph.loaded = false;
        }

        if !failed.is_empty() {
            self.set_status(
                format!("Refresh incomplete: {} failed to reload", failed.join(", ")),
                Color::Red,
            );
        }
    }

    fn load_topic_memories(&mut self, store: &Store) {
        if let Some(idx) = self.topic_state.selected() {
            if let Some((topic, _)) = self.topics.get(idx) {
                if let Ok(mut mems) = store.get_by_topic(topic) {
                    mems.sort_by(|a, b| {
                        b.weight
                            .partial_cmp(&a.weight)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    self.memories = mems;
                    self.memory_state = ListState::default();
                    if !self.memories.is_empty() {
                        self.memory_state.select(Some(0));
                    }
                    // Audit finding: the Topics-tab j/k handlers call this
                    // to reload the Memories list for the newly-selected
                    // topic but never reset the scroll offset, so an old
                    // scroll position could land past the end of the new
                    // (possibly shorter) memory's detail text.
                    self.memory_scroll = 0;
                }
            }
        }
    }

    /// Load the top [`GRAPH_MAX_NODES`] memories by weight and the
    /// `related_ids` links between them, then run the force-directed layout
    /// once. Idempotent — call `graph.loaded = false` first (e.g. on `r`
    /// refresh) to force a reload. A reload keeps the user's zoom, pan and
    /// selected memory.
    fn load_graph(&mut self, store: &Store) {
        if self.graph.loaded {
            return;
        }
        let mut nodes = store.list_all().unwrap_or_default();
        let total = nodes.len();
        // Sorted here rather than relying on list_all's order, which is a
        // per-backend detail.
        nodes.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        nodes.truncate(GRAPH_MAX_NODES);

        let index_of: std::collections::HashMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id.as_str(), i))
            .collect();

        // auto_link.rs adds backrefs, so `a` linking to `b` also gives `b`
        // a link back to `a` — dedupe to one undirected edge per pair
        // rather than drawing (and force-simulating) every link twice.
        let mut seen = std::collections::HashSet::new();
        let mut edges = Vec::new();
        for (i, m) in nodes.iter().enumerate() {
            for related in &m.related_ids {
                if let Some(&j) = index_of.get(related.as_str()) {
                    if i == j {
                        continue;
                    }
                    let key = (i.min(j), i.max(j));
                    if seen.insert(key) {
                        edges.push(key);
                    }
                }
            }
        }

        let ids: Vec<String> = nodes.iter().map(|m| m.id.clone()).collect();
        let positions_by_id = compute_force_layout(&ids, &edges, 200);
        let positions = ids
            .iter()
            .map(|id| positions_by_id.get(id).copied().unwrap_or((0.0, 0.0)))
            .collect();

        let selected = self
            .graph
            .nodes
            .get(self.graph.selected)
            .and_then(|prev| nodes.iter().position(|m| m.id == prev.id))
            .unwrap_or(0);
        self.graph = GraphViewState {
            loaded: true,
            nodes,
            total,
            edges,
            positions,
            selected,
            zoom: self.graph.zoom,
            pan: self.graph.pan,
        };
    }

    fn selected_topic_name(&self) -> Option<&str> {
        self.topic_state
            .selected()
            .and_then(|i| self.topics.get(i))
            .map(|(name, _)| name.as_str())
    }

    /// Audit finding: `app.health` is built by silently dropping any topic
    /// whose `topic_health()` call failed (see `load_health`), so if that
    /// happens `app.health` is shorter than `app.topics` and every entry
    /// after the failure shifts left. The Topic Detail panel used to index
    /// `app.health` by the same position as `app.topic_state` — matching
    /// by topic name instead is correct regardless of any dropped entries.
    fn selected_topic_health(&self) -> Option<&TopicHealth> {
        let name = self.selected_topic_name()?;
        self.health.iter().find(|h| h.topic == name)
    }

    fn next_tab(&mut self) {
        self.tab = (self.tab + 1) % TAB_COUNT;
    }

    fn prev_tab(&mut self) {
        self.tab = if self.tab == 0 {
            TAB_COUNT - 1
        } else {
            self.tab - 1
        };
    }

    fn select_next(selected: Option<usize>, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        Some(selected.map(|i| (i + 1).min(len - 1)).unwrap_or(0))
    }

    fn select_prev(selected: Option<usize>) -> Option<usize> {
        Some(selected.map(|i| i.saturating_sub(1)).unwrap_or(0))
    }

    fn set_status(&mut self, text: impl Into<String>, color: Color) {
        self.status = Some(StatusMsg {
            text: text.into(),
            style: Style::default().fg(color),
            expires: Instant::now() + Duration::from_secs(5),
        });
    }

    fn status_text(&self) -> Option<&StatusMsg> {
        self.status.as_ref().filter(|s| Instant::now() < s.expires)
    }
}

/// Entry point for the TUI dashboard.
/// Issue #181: on Windows, crossterm emits both `Press` and `Release`
/// `KeyEventKind` values for every keystroke. Without filtering, every
/// dashboard action fires twice — pressing `c` to consolidate runs the
/// confirmation prompt and then `c` again cancels it. On Unix only
/// `Press` is emitted, so this filter is a no-op there.
///
/// `Repeat` (held key) is treated as actionable so users can hold an
/// arrow to scroll a long list.
fn is_actionable_key(kind: KeyEventKind) -> bool {
    matches!(kind, KeyEventKind::Press | KeyEventKind::Repeat)
}

/// Best-effort terminal restoration — disable raw mode, leave the alternate
/// screen, show the cursor. Errors are ignored: this only ever runs on an
/// error/panic path where there's nothing more useful to do than try. Safe
/// to call more than once (each step is idempotent when already undone).
fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen);
    let _ = execute!(io::stdout(), crossterm::cursor::Show);
}

/// Restores the terminal when dropped — covers every early-`?` return below
/// (e.g. `App::new` failing on a DB error, the exact scenario the audit
/// reproduced), which is normal unwinding and unaffected by `panic = "abort"`.
struct TerminalRestoreGuard;
impl Drop for TerminalRestoreGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

pub fn run_dashboard(
    store: &Store,
    db_path: Option<&str>,
    embedder: Option<&dyn Embedder>,
) -> Result<()> {
    // Audit finding: nothing in icm-cli ever restored the terminal on a
    // panic or an early error return. Two distinct mechanisms are needed:
    //
    // 1. A panic hook, because the release profile is `panic = "abort"` —
    //    the process aborts before any unwinding (and thus any `Drop`)
    //    would run. A panic hook DOES run before the abort, so it's the
    //    only way to restore the shell after an actual panic (e.g. the
    //    overlay underflow bugs fixed above, or any future one).
    // 2. The `TerminalRestoreGuard` below, because a plain `Result::Err`
    //    propagated via `?` (e.g. `App::new` failing on a DB error — the
    //    scenario the audit reproduced) is normal unwinding, not a panic;
    //    the panic hook never fires for it, but `Drop` does.
    //
    // `run_dashboard` is always the terminal arm of `main`'s dispatch (the
    // process exits right after), so the previous panic hook is
    // deliberately not restored — there's nothing left in-process to run
    // under it.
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

    let mut app = App::new(store, db_path, embedder)?;
    // Read the summarizer block once at startup so the consolidate action in
    // the TUI honors the same config as the CLI. Errors are swallowed: the
    // default (provider = "none") preserves the historical lexical behavior.
    match crate::config::load_config() {
        Ok(cfg) => {
            app.models_view.refresh(&cfg);
            app.summarizer_cfg = cfg.consolidate.summarizer;
        }
        // Not swallowed into "provider = none": a broken config.toml would
        // silently turn the consolidate action into a lexical join that
        // deletes the originals. The action reports it instead.
        Err(e) => app.summarizer_cfg_error = Some(e.to_string()),
    }
    run_loop(&mut terminal, &mut app, store, db_path)
    // `_guard` drops here (or at any earlier `?` above), restoring the
    // terminal exactly once on every path.
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    store: &Store,
    db_path: Option<&str>,
) -> Result<()> {
    loop {
        if let Some(outcome) = app.models_view.poll_worker() {
            match outcome {
                Ok(msg) => app.set_status(msg, Color::Green),
                Err(msg) => app.set_status(msg, Color::Red),
            }
        }

        terminal.draw(|f| draw(f, app))?;

        if event::poll(Duration::from_millis(250))? {
            if let Event::Key(key) = event::read()? {
                if !is_actionable_key(key.kind) {
                    continue;
                }
                // Confirmation dialog
                if !matches!(app.confirm, Confirm::None) {
                    match key.code {
                        KeyCode::Char('y') | KeyCode::Char('Y') => {
                            execute_confirm(app, store, db_path);
                        }
                        _ => {
                            app.confirm = Confirm::None;
                            app.set_status("Cancelled", Color::DarkGray);
                        }
                    }
                    continue;
                }

                // Help overlay
                if app.show_help {
                    app.show_help = false;
                    continue;
                }

                // Search mode
                if app.search_mode {
                    match key.code {
                        KeyCode::Esc => {
                            app.search_mode = false;
                            app.search_input.clear();
                            app.search_results.clear();
                        }
                        KeyCode::Enter => {
                            if !app.search_input.is_empty() {
                                if let Ok(results) = store.search_fts(&app.search_input, 20) {
                                    app.search_results = results;
                                    app.search_state = ListState::default();
                                    if !app.search_results.is_empty() {
                                        app.search_state.select(Some(0));
                                    }
                                }
                            }
                        }
                        KeyCode::Backspace => {
                            app.search_input.pop();
                        }
                        KeyCode::Down => {
                            let sel = App::select_next(
                                app.search_state.selected(),
                                app.search_results.len(),
                            );
                            app.search_state.select(sel);
                        }
                        KeyCode::Up => {
                            let sel = App::select_prev(app.search_state.selected());
                            app.search_state.select(sel);
                        }
                        KeyCode::Delete => {
                            // Delete selected search result
                            if let Some(idx) = app.search_state.selected() {
                                if let Some(mem) = app.search_results.get(idx) {
                                    let summary = truncate(&mem.summary, 57);
                                    app.confirm = Confirm::DeleteMemory {
                                        id: mem.id.clone(),
                                        summary,
                                    };
                                }
                            }
                        }
                        KeyCode::Char(c) => {
                            app.search_input.push(c);
                        }
                        _ => {}
                    }
                    continue;
                }

                // Normal mode
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => app.quit = true,
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        app.quit = true
                    }
                    // Help
                    KeyCode::Char('?') => app.show_help = true,
                    // Tab navigation
                    KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                        app.next_tab();
                        if app.tab == TAB_GRAPH {
                            app.load_graph(store);
                        } else if app.tab == TAB_MODELS {
                            app.models_view.refresh_from_disk_config();
                        }
                    }
                    KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                        app.prev_tab();
                        if app.tab == TAB_GRAPH {
                            app.load_graph(store);
                        } else if app.tab == TAB_MODELS {
                            app.models_view.refresh_from_disk_config();
                        }
                    }
                    KeyCode::Char('1') => app.tab = TAB_OVERVIEW,
                    KeyCode::Char('2') => app.tab = TAB_TOPICS,
                    KeyCode::Char('3') => app.tab = TAB_MEMORIES,
                    KeyCode::Char('4') => app.tab = TAB_HEALTH,
                    KeyCode::Char('5') => app.tab = TAB_MEMOIRS,
                    KeyCode::Char('6') => {
                        app.tab = TAB_GRAPH;
                        app.load_graph(store);
                    }
                    KeyCode::Char('7') => {
                        app.tab = TAB_MODELS;
                        app.models_view.refresh_from_disk_config();
                    }
                    // List navigation
                    KeyCode::Down | KeyCode::Char('j') => match app.tab {
                        TAB_TOPICS => {
                            let sel =
                                App::select_next(app.topic_state.selected(), app.topics.len());
                            app.topic_state.select(sel);
                            app.load_topic_memories(store);
                        }
                        TAB_MEMORIES => {
                            let sel =
                                App::select_next(app.memory_state.selected(), app.memories.len());
                            app.memory_state.select(sel);
                            app.memory_scroll = 0;
                        }
                        TAB_HEALTH => {
                            let sel =
                                App::select_next(app.health_state.selected(), app.health.len());
                            app.health_state.select(sel);
                        }
                        TAB_MEMOIRS => {
                            let sel =
                                App::select_next(app.memoir_state.selected(), app.memoirs.len());
                            app.memoir_state.select(sel);
                        }
                        TAB_GRAPH if !app.graph.nodes.is_empty() => {
                            app.graph.selected = (app.graph.selected + 1) % app.graph.nodes.len();
                        }
                        TAB_MODELS => app.models_view.select_next(),
                        _ => {}
                    },
                    KeyCode::Up | KeyCode::Char('k') => match app.tab {
                        TAB_TOPICS => {
                            let sel = App::select_prev(app.topic_state.selected());
                            app.topic_state.select(sel);
                            app.load_topic_memories(store);
                        }
                        TAB_MEMORIES => {
                            let sel = App::select_prev(app.memory_state.selected());
                            app.memory_state.select(sel);
                            app.memory_scroll = 0;
                        }
                        TAB_HEALTH => {
                            let sel = App::select_prev(app.health_state.selected());
                            app.health_state.select(sel);
                        }
                        TAB_MEMOIRS => {
                            let sel = App::select_prev(app.memoir_state.selected());
                            app.memoir_state.select(sel);
                        }
                        TAB_GRAPH if !app.graph.nodes.is_empty() => {
                            app.graph.selected = app
                                .graph
                                .selected
                                .checked_sub(1)
                                .unwrap_or(app.graph.nodes.len() - 1);
                        }
                        TAB_MODELS => app.models_view.select_prev(),
                        _ => {}
                    },
                    // Zoom (Graph tab)
                    KeyCode::Char('+') | KeyCode::Char('=') if app.tab == TAB_GRAPH => {
                        app.graph.zoom = (app.graph.zoom * 1.25).min(20.0);
                    }
                    KeyCode::Char('-') if app.tab == TAB_GRAPH => {
                        app.graph.zoom = (app.graph.zoom / 1.25).max(0.1);
                    }
                    // Scroll
                    KeyCode::PageDown => app.memory_scroll = app.memory_scroll.saturating_add(5),
                    KeyCode::PageUp => app.memory_scroll = app.memory_scroll.saturating_sub(5),
                    // Jump to top/bottom
                    KeyCode::Char('g') => match app.tab {
                        TAB_TOPICS if !app.topics.is_empty() => {
                            app.topic_state.select(Some(0));
                            app.load_topic_memories(store);
                        }
                        TAB_MEMORIES if !app.memories.is_empty() => {
                            app.memory_state.select(Some(0));
                        }
                        TAB_HEALTH if !app.health.is_empty() => {
                            app.health_state.select(Some(0));
                        }
                        TAB_MODELS => app.models_view.select_first(),
                        _ => {}
                    },
                    KeyCode::Char('G') => match app.tab {
                        TAB_TOPICS if !app.topics.is_empty() => {
                            app.topic_state.select(Some(app.topics.len() - 1));
                            app.load_topic_memories(store);
                        }
                        TAB_MEMORIES if !app.memories.is_empty() => {
                            app.memory_state.select(Some(app.memories.len() - 1));
                        }
                        TAB_HEALTH if !app.health.is_empty() => {
                            app.health_state.select(Some(app.health.len() - 1));
                        }
                        TAB_MODELS => app.models_view.select_last(),
                        _ => {}
                    },
                    // Enter on topics tab -> switch to memories
                    KeyCode::Enter if app.tab == TAB_TOPICS => {
                        app.load_topic_memories(store);
                        app.tab = TAB_MEMORIES;
                    }
                    // Search
                    KeyCode::Char('/') => {
                        app.search_mode = true;
                        app.search_input.clear();
                        app.search_results.clear();
                    }
                    // Refresh
                    KeyCode::Char('r') => {
                        app.refresh(store, db_path);
                        if app.tab == TAB_GRAPH {
                            app.graph.loaded = false;
                            app.load_graph(store);
                        } else if app.tab == TAB_MODELS {
                            app.models_view.refresh_from_disk_config();
                        }
                        app.set_status("Refreshed", Color::Green);
                    }
                    // === Models tab actions ===
                    KeyCode::Char('f') if app.tab == TAB_MODELS => {
                        app.models_view.cycle_filter();
                    }
                    KeyCode::Char('d') if app.tab == TAB_MODELS => {
                        match app.models_view.start_download_selected() {
                            Ok(msg) => app.set_status(msg, Color::Cyan),
                            Err(msg) => app.set_status(msg, Color::Red),
                        }
                    }
                    KeyCode::Char('b') if app.tab == TAB_MODELS => {
                        match app.models_view.start_bench_selected() {
                            Ok(msg) => app.set_status(msg, Color::Cyan),
                            Err(msg) => app.set_status(msg, Color::Yellow),
                        }
                    }
                    KeyCode::Enter | KeyCode::Char('u') if app.tab == TAB_MODELS => {
                        match app.models_view.activate_selected() {
                            Ok(msg) => app.set_status(msg, Color::Green),
                            Err(msg) => app.set_status(msg, Color::Red),
                        }
                    }
                    KeyCode::Char('x') | KeyCode::Delete if app.tab == TAB_MODELS => {
                        if let Some(sel) = app.models_view.selected_entry() {
                            if sel.status == crate::models::ModelStatus::Available {
                                app.set_status(
                                    format!("{} is not cached on disk", sel.alias),
                                    Color::Yellow,
                                );
                            } else {
                                app.confirm = Confirm::RemoveModel {
                                    alias: sel.alias.clone(),
                                    repo_id: sel.repo_id.clone(),
                                };
                            }
                        }
                    }
                    // === Actions ===
                    // d: delete selected memory (Memories tab)
                    KeyCode::Char('d') if app.tab == TAB_MEMORIES => {
                        if let Some(idx) = app.memory_state.selected() {
                            if let Some(mem) = app.memories.get(idx) {
                                let summary = truncate(&mem.summary, 57);
                                app.confirm = Confirm::DeleteMemory {
                                    id: mem.id.clone(),
                                    summary,
                                };
                            }
                        }
                    }
                    // c: consolidate selected topic (Health tab or Topics tab)
                    KeyCode::Char('c') if app.tab == TAB_HEALTH || app.tab == TAB_TOPICS => {
                        let topic = match app.tab {
                            TAB_HEALTH => app
                                .health_state
                                .selected()
                                .and_then(|i| app.health.get(i))
                                .map(|h| h.topic.clone()),
                            TAB_TOPICS => app.selected_topic_name().map(|s| s.to_string()),
                            _ => None,
                        };
                        if let Some(t) = topic {
                            app.confirm = Confirm::ConsolidateTopic { topic: t };
                        }
                    }
                    // p: prune stale entries (Health tab or Overview)
                    KeyCode::Char('p') if app.tab == TAB_HEALTH || app.tab == TAB_OVERVIEW => {
                        app.confirm = Confirm::PruneStale;
                    }
                    // D: apply decay (Overview tab)
                    KeyCode::Char('D') if app.tab == TAB_OVERVIEW => {
                        app.confirm = Confirm::DecayAll;
                    }
                    _ => {}
                }
            }
        }

        // Auto-refresh every 30s
        if app.last_refresh.elapsed() > Duration::from_secs(30) {
            app.refresh(store, db_path);
        }

        if app.quit {
            break;
        }
    }
    Ok(())
}

/// Execute a confirmed action
/// One consolidation pass over a topic, per the `[consolidate.summarizer]`
/// config and through the same engine as the CLI
/// ([`crate::consolidate_in_passes`]): one pass per keypress, so the screen
/// can say what is left.
///
/// With `provider = "none"` the text is the lexical join of what the pass
/// covers (it used to be cut at 500 characters here, silently dropping
/// every fact past the cut before the originals were deleted). With an LLM
/// provider it is the provider's summary, and an `Err` when the provider
/// fails or returns nothing: nothing is consolidated in that case.
fn consolidate_one_pass(
    app: &App,
    store: &Store,
    topic: &str,
) -> anyhow::Result<crate::ConsolidationRun> {
    if let Some(e) = &app.summarizer_cfg_error {
        anyhow::bail!("config could not be loaded ({e})");
    }
    let cfg = &app.summarizer_cfg;
    let resolved =
        crate::summarizer::resolve(&cfg.provider, &cfg.model, cfg.api_options(), None, None)?;
    let writer = if matches!(resolved.kind, crate::summarizer::ProviderKind::None) {
        crate::PassWriter::Lexical
    } else {
        crate::PassWriter::Provider {
            resolved: &resolved,
            max_tokens: cfg.max_tokens,
            timeout: Duration::from_secs(cfg.timeout_secs),
        }
    };
    let mut build = |_covered: &[&icm_core::Memory], text: String| {
        // The engine sets the importance: the highest of what the pass
        // covers. It used to be `medium` whatever was replaced, which took
        // a topic of `high` decisions out of the wake-up pack and made its
        // only memory prunable.
        let mut consolidated = icm_core::Memory::new(
            topic.to_string(),
            format!("[consolidated] {text}"),
            icm_core::Importance::Medium,
        );
        if let Some(emb) = app.embedder {
            if let Ok(v) = emb.embed(&consolidated.embed_text()) {
                consolidated.embedding = Some(v);
            }
        }
        consolidated
    };
    crate::consolidate_in_passes(store, topic, &writer, false, 1, &mut build)
}

fn execute_confirm(app: &mut App, store: &Store, db_path: Option<&str>) {
    let confirm = app.confirm.clone();
    app.confirm = Confirm::None;

    match confirm {
        Confirm::DeleteMemory { id, .. } => match store.delete(&id) {
            Ok(()) => {
                let id_short: String = id.chars().take(8).collect();
                app.set_status(format!("Deleted memory {id_short}"), Color::Green);
                // Audit finding: deleting a memory selected from the Search
                // overlay only reloaded the Memories tab's list — the
                // now-stale entry stayed visible (and re-selectable, hitting
                // a confusing "not found" on a second delete) in the still-
                // open search overlay. Purge it there too and keep the
                // selection in bounds, mirroring load_topic_memories' own
                // out-of-bounds handling.
                app.search_results.retain(|m| m.id != id);
                if let Some(sel) = app.search_state.selected() {
                    if app.search_results.is_empty() {
                        app.search_state.select(None);
                    } else if sel >= app.search_results.len() {
                        app.search_state.select(Some(app.search_results.len() - 1));
                    }
                }
                app.refresh(store, db_path);
            }
            Err(e) => app.set_status(format!("Error: {e}"), Color::Red),
        },
        Confirm::ConsolidateTopic { topic } => {
            // A summarizer that is configured but cannot answer (key not
            // exported in this terminal, 429, timeout, typo in the config)
            // leaves the topic alone; only the memories a pass covered are
            // replaced by it.
            match consolidate_one_pass(app, store, &topic) {
                Err(e) => app.set_status(
                    format!("Consolidation failed, nothing changed: {e}"),
                    Color::Red,
                ),
                Ok(run) if run.passes == 0 => app.set_status(
                    "Need at least 2 non-critical memories to consolidate",
                    Color::Yellow,
                ),
                Ok(run) => {
                    let status = if run.unfolded > 0 {
                        format!(
                            "Consolidated {topic}: {} of {} entries fit in one pass — press c \
                             again for the rest",
                            run.replaced,
                            run.replaced + run.unfolded
                        )
                    } else {
                        format!("Consolidated {} ({} entries)", topic, run.replaced)
                    };
                    app.set_status(status, Color::Green);
                    app.refresh(store, db_path);
                    app.load_topic_memories(store);
                }
            }
        }
        Confirm::PruneStale => match store.prune(0.1) {
            Ok(pruned) => {
                app.set_status(format!("Pruned {pruned} stale memories"), Color::Green);
                app.refresh(store, db_path);
                app.load_topic_memories(store);
            }
            Err(e) => app.set_status(format!("Error: {e}"), Color::Red),
        },
        Confirm::DecayAll => match store.apply_decay(0.95) {
            Ok(affected) => {
                app.set_status(
                    format!("Decay applied to {affected} memories"),
                    Color::Green,
                );
                app.refresh(store, db_path);
            }
            Err(e) => app.set_status(format!("Error: {e}"), Color::Red),
        },
        Confirm::RemoveModel { repo_id, .. } => match app.models_view.remove_repo(&repo_id) {
            Ok(msg) => app.set_status(msg, Color::Green),
            Err(msg) => app.set_status(msg, Color::Red),
        },
        Confirm::None => {}
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

fn draw(f: &mut Frame, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Tabs
            Constraint::Min(0),    // Content
            Constraint::Length(1), // Status bar
        ])
        .split(f.area());

    draw_tabs(f, app, chunks[0]);

    match app.tab {
        TAB_OVERVIEW => draw_overview(f, app, chunks[1]),
        TAB_TOPICS => draw_topics(f, app, chunks[1]),
        TAB_MEMORIES => draw_memories(f, app, chunks[1]),
        TAB_HEALTH => draw_health(f, app, chunks[1]),
        TAB_MEMOIRS => draw_memoirs(f, app, chunks[1]),
        TAB_GRAPH => draw_graph(f, app, chunks[1]),
        TAB_MODELS => crate::models::tui_view::draw_models_view(f, &mut app.models_view, chunks[1]),
        _ => {}
    }

    draw_status_bar(f, app, chunks[2]);

    // Overlays
    if app.search_mode {
        draw_search_overlay(f, app);
    }
    if app.show_help {
        draw_help_overlay(f);
    }
    if !matches!(app.confirm, Confirm::None) {
        draw_confirm_overlay(f, app);
    }
}

fn draw_tabs(f: &mut Frame, app: &App, area: Rect) {
    let titles = vec![
        "Overview", "Topics", "Memories", "Health", "Memoirs", "Graph", "Models",
    ];
    let tabs = Tabs::new(titles)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" ICM Dashboard v{VERSION} ")),
        )
        .select(app.tab)
        .style(Style::default().fg(Color::DarkGray))
        .highlight_style(Style::default().fg(Color::Yellow).bold())
        .divider(Span::raw(" | "));
    f.render_widget(tabs, area);
}

fn draw_status_bar(f: &mut Frame, app: &App, area: Rect) {
    // Show status message if active, otherwise show context-specific help
    if let Some(msg) = app.status_text() {
        let bar = Paragraph::new(format!(" {}", msg.text)).style(msg.style);
        f.render_widget(bar, area);
        return;
    }

    let help = if app.search_mode {
        " ESC: cancel | ENTER: search | Type query...".to_string()
    } else {
        let actions = match app.tab {
            TAB_OVERVIEW => " | p: prune | D: decay",
            TAB_TOPICS => " | c: consolidate | Enter: browse",
            TAB_MEMORIES => " | d: delete",
            TAB_HEALTH => " | c: consolidate | p: prune",
            TAB_MEMOIRS => "",
            TAB_GRAPH => " | j/k: select node | +/-: zoom",
            TAB_MODELS => " | f: filter | d: download | b: bench | Enter/u: activate | x: remove",
            _ => "",
        };
        format!(" q: quit | Tab/1-7: tabs | j/k: nav | /: search | r: refresh | ?: help{actions}")
    };
    let bar = Paragraph::new(help).style(Style::default().fg(Color::DarkGray).bg(Color::Black));
    f.render_widget(bar, area);
}

fn draw_overview(f: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(10), // Stats box
            Constraint::Length(10), // Top topics
            Constraint::Min(0),     // Health summary
        ])
        .split(area);

    // Stats panel
    let db_str = format_size(app.db_size);
    let oldest = app
        .stats
        .oldest_memory
        .map(|d| format_local(&d, "%Y-%m-%d"))
        .unwrap_or_else(|| "—".into());
    let newest = app
        .stats
        .newest_memory
        .map(|d| format_local(&d, "%Y-%m-%d"))
        .unwrap_or_else(|| "—".into());

    let memoir_count = app.memoirs.len();
    let total_concepts: usize = app.memoirs.iter().map(|(_, _, c, _)| c).sum();
    let total_links: usize = app.memoirs.iter().map(|(_, _, _, l)| l).sum();

    let stats_text = vec![
        Line::from(vec![
            Span::styled("  Memories:  ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{}", app.stats.total_memories)),
            Span::raw("    "),
            Span::styled("Topics:  ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{}", app.stats.total_topics)),
            Span::raw("    "),
            Span::styled("Avg weight:  ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{:.2}", app.stats.avg_weight)),
        ]),
        Line::from(vec![
            Span::styled("  Memoirs:   ", Style::default().fg(Color::Magenta)),
            Span::raw(format!("{memoir_count}")),
            Span::raw("    "),
            Span::styled("Concepts: ", Style::default().fg(Color::Magenta)),
            Span::raw(format!("{total_concepts}")),
            Span::raw("    "),
            Span::styled("Links: ", Style::default().fg(Color::Magenta)),
            Span::raw(format!("{total_links}")),
        ]),
        Line::from(vec![
            Span::styled("  Feedback:  ", Style::default().fg(Color::Green)),
            Span::raw(format!("{}", app.feedback_count)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("  DB size:   ", Style::default().fg(Color::DarkGray)),
            Span::raw(db_str),
            Span::raw("    "),
            Span::styled("Range: ", Style::default().fg(Color::DarkGray)),
            Span::raw(format!("{oldest} → {newest}")),
        ]),
        Line::from(vec![
            Span::styled("  DB path:   ", Style::default().fg(Color::DarkGray)),
            Span::raw(app.db_path_display.clone()),
        ]),
    ];

    let stats_block = Paragraph::new(stats_text).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Global Stats ")
            .title_style(Style::default().fg(Color::Yellow).bold()),
    );
    f.render_widget(stats_block, chunks[0]);

    // Top topics by count
    let mut sorted_topics = app.topics.clone();
    sorted_topics.sort_by_key(|b| std::cmp::Reverse(b.1));
    sorted_topics.truncate(8);

    let topic_rows: Vec<Row> = sorted_topics
        .iter()
        .map(|(name, count)| {
            let bar = "█".repeat((*count).min(30));
            Row::new(vec![
                Cell::from(name.as_str()).style(Style::default().fg(Color::Cyan)),
                Cell::from(format!("{count:>4}")),
                Cell::from(bar).style(Style::default().fg(Color::Blue)),
            ])
        })
        .collect();

    let topic_table = Table::new(
        topic_rows,
        [
            Constraint::Length(30),
            Constraint::Length(5),
            Constraint::Min(10),
        ],
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Top Topics ")
            .title_style(Style::default().fg(Color::Yellow).bold()),
    );
    f.render_widget(topic_table, chunks[1]);

    // Health summary
    let health_summary = importance_distribution(&app.health);
    let dist_block = Paragraph::new(health_summary).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Health Summary ")
            .title_style(Style::default().fg(Color::Yellow).bold()),
    );
    f.render_widget(dist_block, chunks[2]);
}

fn draw_topics(f: &mut Frame, app: &mut App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
        .split(area);

    let items: Vec<ListItem> = app
        .topics
        .iter()
        .map(|(name, count)| {
            ListItem::new(Line::from(vec![
                Span::styled(format!("{name:<30}"), Style::default().fg(Color::Cyan)),
                Span::raw(format!(" ({count})")),
            ]))
        })
        .collect();

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Topics ({}) ", app.topics.len()))
                .title_style(Style::default().fg(Color::Yellow).bold()),
        )
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, chunks[0], &mut app.topic_state);

    let detail = match app.selected_topic_health() {
        Some(health) => topic_detail_text(health),
        None if app.topic_state.selected().is_some() => vec![Line::from("  No health data")],
        None => vec![Line::from("  Select a topic")],
    };

    let detail_block = Paragraph::new(detail).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Topic Detail ")
            .title_style(Style::default().fg(Color::Yellow).bold()),
    );
    f.render_widget(detail_block, chunks[1]);
}

fn draw_memories(f: &mut Frame, app: &mut App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    let topic_label = app.selected_topic_name().unwrap_or("all").to_string();

    let items: Vec<ListItem> = app
        .memories
        .iter()
        .map(|m| {
            let imp_color = importance_color(&m.importance);
            let summary = truncate(&m.summary, 47);
            let bar = weight_bar(m.weight, 5);
            ListItem::new(Line::from(vec![
                Span::styled(bar, Style::default().fg(weight_color(m.weight))),
                Span::raw(" "),
                Span::styled("# ", Style::default().fg(imp_color)),
                Span::raw(summary),
            ]))
        })
        .collect();

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(
                    " Memories -- {} ({}) ",
                    topic_label,
                    app.memories.len()
                ))
                .title_style(Style::default().fg(Color::Yellow).bold()),
        )
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, chunks[0], &mut app.memory_state);

    let detail = if let Some(idx) = app.memory_state.selected() {
        if let Some(mem) = app.memories.get(idx) {
            memory_detail_text(mem)
        } else {
            vec![Line::from("  No memory selected")]
        }
    } else {
        vec![Line::from("  Select a memory (j/k to navigate)")]
    };

    let detail_block = Paragraph::new(detail)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Memory Detail ")
                .title_style(Style::default().fg(Color::Yellow).bold()),
        )
        .wrap(Wrap { trim: false })
        .scroll((app.memory_scroll, 0));
    f.render_widget(detail_block, chunks[1]);
}

fn draw_health(f: &mut Frame, app: &mut App, area: Rect) {
    let header = Row::new(vec![
        Cell::from("Topic").style(Style::default().bold()),
        Cell::from("Count").style(Style::default().bold()),
        Cell::from("Avg Wt").style(Style::default().bold()),
        Cell::from("Stale").style(Style::default().bold()),
        Cell::from("Consol?").style(Style::default().bold()),
        Cell::from("Last Access").style(Style::default().bold()),
    ])
    .height(1)
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .health
        .iter()
        .map(|h| {
            let consol = if h.needs_consolidation {
                Span::styled("YES", Style::default().fg(Color::Red).bold())
            } else {
                Span::styled("no", Style::default().fg(Color::Green))
            };
            let stale_style = if h.stale_count > 0 {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default().fg(Color::Green)
            };
            let last_access = h
                .last_accessed
                .map(|d| format_local(&d, "%Y-%m-%d %H:%M"))
                .unwrap_or_else(|| "—".into());

            Row::new(vec![
                Cell::from(h.topic.as_str()).style(Style::default().fg(Color::Cyan)),
                Cell::from(format!("{}", h.entry_count)),
                Cell::from(format!("{:.2}", h.avg_weight)),
                Cell::from(format!("{}", h.stale_count)).style(stale_style),
                Cell::from(consol),
                Cell::from(last_access),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(30),
            Constraint::Length(6),
            Constraint::Length(7),
            Constraint::Length(6),
            Constraint::Length(8),
            Constraint::Min(16),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Health Report ({} topics) ", app.health.len()))
            .title_style(Style::default().fg(Color::Yellow).bold()),
    )
    .row_highlight_style(
        Style::default()
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    );

    f.render_stateful_widget(table, area, &mut app.health_state);
}

fn draw_memoirs(f: &mut Frame, app: &mut App, area: Rect) {
    if app.memoirs.is_empty() {
        let empty = Paragraph::new(
            "  No memoirs found. Create one with: icm memoir create -n <name> -d <description>",
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Memoirs ")
                .title_style(Style::default().fg(Color::Yellow).bold()),
        );
        f.render_widget(empty, area);
        return;
    }

    let header = Row::new(vec![
        Cell::from("Name").style(Style::default().bold()),
        Cell::from("Description").style(Style::default().bold()),
        Cell::from("Concepts").style(Style::default().bold()),
        Cell::from("Links").style(Style::default().bold()),
    ])
    .height(1)
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .memoirs
        .iter()
        .map(|(name, desc, concepts, links)| {
            let desc_short = truncate(desc, 37);
            Row::new(vec![
                Cell::from(name.as_str()).style(Style::default().fg(Color::Magenta)),
                Cell::from(desc_short),
                Cell::from(format!("{concepts}")),
                Cell::from(format!("{links}")),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(25),
            Constraint::Min(20),
            Constraint::Length(9),
            Constraint::Length(6),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Memoirs ({}) ", app.memoirs.len()))
            .title_style(Style::default().fg(Color::Yellow).bold()),
    )
    .row_highlight_style(
        Style::default()
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    );

    f.render_stateful_widget(table, area, &mut app.memoir_state);
}

/// Memory-relationship graph: every memory as a node, `related_ids` (from
/// `auto_link.rs`'s embedding-similarity linking) as edges. Braille-marker
/// `Canvas` is the only way to draw real 2D shapes in a terminal — there's
/// no true "circle size" available at this resolution, so weight is shown
/// via the detail panel and the selected-node highlight rather than by
/// varying point size.
fn draw_graph(f: &mut Frame, app: &mut App, area: Rect) {
    if app.graph.nodes.is_empty() {
        let empty = Paragraph::new(vec![
            Line::from(""),
            Line::from("  No memories yet — nothing to graph."),
            Line::from("  Store a few related memories, then reopen this tab (r to refresh)."),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Graph ")
                .title_style(Style::default().fg(Color::Yellow).bold()),
        );
        f.render_widget(empty, area);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
        .split(area);

    // Bounds shrink as zoom increases (zoom in = smaller window onto the
    // same [-1.4, 1.4] layout space); positions are normalized by
    // compute_force_layout to exactly fit [-1.0, 1.0], so a fixed 1.4 base
    // half-extent shows the whole graph with some breathing room at
    // zoom = 1.0.
    let half_extent = 1.4 / app.graph.zoom;
    let (pan_x, pan_y) = app.graph.pan;

    let by_importance = |imp: Importance| -> Vec<(f64, f64)> {
        app.graph
            .nodes
            .iter()
            .zip(app.graph.positions.iter())
            .enumerate()
            .filter(|(i, (m, _))| m.importance == imp && *i != app.graph.selected)
            .map(|(_, (_, pos))| *pos)
            .collect()
    };

    let critical: Vec<(f64, f64)> = by_importance(Importance::Critical);
    let high: Vec<(f64, f64)> = by_importance(Importance::High);
    let medium: Vec<(f64, f64)> = by_importance(Importance::Medium);
    let low: Vec<(f64, f64)> = by_importance(Importance::Low);
    let selected_pos = app.graph.positions.get(app.graph.selected).copied();
    let selected_point = selected_pos.into_iter().collect::<Vec<_>>();

    let edges = &app.graph.edges;
    let positions = &app.graph.positions;
    let node_count = app.graph.nodes.len();
    let edge_count = edges.len();
    let shown = if app.graph.total > node_count {
        format!("top {node_count} of {} memories by weight", app.graph.total)
    } else {
        format!("{node_count} memories")
    };

    let canvas = Canvas::default()
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(
                    " Graph -- {shown}, {edge_count} links (zoom {:.1}x) ",
                    app.graph.zoom
                ))
                .title_style(Style::default().fg(Color::Yellow).bold()),
        )
        .x_bounds([pan_x - half_extent, pan_x + half_extent])
        .y_bounds([pan_y - half_extent, pan_y + half_extent])
        .paint(|ctx| {
            for &(a, b) in edges {
                if let (Some(&(x1, y1)), Some(&(x2, y2))) = (positions.get(a), positions.get(b)) {
                    ctx.draw(&CanvasLine {
                        x1,
                        y1,
                        x2,
                        y2,
                        color: Color::DarkGray,
                    });
                }
            }
            ctx.draw(&Points {
                coords: &low,
                color: importance_color(&Importance::Low),
            });
            ctx.draw(&Points {
                coords: &medium,
                color: importance_color(&Importance::Medium),
            });
            ctx.draw(&Points {
                coords: &high,
                color: importance_color(&Importance::High),
            });
            ctx.draw(&Points {
                coords: &critical,
                color: importance_color(&Importance::Critical),
            });
            // Selected node drawn last (on top) in white so it stands out
            // regardless of its own importance color.
            ctx.draw(&Points {
                coords: &selected_point,
                color: Color::White,
            });
            if let Some((x, y)) = selected_pos {
                if let Some(m) = app.graph.nodes.get(app.graph.selected) {
                    ctx.print(
                        x,
                        y,
                        Span::styled(
                            format!(" {}", truncate(&m.topic, 24)),
                            Style::default().fg(Color::White),
                        ),
                    );
                }
            }
        });
    f.render_widget(canvas, chunks[0]);

    let detail = app
        .graph
        .nodes
        .get(app.graph.selected)
        .map(memory_detail_text)
        .unwrap_or_else(|| vec![Line::from("  No node selected")]);
    let detail_block = Paragraph::new(detail)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Selected Node ")
                .title_style(Style::default().fg(Color::Yellow).bold()),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(detail_block, chunks[1]);
}

fn draw_search_overlay(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let overlay_height = (area.height / 2).max(10);
    // Audit finding: on a terminal shorter than ~14 rows, `y + height`
    // exceeded `area.height` — out-of-buffer render that panics inside
    // ratatui (and with no panic hook anywhere in icm-cli, left the
    // terminal stuck in raw mode / alternate screen). `.intersection`
    // clips the overlay to what actually fits instead of overflowing it.
    let overlay = Rect {
        x: area.width / 6,
        y: area.height / 4,
        width: area.width * 2 / 3,
        height: overlay_height,
    }
    .intersection(area);

    f.render_widget(Clear, overlay);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(overlay);

    let input = Paragraph::new(Line::from(vec![
        Span::styled(" > ", Style::default().fg(Color::Yellow)),
        Span::raw(&app.search_input),
        Span::styled("_", Style::default().fg(Color::Yellow)),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Search (Enter: search, Del: delete, Esc: cancel) ")
            .title_style(Style::default().fg(Color::Yellow).bold()),
    );
    f.render_widget(input, chunks[0]);

    let items: Vec<ListItem> = app
        .search_results
        .iter()
        .map(|m| {
            let summary = truncate(&m.summary, 77);
            ListItem::new(Line::from(vec![
                Span::styled(format!("[{}] ", m.topic), Style::default().fg(Color::Cyan)),
                Span::raw(summary),
            ]))
        })
        .collect();

    let results = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Results ({}) ", app.search_results.len())),
        )
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    f.render_stateful_widget(results, chunks[1], &mut app.search_state);
}

fn draw_help_overlay(f: &mut Frame) {
    let area = f.area();
    // Audit finding: `area.width - 4` / `area.height - 4` underflowed
    // (u16 panic) on a terminal narrower/shorter than 4 cells, and even
    // when that held, `(area.width - w) / 2` could still overflow the
    // frame on a small-but->4 terminal. `saturating_sub` avoids the
    // arithmetic panic; `.intersection` clips the final rect to the
    // frame regardless.
    let w = 60u16.min(area.width.saturating_sub(4));
    let h = 33u16.min(area.height.saturating_sub(4));
    let overlay = Rect {
        x: area.width.saturating_sub(w) / 2,
        y: area.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    }
    .intersection(area);

    f.render_widget(Clear, overlay);

    let help_lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            "  Navigation",
            Style::default().fg(Color::Yellow).bold(),
        )),
        Line::from("  Tab / 1-7       Switch tab"),
        Line::from("  j/k or Up/Down  Navigate list"),
        Line::from("  g / G           Jump to top / bottom"),
        Line::from("  Enter           Select (Topics -> Memories)"),
        Line::from("  PgUp/PgDn       Scroll detail view"),
        Line::from(""),
        Line::from(Span::styled(
            "  Graph",
            Style::default().fg(Color::Yellow).bold(),
        )),
        Line::from("  j/k             Select next/prev node   [Graph]"),
        Line::from("  + / -           Zoom in / out           [Graph]"),
        Line::from("  d/b/u/x/f       Download/Bench/Use/Del/Filter [Models]"),
        Line::from(""),
        Line::from(Span::styled(
            "  Search",
            Style::default().fg(Color::Yellow).bold(),
        )),
        Line::from("  /               Open search"),
        Line::from("  Enter           Execute search"),
        Line::from("  Del             Delete selected result"),
        Line::from("  Esc             Close search"),
        Line::from(""),
        Line::from(Span::styled(
            "  Actions",
            Style::default().fg(Color::Yellow).bold(),
        )),
        Line::from("  d               Delete selected memory  [Memories]"),
        Line::from("  c               Consolidate topic       [Topics/Health]"),
        Line::from("  p               Prune stale memories    [Overview/Health]"),
        Line::from("  D               Apply decay             [Overview]"),
        Line::from(""),
        Line::from(Span::styled(
            "  General",
            Style::default().fg(Color::Yellow).bold(),
        )),
        Line::from("  r               Refresh data"),
        Line::from("  ?               Toggle this help"),
        Line::from("  q / Esc         Quit"),
        Line::from(""),
        Line::from(Span::styled(
            format!("  ICM v{VERSION}"),
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let help = Paragraph::new(help_lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Help ")
            .title_style(Style::default().fg(Color::Yellow).bold()),
    );
    f.render_widget(help, overlay);
}

fn draw_confirm_overlay(f: &mut Frame, app: &App) {
    let area = f.area();
    // Audit finding: same underflow class as draw_help_overlay — `h` was
    // a fixed 7 with no clamp to `area.height`, so a terminal shorter than
    // 7 rows panicked on `area.height - h`.
    let w = 60u16.min(area.width.saturating_sub(4));
    let h = 7u16.min(area.height);
    let overlay = Rect {
        x: area.width.saturating_sub(w) / 2,
        y: area.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    }
    .intersection(area);

    f.render_widget(Clear, overlay);

    let message = match &app.confirm {
        Confirm::DeleteMemory { summary, .. } => format!("Delete memory: {summary}"),
        Confirm::ConsolidateTopic { topic } => {
            let count = app
                .topics
                .iter()
                .find(|(t, _)| t == topic)
                .map(|(_, c)| *c)
                .unwrap_or(0);
            let how = match app.summarizer_cfg.provider.trim() {
                "" | "none" | "off" | "disabled" => "lexical join, no LLM".to_string(),
                provider => format!("via {provider}"),
            };
            format!("Consolidate topic: {topic} ({count} entries -> 1, {how})")
        }
        Confirm::PruneStale => "Prune all stale memories (weight < 0.1)?".to_string(),
        Confirm::DecayAll => "Apply decay (0.95) to all memories?".to_string(),
        Confirm::RemoveModel { alias, repo_id } => {
            format!("Remove cached model {alias} ({repo_id})?")
        }
        Confirm::None => return,
    };

    let lines = vec![
        Line::from(""),
        Line::from(format!("  {message}")),
        Line::from(""),
        Line::from(vec![
            Span::styled("  y", Style::default().fg(Color::Green).bold()),
            Span::raw(": confirm    "),
            Span::styled("any other key", Style::default().fg(Color::Red).bold()),
            Span::raw(": cancel"),
        ]),
    ];

    let confirm = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Confirm ")
            .title_style(Style::default().fg(Color::Red).bold()),
    );
    f.render_widget(confirm, overlay);
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars).collect();
        format!("{truncated}...")
    }
}

fn weight_bar(weight: f32, width: usize) -> String {
    let filled = ((weight.clamp(0.0, 1.0)) * width as f32).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

fn weight_color(weight: f32) -> Color {
    if weight >= 0.8 {
        Color::Green
    } else if weight >= 0.5 {
        Color::Yellow
    } else if weight >= 0.3 {
        Color::Rgb(255, 165, 0)
    } else {
        Color::Red
    }
}

fn importance_color(imp: &Importance) -> Color {
    match imp {
        Importance::Critical => Color::Red,
        Importance::High => Color::Yellow,
        Importance::Medium => Color::Green,
        Importance::Low => Color::DarkGray,
    }
}

fn importance_label(imp: &Importance) -> &'static str {
    match imp {
        Importance::Critical => "CRITICAL",
        Importance::High => "HIGH",
        Importance::Medium => "MEDIUM",
        Importance::Low => "LOW",
    }
}

fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "—".into();
    }
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn topic_detail_text(h: &TopicHealth) -> Vec<Line<'static>> {
    let consol_status = if h.needs_consolidation {
        Span::styled(
            "NEEDS CONSOLIDATION",
            Style::default().fg(Color::Red).bold(),
        )
    } else {
        Span::styled("OK", Style::default().fg(Color::Green))
    };

    let oldest = h
        .oldest
        .map(|d| format_local(&d, "%Y-%m-%d %H:%M"))
        .unwrap_or_else(|| "—".into());
    let newest = h
        .newest
        .map(|d| format_local(&d, "%Y-%m-%d %H:%M"))
        .unwrap_or_else(|| "—".into());
    let last_access = h
        .last_accessed
        .map(|d| format_local(&d, "%Y-%m-%d %H:%M"))
        .unwrap_or_else(|| "—".into());

    vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  Topic:         ", Style::default().fg(Color::Cyan).bold()),
            Span::raw(h.topic.clone()),
        ]),
        Line::from(vec![
            Span::styled("  Entries:       ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{}", h.entry_count)),
        ]),
        Line::from(vec![
            Span::styled("  Avg weight:    ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{:.3}", h.avg_weight)),
        ]),
        Line::from(vec![
            Span::styled("  Avg accesses:  ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{:.1}", h.avg_access_count)),
        ]),
        Line::from(vec![
            Span::styled("  Stale entries: ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{}", h.stale_count)),
        ]),
        Line::from(vec![
            Span::styled("  Consolidation: ", Style::default().fg(Color::Cyan)),
            consol_status,
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("  Oldest:        ", Style::default().fg(Color::DarkGray)),
            Span::raw(oldest),
        ]),
        Line::from(vec![
            Span::styled("  Newest:        ", Style::default().fg(Color::DarkGray)),
            Span::raw(newest),
        ]),
        Line::from(vec![
            Span::styled("  Last accessed: ", Style::default().fg(Color::DarkGray)),
            Span::raw(last_access),
        ]),
    ]
}

fn memory_detail_text(m: &Memory) -> Vec<Line<'static>> {
    let imp_color = importance_color(&m.importance);
    let keywords = if m.keywords.is_empty() {
        "—".to_string()
    } else {
        m.keywords.join(", ")
    };

    let mut lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  ID:          ", Style::default().fg(Color::DarkGray)),
            Span::raw(m.id.clone()),
        ]),
        Line::from(vec![
            Span::styled("  Topic:       ", Style::default().fg(Color::Cyan)),
            Span::raw(m.topic.clone()),
        ]),
        Line::from(vec![
            Span::styled("  Importance:  ", Style::default().fg(Color::Cyan)),
            Span::styled(
                importance_label(&m.importance).to_string(),
                Style::default().fg(imp_color).bold(),
            ),
        ]),
        Line::from(vec![
            Span::styled("  Weight:      ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{:.4}", m.weight)),
        ]),
        Line::from(vec![
            Span::styled("  Accesses:    ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{}", m.access_count)),
        ]),
        Line::from(vec![
            Span::styled("  Created:     ", Style::default().fg(Color::DarkGray)),
            Span::raw(format_local(&m.created_at, "%Y-%m-%d %H:%M")),
        ]),
        Line::from(vec![
            Span::styled("  Updated:     ", Style::default().fg(Color::DarkGray)),
            Span::raw(format_local(&m.updated_at, "%Y-%m-%d %H:%M")),
        ]),
        Line::from(vec![
            Span::styled("  Accessed:    ", Style::default().fg(Color::DarkGray)),
            Span::raw(format_local(&m.last_accessed, "%Y-%m-%d %H:%M")),
        ]),
        Line::from(vec![
            Span::styled("  Keywords:    ", Style::default().fg(Color::Cyan)),
            Span::raw(keywords),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "  Content:",
            Style::default().fg(Color::Yellow).bold(),
        )),
        Line::from(""),
    ];

    for line in m.summary.lines() {
        lines.push(Line::from(format!("  {line}")));
    }

    if let Some(ref raw) = m.raw_excerpt {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  Raw excerpt:",
            Style::default().fg(Color::Yellow).bold(),
        )));
        lines.push(Line::from(""));
        for line in raw.lines() {
            lines.push(Line::from(format!("  {line}")));
        }
    }

    lines
}

fn importance_distribution(health: &[TopicHealth]) -> Vec<Line<'static>> {
    if health.is_empty() {
        return vec![Line::from("  No data")];
    }

    let total_entries: usize = health.iter().map(|h| h.entry_count).sum();
    let total_stale: usize = health.iter().map(|h| h.stale_count).sum();
    let needs_consol = health.iter().filter(|h| h.needs_consolidation).count();
    let avg_weight: f32 = health.iter().map(|h| h.avg_weight).sum::<f32>() / health.len() as f32;

    let healthy_pct = if total_entries > 0 {
        ((total_entries - total_stale) as f32 / total_entries as f32 * 100.0) as u32
    } else {
        100
    };

    let bar_width = 30;
    let filled = (healthy_pct as usize * bar_width) / 100;

    let health_color = if healthy_pct >= 80 {
        Color::Green
    } else if healthy_pct >= 50 {
        Color::Yellow
    } else {
        Color::Red
    };

    vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  Total entries:     ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{total_entries}")),
            Span::raw("    "),
            Span::styled("Stale: ", Style::default().fg(Color::Yellow)),
            Span::raw(format!("{total_stale}")),
            Span::raw("    "),
            Span::styled("Need consolidation: ", Style::default().fg(Color::Red)),
            Span::raw(format!("{needs_consol}")),
        ]),
        Line::from(vec![
            Span::styled("  Avg weight:        ", Style::default().fg(Color::Cyan)),
            Span::raw(format!("{avg_weight:.3}")),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("  Health: ", Style::default().fg(Color::Cyan).bold()),
            Span::styled(
                format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled)),
                Style::default().fg(health_color),
            ),
            Span::raw(format!(" {healthy_pct}%")),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #181: Release events on Windows must not trigger actions —
    /// they're the second half of every keystroke and would double-fire
    /// commands like `c`-to-consolidate (which then immediately cancels).
    #[test]
    fn is_actionable_key_drops_release() {
        assert!(!is_actionable_key(KeyEventKind::Release));
    }

    /// Press is the canonical actionable kind on every platform.
    #[test]
    fn is_actionable_key_accepts_press() {
        assert!(is_actionable_key(KeyEventKind::Press));
    }

    /// Repeat must remain actionable so a held arrow key still scrolls
    /// long lists at the OS-driven repeat rate.
    #[test]
    fn is_actionable_key_accepts_repeat() {
        assert!(is_actionable_key(KeyEventKind::Repeat));
    }

    /// Audit regression: the three overlay-drawing functions computed their
    /// centered `Rect` with raw `area.width - N` / `area.height - N`
    /// subtraction (panics on underflow below N cells) and, even where that
    /// held, could still produce a rect extending past the frame on a small
    /// terminal (panics inside ratatui's buffer indexing). A 3x3 terminal is
    /// smaller than every hardcoded margin/height in all three functions.
    #[test]
    fn overlays_do_not_panic_on_a_tiny_terminal() {
        use ratatui::backend::TestBackend;
        let backend = TestBackend::new(3, 3);
        let mut terminal = Terminal::new(backend).unwrap();

        let store = Store::in_memory().unwrap();
        let mut app = App::new(&store, None, None).unwrap();
        // draw_confirm_overlay early-returns on Confirm::None (App::new's
        // default) — set a real variant so the Rect computation actually
        // runs and the underflow bug would actually be exercised.
        app.confirm = Confirm::PruneStale;

        terminal.draw(draw_help_overlay).unwrap();
        terminal.draw(|f| draw_confirm_overlay(f, &app)).unwrap();
        terminal.draw(|f| draw_search_overlay(f, &mut app)).unwrap();
    }

    /// Same as above but at 0x0 — the degenerate extreme (`area.width - 4`
    /// underflows immediately with no room to spare at all).
    #[test]
    fn overlays_do_not_panic_on_a_zero_sized_terminal() {
        use ratatui::backend::TestBackend;
        let backend = TestBackend::new(0, 0);
        let mut terminal = Terminal::new(backend).unwrap();

        let store = Store::in_memory().unwrap();
        let mut app = App::new(&store, None, None).unwrap();
        app.confirm = Confirm::PruneStale;

        terminal.draw(draw_help_overlay).unwrap();
        terminal.draw(|f| draw_confirm_overlay(f, &app)).unwrap();
        terminal.draw(|f| draw_search_overlay(f, &mut app)).unwrap();
    }

    /// Audit regression: `refresh()` updated stats/topics/health/memoirs but
    /// never reloaded the currently-open Memories list, so applying an
    /// action (decay, delete, consolidate) while a topic was open left the
    /// displayed memories stale versus the store until the user switched
    /// topics and back.
    #[test]
    fn refresh_reloads_the_open_topic_memories_list() {
        let store = Store::in_memory().unwrap();
        store
            .store(Memory::new(
                "smoke".into(),
                "first".into(),
                Importance::Medium,
            ))
            .unwrap();
        let mut app = App::new(&store, None, None).unwrap();
        app.topic_state.select(Some(0));
        app.load_topic_memories(&store);
        assert_eq!(app.memories.len(), 1);

        store
            .store(Memory::new(
                "smoke".into(),
                "second".into(),
                Importance::Medium,
            ))
            .unwrap();
        app.refresh(&store, None);
        assert_eq!(
            app.memories.len(),
            2,
            "refresh() must reload the open topic's memories, not just stats/topics/health"
        );
    }

    /// The Graph tab must stay usable on a store far larger than a terminal
    /// can draw: it lays out at most GRAPH_MAX_NODES memories (the heaviest
    /// ones), every one of them inside the window the canvas shows at
    /// zoom 1.0, and it reports the real total.
    #[test]
    fn graph_tab_caps_nodes_to_the_heaviest_and_keeps_them_in_view() {
        let store = Store::in_memory().unwrap();
        let extra = 20;
        for i in 0..GRAPH_MAX_NODES + extra {
            let mut m = Memory::new("t".into(), format!("m{i}"), Importance::Medium);
            // The first `extra` stored are the lightest: they must be the
            // ones left out.
            m.weight = if i < extra { 0.1 } else { 0.9 };
            store.store(m).unwrap();
        }
        let mut app = App::new(&store, None, None).unwrap();
        app.load_graph(&store);

        assert_eq!(app.graph.total, GRAPH_MAX_NODES + extra);
        assert_eq!(app.graph.nodes.len(), GRAPH_MAX_NODES);
        assert!(app.graph.nodes.iter().all(|m| m.weight > 0.5));
        assert_eq!(app.graph.positions.len(), GRAPH_MAX_NODES);
        assert!(
            app.graph
                .positions
                .iter()
                .all(|p| p.0.abs() <= 1.0 + 1e-9 && p.1.abs() <= 1.0 + 1e-9),
            "every node must fall inside the [-1.4, 1.4] window drawn at zoom 1.0"
        );
    }

    /// The 30s auto-refresh used to rebuild the graph (a full-store scan
    /// plus an O(n^2) layout) while the tab was open, resetting zoom and
    /// selection each time. refresh() must leave an on-screen graph alone,
    /// and an explicit reload must keep the user's view.
    #[test]
    fn refresh_leaves_the_open_graph_alone_and_reload_keeps_the_view() {
        let store = Store::in_memory().unwrap();
        for i in 0..5 {
            store
                .store(Memory::new("t".into(), format!("m{i}"), Importance::Medium))
                .unwrap();
        }
        let mut app = App::new(&store, None, None).unwrap();
        app.tab = TAB_GRAPH;
        app.load_graph(&store);
        app.graph.zoom = 2.5;
        app.graph.selected = 3;
        let selected_id = app.graph.nodes[3].id.clone();

        store
            .store(Memory::new("t".into(), "new".into(), Importance::Medium))
            .unwrap();
        app.refresh(&store, None);
        assert!(
            app.graph.loaded,
            "refresh() must not invalidate the open graph"
        );
        assert_eq!(app.graph.nodes.len(), 5);

        // What the `r` key does on the Graph tab.
        app.graph.loaded = false;
        app.load_graph(&store);
        assert_eq!(app.graph.nodes.len(), 6);
        assert_eq!(app.graph.zoom, 2.5);
        assert_eq!(app.graph.nodes[app.graph.selected].id, selected_id);

        // Off the tab, refresh() marks it stale so the next visit reloads.
        app.tab = TAB_OVERVIEW;
        app.refresh(&store, None);
        assert!(!app.graph.loaded);
    }

    /// Audit regression: deleting a memory selected from the Search overlay
    /// only reloaded the Memories tab's list — the deleted entry stayed
    /// visible (and re-selectable) in the still-open search overlay.
    #[test]
    fn deleting_a_memory_removes_it_from_search_results_too() {
        let store = Store::in_memory().unwrap();
        let id = store
            .store(Memory::new(
                "smoke".into(),
                "to be deleted".into(),
                Importance::Medium,
            ))
            .unwrap();
        let mut app = App::new(&store, None, None).unwrap();
        app.search_results = vec![store.get(&id).unwrap().unwrap()];
        app.search_state.select(Some(0));

        app.confirm = Confirm::DeleteMemory {
            id: id.clone(),
            summary: "to be deleted".into(),
        };
        execute_confirm(&mut app, &store, None);

        assert!(
            app.search_results.iter().all(|m| m.id != id),
            "deleted memory must be purged from search_results, not just the Memories list"
        );
        assert_eq!(app.search_state.selected(), None);
    }

    /// Audit regression: the Topic Detail panel indexed `app.health` by the
    /// same position as `app.topic_state`, but `load_health` silently drops
    /// any topic whose `topic_health()` call failed — shifting every later
    /// entry left by one and showing the wrong topic's stats. Matching by
    /// topic name (as done in draw_topics) is correct regardless of gaps.
    #[test]
    fn topic_health_lookup_is_by_name_not_position() {
        let store = Store::in_memory().unwrap();
        store
            .store(Memory::new("alpha".into(), "a".into(), Importance::Medium))
            .unwrap();
        store
            .store(Memory::new("beta".into(), "b".into(), Importance::Medium))
            .unwrap();
        let mut app = App::new(&store, None, None).unwrap();
        // topics is alpha-sorted by list_topics; simulate load_health having
        // dropped the first entry (as it would on a failed topic_health call)
        // by removing it directly, so `health[0]` is now "beta"'s data at
        // the position where "alpha"'s data used to be.
        app.health.retain(|h| h.topic != "alpha");
        assert_eq!(app.health.len(), 1);
        assert_eq!(app.health[0].topic, "beta");

        // Select whichever topic is "alpha" and confirm the *actual*
        // lookup method draw_topics calls resolves to no data (not "beta"'s
        // data at index 0).
        let alpha_idx = app.topics.iter().position(|(t, _)| t == "alpha").unwrap();
        app.topic_state.select(Some(alpha_idx));
        assert!(
            app.selected_topic_health().is_none(),
            "must not resolve alpha's slot to beta's health data by position"
        );

        // Sanity: a topic whose health *is* present still resolves.
        let beta_idx = app.topics.iter().position(|(t, _)| t == "beta").unwrap();
        app.topic_state.select(Some(beta_idx));
        assert_eq!(
            app.selected_topic_health().map(|h| h.topic.as_str()),
            Some("beta")
        );
    }

    /// Manual-testing finding: the TUI's own consolidate action (`c` on the
    /// Topics/Health tab) never had an embedder threaded through to it at
    /// all — a fourth independent instance of the bug fixed in
    /// cmd_consolidate/tool_consolidate/handle_consolidate (#400, #402).
    #[test]
    fn consolidate_action_attaches_an_embedding_to_the_merged_memory() {
        struct StubEmbedder;
        impl Embedder for StubEmbedder {
            fn embed(&self, _text: &str) -> icm_core::IcmResult<Vec<f32>> {
                Ok(vec![0.2_f32; 64])
            }
            fn embed_batch(&self, texts: &[&str]) -> icm_core::IcmResult<Vec<Vec<f32>>> {
                texts.iter().map(|t| self.embed(t)).collect()
            }
            fn dimensions(&self) -> usize {
                64
            }
        }

        let store = Store::in_memory_with_dims(64).unwrap();
        store
            .store(Memory::new(
                "smoke".into(),
                "expendable 1".into(),
                Importance::Medium,
            ))
            .unwrap();
        store
            .store(Memory::new(
                "smoke".into(),
                "expendable 2".into(),
                Importance::Medium,
            ))
            .unwrap();

        let embedder = StubEmbedder;
        let mut app = App::new(&store, None, Some(&embedder)).unwrap();
        app.confirm = Confirm::ConsolidateTopic {
            topic: "smoke".into(),
        };
        execute_confirm(&mut app, &store, None);

        let memories = store.get_by_topic("smoke").unwrap();
        assert_eq!(memories.len(), 1);
        assert!(
            memories[0].embedding.is_some(),
            "consolidated memory must have an embedding attached"
        );
    }

    /// A summarizer that is configured but fails must cost nothing: the
    /// consolidate action used to fall back to a join cut at 500 characters
    /// and delete the originals, under a green "Consolidated" status. The
    /// provider here fails before any network (its key variable is unset).
    #[test]
    fn consolidate_action_keeps_the_originals_when_the_summarizer_fails() {
        for (provider, api_key_env) in [
            ("anthropic", "ICM_TEST_KEY_THAT_IS_NEVER_SET"),
            ("openai", "sk-pasted-NotARealKey"),
            ("not-a-provider", ""),
        ] {
            let store = Store::in_memory().unwrap();
            for i in 0..6 {
                store
                    .store(Memory::new(
                        "solo".into(),
                        format!("MARKER{i} {}", "decision text ".repeat(20)),
                        Importance::Medium,
                    ))
                    .unwrap();
            }
            let mut app = App::new(&store, None, None).unwrap();
            app.summarizer_cfg = crate::config::SummarizerConfig {
                provider: provider.into(),
                model: "m".into(),
                api_key_env: api_key_env.into(),
                base_url: "http://127.0.0.1:1".into(),
                ..crate::config::SummarizerConfig::default()
            };
            app.confirm = Confirm::ConsolidateTopic {
                topic: "solo".into(),
            };
            execute_confirm(&mut app, &store, None);

            let after = store.get_by_topic("solo").unwrap();
            assert_eq!(after.len(), 6, "{provider}: originals must survive");
            let status = app.status.as_ref().expect("a status is shown");
            assert!(
                status
                    .text
                    .starts_with("Consolidation failed, nothing changed"),
                "{provider}: {}",
                status.text
            );
            assert_eq!(status.style.fg, Some(Color::Red), "{provider}");
        }
    }

    /// An unreadable config is not "provider = none".
    #[test]
    fn consolidate_action_refuses_to_run_on_a_config_that_did_not_load() {
        let store = Store::in_memory().unwrap();
        for text in ["a", "b"] {
            store
                .store(Memory::new("t".into(), text.into(), Importance::Medium))
                .unwrap();
        }
        let mut app = App::new(&store, None, None).unwrap();
        app.summarizer_cfg_error = Some("invalid TOML".into());
        app.confirm = Confirm::ConsolidateTopic { topic: "t".into() };
        execute_confirm(&mut app, &store, None);
        assert_eq!(store.get_by_topic("t").unwrap().len(), 2);
        assert!(app.status.as_ref().unwrap().text.contains("invalid TOML"));
    }

    /// `provider = "none"`: the lexical join keeps every fact, as the CLI's
    /// does. It used to be cut at 500 characters before the originals were
    /// deleted.
    #[test]
    fn consolidate_action_lexical_join_is_not_truncated() {
        let store = Store::in_memory().unwrap();
        for i in 0..6 {
            store
                .store(Memory::new(
                    "solo".into(),
                    format!("MARKER{i} {}", "decision text ".repeat(20)),
                    Importance::Medium,
                ))
                .unwrap();
        }
        let mut app = App::new(&store, None, None).unwrap();
        app.confirm = Confirm::ConsolidateTopic {
            topic: "solo".into(),
        };
        execute_confirm(&mut app, &store, None);

        let after = store.get_by_topic("solo").unwrap();
        assert_eq!(after.len(), 1);
        for i in 0..6 {
            assert!(
                after[0].summary.contains(&format!("MARKER{i}")),
                "fact {i} lost: {} chars kept",
                after[0].summary.len()
            );
        }
    }

    /// The store reads a topic 500 memories at a time: the action replaces
    /// the 500 it read and leaves the rest, instead of deleting the topic.
    #[test]
    fn consolidate_action_only_replaces_the_memories_it_read() {
        let store = Store::in_memory().unwrap();
        for i in 0..520 {
            store
                .store(Memory::new(
                    "many".into(),
                    format!("fact {i:03};"),
                    Importance::Medium,
                ))
                .unwrap();
        }
        let mut app = App::new(&store, None, None).unwrap();
        app.confirm = Confirm::ConsolidateTopic {
            topic: "many".into(),
        };
        execute_confirm(&mut app, &store, None);

        assert_eq!(store.count_by_topic("many").unwrap(), 21);
        let status = &app.status.as_ref().unwrap().text;
        assert!(status.contains("500 of 520"), "{status}");
        let everything: String = store
            .get_by_topic("many")
            .unwrap()
            .into_iter()
            .map(|m| m.summary)
            .collect();
        for i in 0..520 {
            assert!(
                everything.contains(&format!("fact {i:03};")),
                "fact {i} lost"
            );
        }
    }

    /// The same through a real HTTP error rather than a provider that
    /// cannot even start: a 401 from a loopback listener.
    #[test]
    fn consolidate_action_keeps_the_originals_when_the_provider_answers_with_an_error() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (called_tx, called_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            // Read the whole request (headers + content-length body).
            loop {
                let n = stream.read(&mut buf).unwrap();
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
                if let Some(head_end) = text.find("\r\n\r\n") {
                    let length: usize = text[..head_end]
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    if raw.len() >= head_end + 4 + length || n == 0 {
                        break;
                    }
                }
            }
            let _ = called_tx.send(());
            let body = r#"{"error":{"message":"invalid key"}}"#;
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        });

        let store = Store::in_memory().unwrap();
        for i in 0..4 {
            store
                .store(Memory::new(
                    "solo".into(),
                    format!("fact {i}"),
                    Importance::Medium,
                ))
                .unwrap();
        }
        let var = "ICM_TEST_TUI_CONSOLIDATE_401_KEY";
        unsafe { std::env::set_var(var, "placeholder-not-a-real-key") };
        let mut app = App::new(&store, None, None).unwrap();
        app.summarizer_cfg = crate::config::SummarizerConfig {
            provider: "openai".into(),
            model: "m".into(),
            api_key_env: var.into(),
            base_url,
            ..crate::config::SummarizerConfig::default()
        };
        app.confirm = Confirm::ConsolidateTopic {
            topic: "solo".into(),
        };
        execute_confirm(&mut app, &store, None);
        unsafe { std::env::remove_var(var) };

        called_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the provider was never called");
        assert_eq!(store.get_by_topic("solo").unwrap().len(), 4);
        let status = app.status.as_ref().expect("a status is shown");
        assert!(status.text.contains("HTTP 401"), "{}", status.text);
        assert_eq!(status.style.fg, Some(Color::Red));
    }

    /// The summary keeps the highest importance of what it replaces. It was
    /// always written `medium`: a topic of `high` decisions dropped out of
    /// the wake-up pack and its only memory became prunable.
    #[test]
    fn consolidate_action_keeps_the_importance_of_what_it_replaces() {
        let store = Store::in_memory().unwrap();
        for i in 0..4 {
            store
                .store(Memory::new(
                    "decisions".into(),
                    format!("decision {i}"),
                    if i == 0 {
                        Importance::Low
                    } else {
                        Importance::High
                    },
                ))
                .unwrap();
        }
        let mut app = App::new(&store, None, None).unwrap();
        app.confirm = Confirm::ConsolidateTopic {
            topic: "decisions".into(),
        };
        execute_confirm(&mut app, &store, None);

        let after = store.get_by_topic("decisions").unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].importance, Importance::High);
    }
}
