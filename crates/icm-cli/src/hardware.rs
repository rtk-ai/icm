//! Lightweight cross-platform CPU / GPU / RAM detection used by `icm init`
//! and `icm models` to recommend the best local ONNX model preset without
//! adding external dependencies or network calls.
//!
//! - **macOS**: queries `sysctl` (`machdep.cpu.brand_string` + `hw.memsize`) to
//!   detect Apple Silicon (Metal / CoreML unified memory) vs. Intel Macs.
//! - **Windows**: checks `nvidia-smi` for NVIDIA CUDA GPUs + VRAM, falling back
//!   to `Win32_VideoController` via PowerShell for AMD Radeon / Intel Arc / iGPU.
//! - **Linux**: checks `nvidia-smi`, `/sys/class/drm` PCI vendor IDs
//!   (`0x10de` NVIDIA / `0x1002` AMD), and `/proc/meminfo`.

use std::process::Command;

/// Coarse hardware accelerator class detected on the local host.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[allow(dead_code)] // Each variant is constructed on its target OS + unit tests.
pub enum GpuKind {
    /// Apple Silicon unified-memory GPU (Metal / CoreML).
    AppleSilicon { chip: String },
    /// Discrete NVIDIA GPU (CUDA / TensorRT).
    Nvidia { name: String, vram_mb: Option<u64> },
    /// Discrete AMD Radeon RX / Intel Arc GPU (DirectML / ROCm).
    DiscreteOther { name: String },
    /// CPU-only or basic integrated graphics.
    CpuOnly,
}

/// Recommended local-model hardware tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HardwareTier {
    /// Apple Silicon >= 16 GB or discrete NVIDIA/AMD GPU: best quality models.
    High,
    /// Apple Silicon 8 GB or modern >= 8-core CPU with >= 12 GB RAM.
    Balanced,
    /// Lightweight CPU / low-RAM machines: smallest fast quantized models.
    Light,
}

impl HardwareTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Balanced => "Balanced",
            Self::Light => "Light",
        }
    }

    pub fn preset(self) -> ModelPreset {
        match self {
            Self::High => PRESET_HIGH,
            Self::Balanced => PRESET_BALANCED,
            Self::Light => PRESET_LIGHT,
        }
    }
}

/// Curated trio of local models (Embedding + Reranker + Compressor) for a tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelPreset {
    pub tier: HardwareTier,
    pub label: &'static str,
    pub embedding_alias: &'static str,
    pub embedding_model_id: &'static str,
    pub reranker_alias: &'static str,
    pub compressor_alias: &'static str,
    pub approx_total_size: &'static str,
}

pub const PRESET_HIGH: ModelPreset = ModelPreset {
    tier: HardwareTier::High,
    label: "High (GPU / Apple Silicon >= 16 GB)",
    embedding_alias: "e5-large",
    embedding_model_id: "Qdrant/multilingual-e5-large-onnx",
    reranker_alias: "bge-v2-m3",
    compressor_alias: "llmlingua-2",
    approx_total_size: "~1.3 GB",
};

pub const PRESET_BALANCED: ModelPreset = ModelPreset {
    tier: HardwareTier::Balanced,
    label: "Balanced (CPU modern / Mac 8 GB)",
    embedding_alias: "e5-base",
    embedding_model_id: "intfloat/multilingual-e5-base",
    reranker_alias: "jina-v2-multilingual",
    compressor_alias: "llmlingua-2",
    approx_total_size: "~930 MB",
};

pub const PRESET_LIGHT: ModelPreset = ModelPreset {
    tier: HardwareTier::Light,
    label: "Light (Fast CPU / low RAM)",
    embedding_alias: "e5-small",
    embedding_model_id: "intfloat/multilingual-e5-small",
    reranker_alias: "jina-v1-turbo",
    compressor_alias: "tinybert",
    approx_total_size: "~215 MB",
};

impl ModelPreset {
    /// Returns `true` when `alias` is one of the 3 models in this preset.
    pub fn contains_alias(self, alias: &str) -> bool {
        self.embedding_alias.eq_ignore_ascii_case(alias)
            || self.reranker_alias.eq_ignore_ascii_case(alias)
            || self.compressor_alias.eq_ignore_ascii_case(alias)
    }
}

/// Snapshot of the local machine's hardware profile.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DetectedHardware {
    pub os: &'static str,
    pub arch: &'static str,
    pub cpu_cores: usize,
    pub ram_gb: Option<u64>,
    pub gpu: GpuKind,
    pub tier: HardwareTier,
}

