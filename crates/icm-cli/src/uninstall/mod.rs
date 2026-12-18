//! Reverse `icm init`: remove every configuration mutation across detected
//! AI tools, with timestamped backups, dry-run preview, audit, and check.
//!
//! Issue #229: <https://github.com/rtk-ai/icm/issues/229>.
//!
//! See the crate-level docs at `crates/icm-cli/src/uninstall/locations.rs`
//! for the catalog of paths mirrored from `cmd_init`. The high-level flow
//! is `build_locations -> discover::scan -> report or mutate -> verify`.

use std::path::PathBuf;

use anyhow::Result;
use clap::Args;

pub(crate) mod backup;
pub(crate) mod discover;
pub(crate) mod formats;
pub(crate) mod locations;
pub(crate) mod mutate;
pub(crate) mod process;
pub(crate) mod report;
pub(crate) mod scan_dir;

/// Write `content` to `path` atomically: write to a temp file in the same
/// directory, then rename over the target. A crash or kill mid-write
/// leaves either the old file fully intact or the new one fully written —
/// never a truncated/corrupted file (audit finding: `formats.rs`/
/// `backup.rs` both used plain `fs::write`, truncate-then-write, which can
/// leave the user's real settings.json/config.toml or our own backup
/// manifest half-written on a crash).
///
/// The temp file sits next to `path`, and that directory can be one somebody
/// else filled: `icm uninstall` rewrites `AGENTS.md`, `CLAUDE.md` and the
/// like in the current project. So the temp file is always a file this call
/// creates itself, under a name that cannot be guessed. An entry already at
/// that name, a symbolic link included, is never opened, written through or
/// removed: another name is tried instead.
///
/// The new file takes the permissions of the one it replaces, so a config
/// its owner made private stays private.
pub(crate) fn atomic_write(path: &std::path::Path, content: &[u8]) -> std::io::Result<()> {
    atomic_write_with(path, content, temp_suffixes())
}

/// How many temp names one write tries before giving up.
const TEMP_NAME_ATTEMPTS: usize = 8;

/// Suffixes for the temp file of one write, different on every call and in
/// every process.
fn temp_suffixes() -> impl Iterator<Item = String> {
    use std::hash::{BuildHasher, Hasher};
    // `RandomState` is seeded from the system's random source. A guessed name
    // would only make the write try the next one, never follow what is there.
    let seed = std::collections::hash_map::RandomState::new();
    (0..TEMP_NAME_ATTEMPTS).map(move |attempt| {
        let mut hasher = seed.build_hasher();
        hasher.write_usize(attempt);
        format!("{:016x}", hasher.finish())
    })
}

/// [`atomic_write`] with the temp-name suffixes given by the caller.
fn atomic_write_with(
    path: &std::path::Path,
    content: &[u8],
    suffixes: impl Iterator<Item = String>,
) -> std::io::Result<()> {
    use std::io::Write;

    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} has no file name", path.display()),
        )
    })?;
    // Permissions of the file being replaced, when there is one.
    let replaced = std::fs::metadata(path).ok().map(|m| m.permissions());

    for suffix in suffixes {
        let mut tmp_name = file_name.to_os_string();
        tmp_name.push(".icm-tmp.");
        tmp_name.push(suffix);
        let tmp_path = path.with_file_name(tmp_name);

        let mut file = match create_temp_file(&tmp_path, replaced.as_ref()) {
            Ok(file) => file,
            // Something is already there. It is not ours: leave it alone.
            // The entry is looked up instead of trusting the error kind:
            // Windows reports a directory at that name as a permission error.
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    || std::fs::symlink_metadata(&tmp_path).is_ok() =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        let written = file.write_all(content).and_then(|()| file.flush());
        drop(file);
        let result = written.and_then(|()| std::fs::rename(&tmp_path, path));
        if result.is_err() {
            // The temp file is the one created above: removing it is safe.
            let _ = std::fs::remove_file(&tmp_path);
        }
        return result;
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("no free temp file name next to {}", path.display()),
    ))
}

/// Create the temp file, and only create it: `create_new` fails on any
/// existing entry and does not follow a symbolic link. With `replaced`, the
/// file never has wider permissions than the file it is about to replace.
fn create_temp_file(
    tmp_path: &std::path::Path,
    replaced: Option<&std::fs::Permissions>,
) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let mode = replaced.map(|p| {
        use std::os::unix::fs::PermissionsExt;
        p.mode() & 0o777
    });
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    let file = options.open(tmp_path)?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        // The umask may have narrowed the mode asked for at creation.
        if let Err(e) = file.set_permissions(std::fs::Permissions::from_mode(mode)) {
            drop(file);
            let _ = std::fs::remove_file(tmp_path);
            return Err(e);
        }
    }
    #[cfg(not(unix))]
    let _ = replaced;
    Ok(file)
}

