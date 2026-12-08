use std::path::PathBuf;

use crate::config::LocalModelId;

pub struct ModelFile {
    pub id: LocalModelId,
    pub label: &'static str,
    pub file_name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub server_args: &'static [&'static str],
}

/// Model files that older versions downloaded and this one no longer uses
/// (the Qwen3.5 models). Startup deletes them, with their partial downloads.
pub const REMOVED_MODEL_FILES: [&str; 2] =
    ["Qwen3.5-0.8B-Q4_K_M.gguf", "Qwen3.5-2B-MTP-Q4_K_M.gguf"];

// Liquid AI's quantization-aware (QAD) 4-bit build, from the GGUF repo
// revision of 2026-11-03 (weights unchanged since the 2026-10-27 release).
// Needs llama.cpp b11960 or newer. The model card's --top-k 50
// --repeat-penalty 1.1 gave byte-identical corrections at Writely's
// temperature 0, so no extra server args.
static MODEL_LFM3: ModelFile = ModelFile {
    id: LocalModelId::Lfm3_1_7B,
    label: "LFM3 1.7B — Liquid AI, for testing",
    file_name: "LFM3-1.7B-QAD-Q4_0.gguf",
    url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/cd0c74c575b5c416f3011b5b4c298077f26ca8c2/LFM3-1.7B-QAD-Q4_0.gguf",
    sha256: "43a7d09a0e9cba91b63eb7052488b9564569bddfd65754d2e426465e572a7452",
    size: 1049615680,
    server_args: &[],
};

pub fn model_file(id: LocalModelId) -> &'static ModelFile {
    match id {
        LocalModelId::Lfm3_1_7B => &MODEL_LFM3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Zip is used on Windows; TarGz elsewhere (see runtime_file).
pub enum ArchiveKind {
    TarGz,
    Zip,
}

pub struct RuntimeFile {
    #[allow(dead_code)] // Used by the Settings window (local-model rounds 4–6).
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub kind: ArchiveKind,
    pub server_path: &'static str,
}

pub const RUNTIME_VERSION: &str = "b11960";

#[cfg_attr(
    not(all(target_os = "macos", target_arch = "aarch64")),
    allow(dead_code)
)]
static RUNTIME_MACOS_ARM64: RuntimeFile = RuntimeFile {
    version: "b11960",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b11960/llama-b11960-bin-macos-arm64.tar.gz",
    sha256: "58e5a5e1d7c2bf66cedd9c29e0323f3e570660a70a1e2156d32eed08f4cc1e3c",
    size: 16465074,
    kind: ArchiveKind::TarGz,
    server_path: "llama-b11960/llama-server",
};

#[cfg_attr(
    not(all(target_os = "macos", target_arch = "x86_64")),
    allow(dead_code)
)]
static RUNTIME_MACOS_X64: RuntimeFile = RuntimeFile {
    version: "b11960",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b11960/llama-b11960-bin-macos-x64.tar.gz",
    sha256: "d1e6c9ddcaed9a3b1bb8f3d946bdb3481c7b919357a4029dcb747762397f1da5",
    size: 12205764,
    kind: ArchiveKind::TarGz,
    server_path: "llama-b11960/llama-server",
};

#[cfg_attr(
    not(all(target_os = "windows", target_arch = "x86_64")),
    allow(dead_code)
)]
static RUNTIME_WINDOWS_X64: RuntimeFile = RuntimeFile {
    version: "b11960",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b11960/llama-b11960-bin-win-cpu-x64.zip",
    sha256: "73f962f82850d244db47eaacb9d913637027b82399124324298576d58c5f4287",
    size: 24407745,
    kind: ArchiveKind::Zip,
    server_path: "llama-server.exe",
};

#[cfg_attr(
    not(all(target_os = "linux", target_arch = "x86_64")),
    allow(dead_code)
)]
static RUNTIME_LINUX_X64: RuntimeFile = RuntimeFile {
    version: "b11960",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b11960/llama-b11960-bin-ubuntu-x64.tar.gz",
    sha256: "31cc3a6bc638ac6c48dc4b1b74888f1eaadf3d14227c1e5f67daf9a49541d97a",
    size: 22686210,
    kind: ArchiveKind::TarGz,
    server_path: "llama-b11960/llama-server",
};

pub fn runtime_file() -> Result<&'static RuntimeFile, String> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok(&RUNTIME_MACOS_ARM64)
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Ok(&RUNTIME_MACOS_X64)
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Ok(&RUNTIME_WINDOWS_X64)
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok(&RUNTIME_LINUX_X64)
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    {
        Err("Running a model on this computer isn't available for this system yet. Choose Gemini, Together AI or Ollama in Settings.".to_string())
    }
}

pub fn local_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.is_empty() {
                return PathBuf::from(local).join("Writely").join("local");
            }
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join("AppData")
                    .join("Local")
                    .join("Writely")
                    .join("local");
            }
        }
        PathBuf::from("Writely").join("local")
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Writely")
            .join("local")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("writely").join("local");
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("writely")
            .join("local")
    }
}

#[allow(dead_code)] // Used by the Settings window (local-model rounds 4–6).
pub fn models_dir() -> PathBuf {
    local_data_dir().join("models")
}

#[allow(dead_code)] // Used by the Settings window (local-model rounds 4–6).
pub fn runtime_dir() -> PathBuf {
    local_data_dir().join("runtime").join(RUNTIME_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_lower_hex64(s: &str) -> bool {
        s.len() == 64
            && s.chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    }

    #[test]
    fn every_sha256_is_64_lowercase_hex() {
        let m = model_file(LocalModelId::Lfm3_1_7B);
        assert!(is_lower_hex64(m.sha256), "model {}", m.file_name);
        for r in [
            &RUNTIME_MACOS_ARM64,
            &RUNTIME_MACOS_X64,
            &RUNTIME_WINDOWS_X64,
            &RUNTIME_LINUX_X64,
        ] {
            assert!(is_lower_hex64(r.sha256), "runtime {}", r.url);
            assert_eq!(r.version, "b11960");
        }
    }

    #[test]
    fn lfm3_is_the_only_model_and_no_removed_file_matches_it() {
        let lfm = model_file(LocalModelId::Lfm3_1_7B);
        assert_eq!(lfm.id, LocalModelId::Lfm3_1_7B);
        assert!(lfm.url.ends_with(lfm.file_name));
        assert!(lfm.server_args.is_empty());
        assert!(!REMOVED_MODEL_FILES.contains(&lfm.file_name));
    }

    #[test]
    fn runtime_file_on_this_machine() {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            let r = runtime_file().expect("linux x86_64 runtime");
            assert_eq!(r.kind, ArchiveKind::TarGz);
            assert_eq!(r.version, "b11960");
            assert_eq!(r.server_path, "llama-b11960/llama-server");
        }
    }

    #[test]
    fn data_dirs_end_with_expected_parts() {
        assert!(models_dir().ends_with("models"));
        assert!(runtime_dir().ends_with("b11960"));
        assert!(local_data_dir().ends_with("local"));
    }
}