impl DetectedHardware {
    /// Concise human-readable summary for CLI & TUI headers.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match &self.gpu {
            GpuKind::AppleSilicon { chip } => {
                parts.push(format!("{chip} (Metal/CoreML)"));
            }
            GpuKind::Nvidia { name, vram_mb } => {
                if let Some(mb) = vram_mb {
                    let gb = (*mb as f64) / 1024.0;
                    parts.push(format!("{name} ({gb:.0} GB VRAM, NVIDIA)"));
                } else {
                    parts.push(format!("{name} (NVIDIA)"));
                }
            }
            GpuKind::DiscreteOther { name } => {
                parts.push(format!("{name} (GPU)"));
            }
            GpuKind::CpuOnly => {
                parts.push(format!(
                    "{} {} ({} cores)",
                    self.os, self.arch, self.cpu_cores
                ));
            }
        }
        if let Some(ram) = self.ram_gb {
            parts.push(format!("{ram} GB RAM"));
        }
        parts.join(" · ")
    }

    pub fn recommended_preset(&self) -> ModelPreset {
        self.tier.preset()
    }
}

/// Detect the local machine's CPU, RAM, and GPU accelerator (best-effort, fast).
pub fn detect_hardware() -> DetectedHardware {
    let os = if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        std::env::consts::OS
    };
    let arch = std::env::consts::ARCH;
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    let ram_gb = detect_ram_gb();
    let gpu = detect_gpu(arch);
    let tier = classify_tier(&gpu, ram_gb, cpu_cores);

    DetectedHardware {
        os,
        arch,
        cpu_cores,
        ram_gb,
        gpu,
        tier,
    }
}

/// Classify a detected hardware profile into a recommended [`HardwareTier`].
pub fn classify_tier(gpu: &GpuKind, ram_gb: Option<u64>, cpu_cores: usize) -> HardwareTier {
    match gpu {
        GpuKind::AppleSilicon { .. } => {
            if ram_gb.is_some_and(|gb| gb < 12) {
                HardwareTier::Balanced
            } else {
                HardwareTier::High
            }
        }
        GpuKind::Nvidia { vram_mb, .. } => {
            if vram_mb.is_some_and(|mb| mb < 4096) {
                HardwareTier::Balanced
            } else {
                HardwareTier::High
            }
        }
        GpuKind::DiscreteOther { .. } => {
            if ram_gb.is_some_and(|gb| gb < 12) {
                HardwareTier::Balanced
            } else {
                HardwareTier::High
            }
        }
        GpuKind::CpuOnly => {
            let sufficient_ram = ram_gb.is_none_or(|gb| gb >= 12);
            if cpu_cores >= 8 && sufficient_ram {
                HardwareTier::Balanced
            } else {
                HardwareTier::Light
            }
        }
    }
}

fn run_cmd_stdout(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn detect_ram_gb() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let raw = run_cmd_stdout("sysctl", &["-n", "hw.memsize"])?;
        let bytes = raw.parse::<u64>().ok()?;
        Some((bytes / (1024 * 1024 * 1024)).max(1))
    }

    #[cfg(target_os = "linux")]
    {
        let content = std::fs::read_to_string("/proc/meminfo").ok()?;
        let kb = parse_meminfo_kb(&content)?;
        Some(((kb + 524_288) / 1_048_576).max(1))
    }

    #[cfg(target_os = "windows")]
    {
        let raw = run_cmd_stdout(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
            ],
        )?;
        let bytes = raw.trim().parse::<u64>().ok()?;
        Some((bytes / (1024 * 1024 * 1024)).max(1))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

fn detect_gpu(arch: &str) -> GpuKind {
    #[cfg(target_os = "macos")]
    {
        if arch == "aarch64" {
            let chip = run_cmd_stdout("sysctl", &["-n", "machdep.cpu.brand_string"])
                .unwrap_or_else(|| "Apple Silicon".to_string());
            GpuKind::AppleSilicon { chip }
        } else {
            GpuKind::CpuOnly
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = arch;
        // Fast path across Windows & Linux: check nvidia-smi first.
        if let Some(raw) = run_cmd_stdout(
            "nvidia-smi",
            &[
                "--query-gpu=name,memory.total",
                "--format=csv,noheader,nounits",
            ],
        ) && let Some(gpu) = parse_nvidia_smi_output(&raw)
        {
            return gpu;
        }

        #[cfg(target_os = "windows")]
        if let Some(raw) = run_cmd_stdout(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name) -join '\n'",
            ],
        ) && let Some(gpu) = classify_video_controller_names(&raw)
        {
            return gpu;
        }

        #[cfg(target_os = "linux")]
        if let Some(gpu) = detect_linux_drm_gpu() {
            return gpu;
        }

        GpuKind::CpuOnly
    }
}

/// Parse the first line of `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`.
#[allow(dead_code)] // Called on Linux/Windows; unit-tested on all platforms.
pub fn parse_nvidia_smi_output(raw: &str) -> Option<GpuKind> {
    let line = raw.lines().find(|l| !l.trim().is_empty())?.trim();
    let (name_part, mem_part) = match line.split_once(',') {
        Some((n, m)) => (n.trim(), Some(m.trim())),
        None => (line, None),
    };
    if name_part.is_empty() {
        return None;
    }
    let vram_mb = mem_part.and_then(|m| m.split_whitespace().next()?.parse::<u64>().ok());
    Some(GpuKind::Nvidia {
        name: name_part.to_string(),
        vram_mb,
    })
}