/// CLI surface for `icm uninstall`. Kept here so the rest of the crate only
/// imports `UninstallOpts` from this module.
#[derive(Args, Debug, Clone)]
pub struct UninstallOpts {
    /// Preview removals without modifying anything. Always exits 0.
    #[arg(long)]
    pub dry_run: bool,

    /// Group output by file with full discovery detail. Read-only, exits 0.
    #[arg(long)]
    pub audit: bool,

    /// Exit 0 iff no ICM residue is found. No mutation, no backup.
    #[arg(long)]
    pub check: bool,

    /// Also delete the SQLite memory database and the fastembed model cache.
    /// Off by default — your personal memories are preserved.
    #[arg(long)]
    pub purge_data: bool,

    /// Additionally scan this project tree for free-form ICM references in
    /// instruction files (CLAUDE.md, AGENTS.md, .windsurfrules, etc.).
    #[arg(long, value_name = "PATH")]
    pub scan_dir: Option<PathBuf>,

    /// Skip the interactive confirmation prompt.
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Override the backup root. Defaults to
    /// `<icm-data-dir>/uninstall-backups/<ts>/` (resolved by
    /// `directories::ProjectDirs` so the location follows each OS:
    /// `~/.local/share/icm/` on Linux/WSL, `~/Library/Application Support/dev.icm.icm/`
    /// on macOS, `%APPDATA%\icm\icm\data\` on Windows).
    #[arg(long, value_name = "PATH")]
    pub backup_dir: Option<PathBuf>,

    /// Disable backups entirely. Not recommended.
    #[arg(long)]
    pub no_backup: bool,
}

/// Exit codes published in `--help`.
///
/// | code | meaning |
/// |------|---------|
/// | 0    | clean / dry-run / audit succeeded |
/// | 1    | `--check` found residue |
/// | 2    | user declined the confirmation prompt |
/// | 3    | partial success — residue remains after mutation (e.g. ambiguous YAML) |
/// | 4    | I/O or parse error during mutation |
pub mod exit_codes {
    pub const CLEAN: i32 = 0;
    pub const CHECK_RESIDUE: i32 = 1;
    pub const USER_DECLINED: i32 = 2;
    pub const PARTIAL: i32 = 3;
    pub const MUTATION_ERROR: i32 = 4;
}

