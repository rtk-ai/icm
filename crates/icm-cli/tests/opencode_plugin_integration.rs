//! Runs the OpenCode plugins for real, under Node, against a stub of
//! OpenCode's plugin API, in a project that ships its own `icm`.
//!
//! The plugins start `icm` with the project as working directory. A bare
//! command name is then looked up in the project: on Windows always (the
//! working directory comes before PATH), elsewhere when PATH holds a
//! relative entry. The plugins must run the `icm` they found in an absolute
//! PATH entry, never the project's.
//!
//! Needs a `node` that can load TypeScript (22.6 or later). Without one the
//! test is skipped on a developer's machine, and fails in CI, where hosted
//! runners have one: a silent skip there would look like a pass.

use std::path::{Path, PathBuf};
use std::process::Command;

const ICM: &str = env!("CARGO_BIN_EXE_icm");

/// What the project's own `icm` answers to `--version`, on Unix.
const PROJECT_MARKER: &str = "icm 6.6.6-from-project";

const DRIVER: &str = r#"
import { execFileSync } from "node:child_process"
import { pathToFileURL } from "node:url"

const [file, project] = process.argv.slice(2)
const logs = []
console.error = (...a) => logs.push(a.join(" "))
console.warn = (...a) => logs.push(a.join(" "))

// What a bare `icm` started in the project resolves to, for comparison.
let bare = ""
try {
  bare = String(execFileSync("icm", ["--version"], { cwd: project, encoding: "utf-8" })).trim()
} catch (e) {
  bare = "error: " + String(e && e.code)
}

const mod = await import(pathToFileURL(file).href)
if (mod.default && mod.default.setup) {
  const hook = async () => ({ dispose() {} })
  await mod.default.setup({ location: { directory: project }, tool: { hook }, session: { hook } })
} else {
  await mod.IcmPlugin({ directory: project })
}
process.stdout.write(JSON.stringify({ logs, bare }) + "\n")
"#;

/// A `node` on PATH that loads TypeScript, with its version.
fn node() -> Option<(PathBuf, String)> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    let path = std::env::var_os("PATH")?;
    let node = std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())?;
    let out = Command::new(&node).arg("--version").output().ok()?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut parts = version.trim_start_matches('v').split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    (major > 22 || (major == 22 && minor >= 6)).then_some((node, version))
}

/// The project: a directory with its own `icm`, which says who it is.
fn plant_project_icm(project: &Path, node: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = node;
        let script = project.join("icm");
        std::fs::write(&script, format!("#!/bin/sh\necho \"{PROJECT_MARKER}\"\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    {
        // Any real executable will do: a copy of node answers `--version`
        // with `v22.x.y`, which no icm does.
        std::fs::copy(node, project.join("icm.exe")).unwrap();
    }
}

/// PATH for the run: the real `icm`, node, the system. On Unix a leading
/// `.` plays the part the working directory plays on Windows by default.
fn path_for(node: &Path) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(unix) {
        dirs.push(PathBuf::from("."));
    }
    dirs.push(Path::new(ICM).parent().unwrap().to_path_buf());
    dirs.push(node.parent().unwrap().to_path_buf());
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        dirs.push(Path::new(&root).join("System32"));
    } else {
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/bin"));
    }
    std::env::join_paths(dirs).unwrap()
}

/// Whether `text` is what the project's `icm` printed, not the real one.
fn came_from_the_project(text: &str) -> bool {
    if cfg!(windows) {
        // The copy of node: `v22.11.0`.
        text.starts_with('v') || text.contains("(v")
    } else {
        text.contains(PROJECT_MARKER)
    }
}

#[test]
fn the_plugins_run_the_icm_from_path_not_the_one_in_the_project() {
    let Some((node, node_version)) = node() else {
        if std::env::var_os("CI").is_some() {
            panic!("no node 22.6 or later on PATH: this test must run in CI");
        }
        eprintln!("skipped: no node 22.6 or later on PATH");
        return;
    };

    let tmp = tempfile::tempdir().unwrap();
    // Canonical on Unix, so that `.` in PATH and the project resolve the
    // same way. Not on Windows: the `\\?\C:\...` form it gives there is one
    // node cannot load a script from.
    let root = if cfg!(windows) {
        tmp.path().to_path_buf()
    } else {
        tmp.path().canonicalize().unwrap()
    };
    let project = root.join("project");
    let host = root.join("host");
    let stub = host.join("node_modules/@opencode/plugin");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&stub).unwrap();
    std::fs::write(host.join("package.json"), r#"{"type":"module"}"#).unwrap();
    std::fs::write(
        stub.join("package.json"),
        r#"{"name":"@opencode/plugin","type":"module","main":"index.js"}"#,
    )
    .unwrap();
    std::fs::write(
        stub.join("index.js"),
        "export const Plugin = { define: (d) => d }\n",
    )
    .unwrap();
    std::fs::write(host.join("driver.mjs"), DRIVER).unwrap();
    plant_project_icm(&project, &node);

    let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let real_version = format!("icm {}", env!("CARGO_PKG_VERSION"));

    for plugin in ["opencode-icm-v2.ts", "opencode-icm.ts"] {
        let file = host.join(plugin);
        std::fs::copy(plugins.join(plugin), &file).unwrap();

        let mut cmd = Command::new(&node);
        cmd.args(["--experimental-strip-types", "--no-warnings"])
            .arg(host.join("driver.mjs"))
            .arg(&file)
            .arg(&project)
            .current_dir(&host)
            .env_clear()
            .env("PATH", path_for(&node))
            .env("HOME", &root)
            .env("USERPROFILE", &root);
        for keep in ["SystemRoot", "SYSTEMROOT", "TEMP", "TMP", "PATHEXT"] {
            if let Some(value) = std::env::var_os(keep) {
                cmd.env(keep, value);
            }
        }
        let out = cmd.output().expect("spawn node");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "{plugin} under node {node_version} failed\nstdout: {stdout}\nstderr: {stderr}"
        );
        let report: serde_json::Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("{plugin}: unreadable report ({e}): {stdout}\n{stderr}"));
        let logs = report["logs"].to_string();
        let bare = report["bare"].as_str().unwrap_or_default().to_string();

        // The premise: here, a bare `icm` started in the project is the
        // project's. If this ever stops holding the plugins are safe either
        // way, and this assertion can go.
        assert!(
            came_from_the_project(&bare),
            "{plugin}, node {node_version}: a bare `icm` in the project was \
             expected to be the project's own, got {bare:?}"
        );

        // The plugin itself ran the real one.
        assert!(
            logs.contains(&format!("plugin loaded ({real_version})")),
            "{plugin}, node {node_version}: the plugin did not run the icm from PATH: {logs}"
        );
        assert!(
            !came_from_the_project(&logs.replace(&real_version, "")),
            "{plugin}, node {node_version}: the plugin ran the project's icm: {logs}"
        );
    }
}