/// Classify Windows `Win32_VideoController` display adapter names.
#[allow(dead_code)] // Called on Windows; unit-tested on all platforms.
pub fn classify_video_controller_names(raw: &str) -> Option<GpuKind> {
    let mut discrete_other: Option<String> = None;
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let lower = line.to_ascii_lowercase();
        if lower.contains("nvidia")
            || lower.contains("geforce")
            || lower.contains("quadro")
            || lower.contains("rtx")
            || lower.contains("tesla")
        {
            return Some(GpuKind::Nvidia {
                name: line.to_string(),
                vram_mb: None,
            });
        }
        if discrete_other.is_none()
            && (lower.contains("radeon rx")
                || lower.contains("radeon pro")
                || lower.contains("intel(r) arc")
                || lower.contains("intel arc"))
        {
            discrete_other = Some(line.to_string());
        }
    }
    discrete_other.map(|name| GpuKind::DiscreteOther { name })
}

/// Parse `MemTotal: <N> kB` from Linux `/proc/meminfo`.
#[allow(dead_code)] // Called on Linux; unit-tested on all platforms.
pub fn parse_meminfo_kb(content: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn detect_linux_drm_gpu() -> Option<GpuKind> {
    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    let mut found_amd = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let vendor_path = entry.path().join("device/vendor");
        let Ok(vendor) = std::fs::read_to_string(vendor_path) else {
            continue;
        };
        match vendor.trim().to_ascii_lowercase().as_str() {
            "0x10de" => {
                return Some(GpuKind::Nvidia {
                    name: "NVIDIA GPU".to_string(),
                    vram_mb: None,
                });
            }
            "0x1002" => found_amd = true,
            _ => {}
        }
    }
    if found_amd {
        Some(GpuKind::DiscreteOther {
            name: "AMD Radeon GPU".to_string(),
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_nvidia_smi_extracts_gpu_name_and_vram() {
        let out = "NVIDIA GeForce RTX 4070, 12282\nNVIDIA GeForce RTX 3060, 12288\n";
        assert_eq!(
            parse_nvidia_smi_output(out),
            Some(GpuKind::Nvidia {
                name: "NVIDIA GeForce RTX 4070".to_string(),
                vram_mb: Some(12282),
            })
        );
        assert_eq!(parse_nvidia_smi_output(""), None);
    }

    #[test]
    fn classify_windows_video_controllers_prefers_discrete_nvidia_or_amd() {
        let multi = "Intel(R) UHD Graphics 770\nNVIDIA GeForce RTX 4060 Laptop GPU\n";
        assert_eq!(
            classify_video_controller_names(multi),
            Some(GpuKind::Nvidia {
                name: "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
                vram_mb: None,
            })
        );

        let amd = "AMD Radeon RX 7800 XT\n";
        assert_eq!(
            classify_video_controller_names(amd),
            Some(GpuKind::DiscreteOther {
                name: "AMD Radeon RX 7800 XT".to_string(),
            })
        );

        let igpu = "Intel(R) Iris(R) Xe Graphics\nMicrosoft Basic Display Adapter\n";
        assert_eq!(classify_video_controller_names(igpu), None);
    }

    #[test]
    fn parse_meminfo_extracts_total_kb() {
        let sample = "MemTotal:       32768000 kB\nMemFree:         1024000 kB\n";
        assert_eq!(parse_meminfo_kb(sample), Some(32_768_000));
    }

    #[test]
    fn classify_tier_maps_apple_silicon_nvidia_and_cpu_accurately() {
        let m3_pro = GpuKind::AppleSilicon {
            chip: "Apple M3 Pro".into(),
        };
        assert_eq!(classify_tier(&m3_pro, Some(18), 11), HardwareTier::High);
        assert_eq!(classify_tier(&m3_pro, Some(8), 8), HardwareTier::Balanced);

        let rtx = GpuKind::Nvidia {
            name: "RTX 4070".into(),
            vram_mb: Some(12288),
        };
        assert_eq!(classify_tier(&rtx, Some(32), 16), HardwareTier::High);

        let small_nv = GpuKind::Nvidia {
            name: "GTX 1050".into(),
            vram_mb: Some(2048),
        };
        assert_eq!(
            classify_tier(&small_nv, Some(16), 8),
            HardwareTier::Balanced
        );

        assert_eq!(
            classify_tier(&GpuKind::CpuOnly, Some(16), 8),
            HardwareTier::Balanced
        );
        assert_eq!(
            classify_tier(&GpuKind::CpuOnly, Some(8), 4),
            HardwareTier::Light
        );
    }
}