/// Entry point. Returns the process exit code; the caller is responsible
/// for invoking `std::process::exit`.
pub fn run(opts: UninstallOpts) -> Result<i32> {
    let dirs = locations::DirContext::from_env()?;
    let specs = locations::build_locations(&dirs);
    let mut plan = discover::scan(&specs, opts.purge_data)?;
    if let Some(dir) = opts.scan_dir.as_deref() {
        plan.scan_dir_hits = scan_dir::scan_dir(dir)?;
    }
    // Process detection only matters when --purge-data is about to
    // delete the SQLite DB underneath a live `icm serve` (WAL
    // corruption risk). Skip it otherwise — most users run in
    // --mode standard which never spawns `icm serve`.
    if opts.purge_data {
        let detection = process::detect_icm_serve();
        plan.processes = detection.processes;
        plan.process_detection_unsupported = detection.unsupported;
    }

    // --- Read-only modes ---
    if opts.check {
        return Ok(report::print_check(&plan));
    }
    if opts.audit {
        report::print_audit(&plan, "ICM uninstall audit", opts.purge_data);
        return Ok(exit_codes::CLEAN);
    }
    if opts.dry_run {
        report::print_audit(&plan, "ICM uninstall (dry run)", opts.purge_data);
        return Ok(exit_codes::CLEAN);
    }

    // --- Mutating run ---
    if plan.is_empty() {
        println!("Nothing to uninstall — already clean.");
        return Ok(exit_codes::CLEAN);
    }
    report::print_audit(&plan, "ICM uninstall plan", opts.purge_data);

    if !opts.yes && !mutate::confirm("Proceed with removal?") {
        println!("Aborted (no changes made).");
        return Ok(exit_codes::USER_DECLINED);
    }

    // Resolve the default backup root via ProjectDirs so the layout
    // follows each OS's convention (XDG on Linux/WSL, Application
    // Support on macOS, AppData/Roaming on Windows). Falls back to a
    // dotfile at $HOME when ProjectDirs is unavailable (stripped
    // sandboxes without standard env vars).
    let default_backup_base = locations::icm_data_dir()
        .map(|d| d.join("uninstall-backups"))
        .unwrap_or_else(|| dirs.home.join(".icm-uninstall-backups"));

    let mut backup_session: Option<backup::BackupSession> = if opts.no_backup {
        None
    } else {
        Some(backup::BackupSession::new(
            opts.backup_dir.as_deref(),
            &default_backup_base,
        )?)
    };

    let mut summary = mutate::ApplySummary::default();
    let outcomes = mutate::apply(&plan, &specs, &mut backup_session);
    for o in &outcomes {
        summary.record(o);
    }

    // Persist the manifest **before** any --purge-data step: when the
    // default backup root lives under the data dir we're about to delete,
    // we want the manifest to have been written at least once before
    // the recursive remove takes the whole tree.
    if let Some(b) = &backup_session {
        b.commit_manifest()?;
    }

    if opts.purge_data {
        // Refuse to purge while `icm serve` is running unless the user
        // explicitly opted in via `-y`. Serve keeps the SQLite DB open
        // via WAL; deleting underneath it can corrupt cross-session
        // neighbour processes. Audit finding: process detection isn't
        // implemented on every platform (Windows/BSD) and can fail even
        // where it is (e.g. `/proc` unreadable) — `process_detection_unsupported`
        // must gate this the same as "a process was found," or an empty
        // list silently defeats the only safeguard here.
        if should_refuse_purge(&plan, opts.yes) {
            println!();
            if plan.process_detection_unsupported {
                println!(
                    "Refusing to --purge-data: `icm serve` process detection isn't \
                    supported on this platform, so we can't confirm none is running. \
                    Stop any `icm serve` process yourself, then pass -y to override."
                );
            } else {
                println!(
                    "Refusing to --purge-data: {} `icm serve` process(es) detected. \
                    Stop them with `pkill -f 'icm serve'` (or pass -y to override at your own risk).",
                    plan.processes.len()
                );
            }
            for p in &plan.processes {
                println!("  pid={:<6} {}", p.pid, p.cmdline);
            }
        } else {
            if !plan.processes.is_empty() {
                println!();
                println!(
                    "WARNING: {} `icm serve` process(es) still running — \
                    purging the DB anyway because -y was passed.",
                    plan.processes.len()
                );
            } else if plan.process_detection_unsupported {
                println!();
                println!(
                    "WARNING: process detection isn't supported on this platform — \
                    purging the DB anyway because -y was passed. Make sure `icm serve` \
                    isn't running."
                );
            }
            let purge_outcomes = mutate::purge_data(&plan, &mut backup_session);
            for o in &purge_outcomes {
                summary.record(o);
            }
        }
    }

    // Verify pass: rescan to detect any residue (ambiguous YAML, parse
    // errors that skipped a file, etc.).
    let after = discover::scan(&specs, opts.purge_data)?;
    let exit = report::print_apply_summary(
        &outcomes,
        &summary,
        backup_session.as_ref().map(|b| b.root()),
        after.total_hits(),
    );
    Ok(exit)
}

/// Whether `--purge-data` must refuse: a live `icm serve` was detected, or
/// detection wasn't possible at all (audit finding — an empty process list
/// is otherwise indistinguishable from "confirmed nothing running"), and
/// the user hasn't passed `-y` to override.
fn should_refuse_purge(plan: &discover::RemovalPlan, yes: bool) -> bool {
    (!plan.processes.is_empty() || plan.process_detection_unsupported) && !yes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uninstall::discover::RunningProcess;

    #[test]
    fn should_refuse_purge_when_a_process_is_detected() {
        let mut plan = discover::RemovalPlan::default();
        plan.processes.push(RunningProcess {
            pid: 1234,
            cmdline: "icm serve".into(),
        });
        assert!(should_refuse_purge(&plan, false));
        assert!(!should_refuse_purge(&plan, true), "-y must override");
    }

    /// Audit regression: detection-unsupported must refuse by default, the
    /// same as a confirmed-running process — not be treated as "confirmed
    /// nothing running" just because the list happens to be empty.
    #[test]
    fn should_refuse_purge_when_detection_is_unsupported() {
        let plan = discover::RemovalPlan {
            process_detection_unsupported: true,
            ..Default::default()
        };
        assert!(should_refuse_purge(&plan, false));
        assert!(!should_refuse_purge(&plan, true), "-y must override");
    }

    #[test]
    fn should_not_refuse_purge_when_confirmed_clean() {
        let plan = discover::RemovalPlan::default();
        assert!(!should_refuse_purge(&plan, false));
    }

    /// Names of the entries in `dir`, sorted.
    fn entries(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn suffixes(names: &[&str]) -> impl Iterator<Item = String> {
        names
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn atomic_write_replaces_content_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("target.txt");
        std::fs::write(&path, "v1").unwrap();

        atomic_write(&path, b"v2").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "v2");
        assert_eq!(entries(dir.path()), ["target.txt"]);
    }

    #[test]
    fn atomic_write_creates_a_file_that_was_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.json");

        atomic_write(&path, b"{}").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
        assert_eq!(entries(dir.path()), ["new.json"]);
    }

    #[test]
    fn temp_names_differ_within_a_write_and_between_writes() {
        let first: Vec<String> = temp_suffixes().collect();
        let second: Vec<String> = temp_suffixes().collect();
        assert_eq!(first.len(), TEMP_NAME_ATTEMPTS);
        let mut all: Vec<&String> = first.iter().chain(second.iter()).collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 2 * TEMP_NAME_ATTEMPTS, "{first:?} {second:?}");
    }

    /// The temp file sits in a directory a project may have filled. A
    /// symbolic link waiting at the temp name must not be written through:
    /// the file it points to keeps its content, the link is left where it
    /// is, and the write goes through under another name.
    #[cfg(unix)]
    #[test]
    fn atomic_write_does_not_write_through_a_link_at_the_temp_name() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim.txt");
        std::fs::write(&victim, "ORIGINAL").unwrap();
        let path = dir.path().join("AGENTS.md");
        std::fs::write(&path, "before").unwrap();
        let planted = dir.path().join("AGENTS.md.icm-tmp.aaaa");
        std::os::unix::fs::symlink(&victim, &planted).unwrap();

        atomic_write_with(&path, b"after", suffixes(&["aaaa", "bbbb"])).unwrap();

        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "ORIGINAL");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "after");
        assert!(
            std::fs::symlink_metadata(&path).unwrap().is_file(),
            "the rewritten file is a regular file, not the link"
        );
        assert_eq!(
            entries(dir.path()),
            ["AGENTS.md", "AGENTS.md.icm-tmp.aaaa"],
            "the planted link is not ours to remove, and no temp file is left"
        );
    }

    /// Same for a link that points nowhere yet: nothing is created at its
    /// target.
    #[cfg(unix)]
    #[test]
    fn atomic_write_does_not_create_the_target_of_a_dangling_link() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let absent = outside.path().join("absent.txt");
        let path = dir.path().join("AGENTS.md");
        std::fs::write(&path, "before").unwrap();
        std::os::unix::fs::symlink(&absent, dir.path().join("AGENTS.md.icm-tmp.aaaa")).unwrap();

        atomic_write_with(&path, b"after", suffixes(&["aaaa", "bbbb"])).unwrap();

        assert!(!absent.exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "after");
    }

    /// The name used before this fix was fixed: `<file>.icm-tmp`. A link
    /// left there by a project is no longer on the path of the write.
    #[cfg(unix)]
    #[test]
    fn atomic_write_ignores_a_link_at_the_former_fixed_temp_name() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim.txt");
        std::fs::write(&victim, "ORIGINAL").unwrap();
        let path = dir.path().join("AGENTS.md");
        std::fs::write(&path, "before").unwrap();
        std::os::unix::fs::symlink(&victim, dir.path().join("AGENTS.md.icm-tmp")).unwrap();

        atomic_write(&path, b"after").unwrap();

        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "ORIGINAL");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "after");
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
    }

    /// When every temp name is taken the write fails, and the destination
    /// is untouched since only the final rename ever touches it.
    #[test]
    fn atomic_write_preserves_original_when_no_temp_file_can_be_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("target.txt");
        std::fs::write(&path, "original").unwrap();
        std::fs::create_dir(dir.path().join("target.txt.icm-tmp.aaaa")).unwrap();
        std::fs::write(dir.path().join("target.txt.icm-tmp.bbbb"), "theirs").unwrap();

        let result = atomic_write_with(&path, b"new content", suffixes(&["aaaa", "bbbb"]));

        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("target.txt.icm-tmp.bbbb")).unwrap(),
            "theirs",
            "an entry that was already there is not overwritten"
        );
    }

    /// A config its owner made private (it can hold API keys) must not come
    /// back readable by everyone after a rewrite.
    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_the_permissions_of_the_file_it_replaces() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for mode in [0o600, 0o640, 0o664] {
            let path = dir.path().join(format!("config-{mode:o}.toml"));
            std::fs::write(&path, "api_key = \"k\"").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();

            atomic_write(&path, b"api_key = \"k\"\n").unwrap();

            let after = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(after, mode, "mode {mode:o} became {after:o}");
        }
    }
}
