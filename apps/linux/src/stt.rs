//! Local models (speech, and [text cleanup](cleanup)): registry,
//! downloads, storage.
//!
//! Files live under `<data>/models/`:
//!
//! * whisper: single `ggml-*.bin` from `ggerganov/whisper.cpp` (HF)
//! * the others: one `.gguf` each, plus license and attribution
//!
//! Nothing is preinstalled: models and runtime packs download on
//! demand with progress and cancel through one installer (`Asset`):
//! every installed file is pinned to exact size + SHA-256, staged, and
//! published by one rename once all of them verified. Running them is
//! [`crate::engine`]'s and [`crate::cleaner`]'s job, not this module's.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod cleanup;
pub use cleanup::*;

// ---------------------------------------------------------------- registry

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    Whisper,
    Parakeet,
    Whistle,
    Qwen,
    /// Corrects a transcript instead of making one.
    Cleanup,
}

#[derive(Debug, Clone)]
pub struct ModelEntry {
    pub id: &'static str,
    pub kind: ModelKind,
    pub name: &'static str,
    pub description: &'static str,
    pub size_label: &'static str,
    pub size_mb: u32,
    /// The archive itself, or the base each file is fetched from as
    /// `{download_url}/{name}`. Hugging Face URLs pin a commit.
    pub download_url: &'static str,
    /// Every installed file (what the engine loads, plus license and
    /// attribution files), each pinned to exact size + SHA-256.
    pub files: &'static [PinnedFile],
    /// Pinned archive at `download_url` the files are extracted from.
    pub archive: Option<Archive>,
    /// Writes while you speak (Whistle has its own way to).
    pub streaming: bool,
    pub recommended: bool,
}

/// One file of a pinned install: exact size and SHA-256 (the Hugging
/// Face LFS oid or GitHub release digest where upstream publishes one,
/// hashed locally from the pinned upload otherwise).
#[derive(Debug, Clone, Copy)]
pub struct PinnedFile {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// A pinned release archive. Only members `member` maps to a pinned
/// file name are written; everything else in the archive is skipped.
#[derive(Debug, Clone, Copy)]
pub struct Archive {
    pub file: PinnedFile,
    pub member: fn(&str) -> Option<&str>,
}

/// Member path below the archive's single top dir.
fn below_top(path: &str) -> Option<&str> {
    path.trim_start_matches("./")
        .split_once('/')
        .map(|(_, rest)| rest)
}

const fn pin(name: &'static str, bytes: u64, sha256: &'static str) -> PinnedFile {
    PinnedFile {
        name,
        bytes,
        sha256,
    }
}

/// whisper.cpp ggml models at a fixed commit (LFS oids as pins).
const WHISPER_BASE_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";

pub const WHISPER_MODELS: &[ModelEntry] = &[
    ModelEntry {
        id: "tiny",
        kind: ModelKind::Whisper,
        name: "Tiny",
        description: "Fastest, lower quality",
        size_label: "75MB",
        size_mb: 75,
        download_url: WHISPER_BASE_URL,
        files: &[pin(
            "ggml-tiny.bin",
            77_691_713,
            "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        )],
        archive: None,
        streaming: false,
        recommended: false,
    },
    ModelEntry {
        id: "base",
        kind: ModelKind::Whisper,
        name: "Base",
        description: "Fast, lower quality",
        size_label: "142MB",
        size_mb: 142,
        download_url: WHISPER_BASE_URL,
        files: &[pin(
            "ggml-base.bin",
            147_951_465,
            "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        )],
        archive: None,
        streaming: false,
        recommended: false,
    },
    ModelEntry {
        id: "small",
        kind: ModelKind::Whisper,
        name: "Small",
        description: "Good balance",
        size_label: "466MB",
        size_mb: 466,
        download_url: WHISPER_BASE_URL,
        files: &[pin(
            "ggml-small.bin",
            487_601_967,
            "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        )],
        archive: None,
        streaming: false,
        recommended: true,
    },
    ModelEntry {
        id: "medium",
        kind: ModelKind::Whisper,
        name: "Medium",
        description: "High quality",
        size_label: "1.5GB",
        size_mb: 1500,
        download_url: WHISPER_BASE_URL,
        files: &[pin(
            "ggml-medium.bin",
            1_533_763_059,
            "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208",
        )],
        archive: None,
        streaming: false,
        recommended: false,
    },
    ModelEntry {
        id: "large",
        kind: ModelKind::Whisper,
        name: "Large",
        description: "Best quality, slowest",
        size_label: "3GB",
        size_mb: 3000,
        download_url: WHISPER_BASE_URL,
        files: &[pin(
            "ggml-large-v3.bin",
            3_095_033_483,
            "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        )],
        archive: None,
        streaming: false,
        recommended: false,
    },
    ModelEntry {
        id: "turbo",
        kind: ModelKind::Whisper,
        name: "Turbo",
        description: "Fast with good quality",
        size_label: "1.6GB",
        size_mb: 1600,
        download_url: WHISPER_BASE_URL,
        files: &[pin(
            "ggml-large-v3-turbo.bin",
            1_624_555_275,
            "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        )],
        archive: None,
        streaming: false,
        recommended: false,
    },
];

/// Cactus Whistle (own engine, CLI-driven): 16.9 MB, 7 languages
/// with auto-detect, up to 30 s per pass.
pub const WHISTLE_LANGS: &[&str] = &["en", "de", "fr", "es", "it", "nl", "pl"];

pub const WHISTLE_MODELS: &[ModelEntry] = &[ModelEntry {
    id: "whistle-v1",
    kind: ModelKind::Whistle,
    name: "Whistle v1",
    description: "16.9 MB STT, 7 languages, own CPU engine",
    size_label: "17MB",
    size_mb: 17,
    download_url: "https://huggingface.co/Cactus-Compute/whistle/resolve/88cb00eeb8928ddbcd410b491584f938ba030b07",
    files: &[pin(
        "whistle.cact",
        16_919_407,
        "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb",
    )],
    archive: None,
    streaming: false,
    recommended: true,
}];

/// Models beyond Whisper: 8-bit (Cohere: 4-bit, as accurate) GGUF conversions for transcribe.cpp,
/// each installed with its license and attribution.
pub const PARAKEET_MODELS: &[ModelEntry] = &[
    ModelEntry {
        id: "parakeet-tdt-0.6b-v3",
        kind: ModelKind::Parakeet,
        name: "Parakeet TDT 0.6B",
        description: "Fast multilingual ASR with auto language detection",
        size_label: "740MB",
        size_mb: 740,
        download_url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53",
        files: &[
            pin(
                "parakeet-tdt-0.6b-v3-Q8_0.gguf",
                739_508_576,
                "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
            ),
            pin(
                "LICENSE",
                18_657,
                "9ba9550ad48438d0836ddab3da480b3b69ffa0aac7b7878b5a0039e7ab429411",
            ),
            pin(
                "NOTICE",
                400,
                "6f02c515f3deed71bb0e8909c8d8449faeb365ae507f67cd026c677b1bddcec8",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: true,
    },
    ModelEntry {
        id: "parakeet-unified-en-0.6b",
        kind: ModelKind::Parakeet,
        name: "Parakeet Unified EN 0.6B",
        description: "English-only, fast",
        size_label: "731MB",
        size_mb: 731,
        download_url: "https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/843b1b175ace04f5a89d379c79e2518c0d065b25",
        files: &[
            pin(
                "parakeet-unified-en-0.6b-Q8_0.gguf",
                731_357_568,
                "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
            ),
            pin(
                "LICENSE",
                10_597,
                "99d771ff4869fcddca4907a360e04d4c0a4627dcdc0d74f6618acabe64da5e75",
            ),
            pin(
                "NOTICE",
                472,
                "7ba185c5fee7bce29bf44ced41a7baa5bdd4393a6f394cd1d11bada44956b3a2",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: false,
    },
    ModelEntry {
        id: "nemotron-speech-streaming-en-0.6b",
        kind: ModelKind::Parakeet,
        name: "Nemotron Speech Streaming EN 0.6B",
        description: "English streaming",
        size_label: "730MB",
        size_mb: 730,
        download_url: "https://huggingface.co/handy-computer/nemotron-speech-streaming-en-0.6b-gguf/resolve/7df420cc3fb915a3b334560dac712af44fc41ef5",
        files: &[
            pin(
                "nemotron-speech-streaming-en-0.6b-Q8_0.gguf",
                729_650_176,
                "90d8c89714cd31efc88be62a40c6b2bea57e0cc2063af1ffe2c28f1a228ca110",
            ),
            pin(
                "LICENSE",
                10_597,
                "99d771ff4869fcddca4907a360e04d4c0a4627dcdc0d74f6618acabe64da5e75",
            ),
            pin(
                "NOTICE",
                481,
                "0148580ec14d93f33e31f42df7a5e32b2db78f0926cdd9ddb29c7b6d60df9b63",
            ),
        ],
        archive: None,
        streaming: true,
        recommended: false,
    },
    ModelEntry {
        id: "nemotron-3.5-asr-streaming-0.6b",
        kind: ModelKind::Parakeet,
        name: "Nemotron 3.5 ASR Streaming 0.6B",
        description: "Multilingual streaming, 15 languages",
        size_label: "751MB",
        size_mb: 751,
        download_url: "https://huggingface.co/handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf/resolve/53ce288f69326b415aeef030cfcb02a08a8096dd",
        files: &[
            pin(
                "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
                751_094_240,
                "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c",
            ),
            pin(
                "LICENSE",
                2_619,
                "2ab44b68365473c112f5092211a38f231cb23e50de68b75a13369adbd76a74df",
            ),
            pin(
                "NOTICE",
                411,
                "e6ffd58bf2373a13db1f59ed9d96399e49b6c97a3e88aca340c054ed55fa4bac",
            ),
        ],
        archive: None,
        streaming: true,
        recommended: false,
    },
    ModelEntry {
        id: "cohere-transcribe-03-2026",
        kind: ModelKind::Parakeet,
        name: "Cohere Transcribe 2B",
        description: "14 languages, no auto-detect",
        size_label: "1.6GB",
        size_mb: 1558,
        download_url: "https://huggingface.co/handy-computer/cohere-transcribe-03-2026-gguf/resolve/7353b6040bdc1be9e5a3823d99d5fe12afe88264",
        files: &[
            pin(
                "cohere-transcribe-03-2026-Q4_K_M.gguf",
                1_558_162_944,
                "0ea56826d8bd5d74b7143a4a04e022dc1bb75452cfae49d98b6acb0c1d16a1fb",
            ),
            pin(
                "LICENSE",
                11_358,
                "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
            ),
            pin(
                "NOTICE",
                409,
                "f271ef53db5284f96d1b6d8758579baf27cb563a3794dd832af4998f128dca1d",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: true,
    },
    ModelEntry {
        id: "orukeet-v0.1.0",
        kind: ModelKind::Parakeet,
        name: "Orukeet",
        description: "Multilingual Parakeet fine-tune (CC-BY-SA-4.0)",
        size_label: "740MB",
        size_mb: 740,
        download_url: "https://huggingface.co/handy-computer/orukeet-gguf/resolve/c5511a3850fce1cbbfa5d94ef815966e1d99275f",
        files: &[
            pin(
                "orukeet-Q8_0.gguf",
                739_508_704,
                "68cd64b2a6c3c747f0a9f109884ed75b277c266c0fb8e5888c5a9f4d824fb9f7",
            ),
            pin(
                "LICENSE",
                20_137,
                "23ee78c8bae49cf08ea2f0c84945c66b987ebe4520881fb51b3dad4fb43d07c2",
            ),
            pin(
                "NOTICE",
                5_151,
                "1caf28182b7dc24c6e030d07380b04e5ba85ac22e8e7f9e42d0f84216aa42613",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: false,
    },
];

/// Pinned upstream Qwen3-ASR model snapshots.
pub const QWEN_MODELS: &[ModelEntry] = &[
    ModelEntry {
        id: "qwen3-asr-1.7b",
        kind: ModelKind::Qwen,
        name: "Qwen3-ASR 1.7B",
        description: "LLM-based multilingual ASR, 30 languages + dialects",
        size_label: "2.2GB",
        size_mb: 2185,
        download_url: "https://huggingface.co/handy-computer/Qwen3-ASR-1.7B-gguf/resolve/0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f",
        files: &[
            pin(
                "Qwen3-ASR-1.7B-Q8_0.gguf",
                2_185_030_624,
                "9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7",
            ),
            pin(
                "LICENSE",
                11_358,
                "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
            ),
            pin(
                "NOTICE",
                392,
                "0d167723bb72621e2d203810459ac8c1f382cfe252a46ff18b42bb5cd4a3a74c",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: true,
    },
    ModelEntry {
        id: "qwen3-asr-0.6b",
        kind: ModelKind::Qwen,
        name: "Qwen3-ASR 0.6B",
        description: "Lightweight LLM-based multilingual ASR, 30 languages + dialects",
        size_label: "850MB",
        size_mb: 850,
        download_url: "https://huggingface.co/handy-computer/Qwen3-ASR-0.6B-gguf/resolve/7e7c69a577fa2725dfedbe34b5e999336e30a19b",
        files: &[
            pin(
                "Qwen3-ASR-0.6B-Q8_0.gguf",
                850_423_456,
                "f081b2d5e23bd669d92cc331d722a8a0681943b8e6f34b48996fd5c319b5acd8",
            ),
            pin(
                "LICENSE",
                11_358,
                "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
            ),
            pin(
                "NOTICE",
                392,
                "8ce09c74b1929991d1c775bd21662e2a7a863e9669d2537ddba15b780b138adc",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: false,
    },
];

/// Full whisper.cpp language list (99 codes + Cantonese), pulled from
/// upstream whisper.cpp. The UI prepends "auto".
pub const WHISPER_LANGS: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "ln", "ha", "ba",
    "jw", "su", "yue",
];

const PARAKEET_25: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

const NEMOTRON_15: &[&str] = &[
    "en", "es", "fr", "it", "pt", "nl", "de", "tr", "ru", "ar", "hi", "ja", "ko", "vi", "uk",
];

const COHERE_14: &[&str] = &[
    "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

const QWEN_30: &[&str] = &[
    "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
    "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "hu", "mk", "ro",
];

/// Supported transcription languages for one registry model.
pub fn model_languages(model_id: &str) -> &'static [&'static str] {
    match model_id {
        "qwen3-asr-1.7b" | "qwen3-asr-0.6b" => QWEN_30,
        "parakeet-tdt-0.6b-v3" | "orukeet-v0.1.0" => PARAKEET_25,
        "whistle-v1" => WHISTLE_LANGS,
        "parakeet-unified-en-0.6b" | "nemotron-speech-streaming-en-0.6b" => &["en"],
        "nemotron-3.5-asr-streaming-0.6b" => NEMOTRON_15,
        "cohere-transcribe-03-2026" => COHERE_14,
        _ => WHISPER_LANGS,
    }
}

/// Registry models behind one vendor tab.
pub fn models_for_vendor(vendor: crate::settings::LocalSttProvider) -> Vec<&'static ModelEntry> {
    use crate::settings::LocalSttProvider as V;
    match vendor {
        V::Oruk => PARAKEET_MODELS
            .iter()
            .filter(|m| m.id == "orukeet-v0.1.0")
            .collect(),
        V::Whistle => WHISTLE_MODELS.iter().collect(),
        V::OpenAi => WHISPER_MODELS.iter().collect(),
        V::Nvidia => PARAKEET_MODELS
            .iter()
            .filter(|m| m.id != "cohere-transcribe-03-2026" && m.id != "orukeet-v0.1.0")
            .collect(),
        V::Cohere => PARAKEET_MODELS
            .iter()
            .filter(|m| m.id == "cohere-transcribe-03-2026")
            .collect(),
        V::Qwen => QWEN_MODELS.iter().collect(),
    }
}

/// Registry models backing one local provider tab.
pub fn models_for_parakeet() -> Vec<&'static ModelEntry> {
    PARAKEET_MODELS
        .iter()
        .filter(|m| m.id != "cohere-transcribe-03-2026")
        .collect()
}

#[cfg(test)]
mod lang_tests {
    #[test]
    fn whisper_list_is_complete() {
        assert_eq!(super::WHISPER_LANGS.len(), 99);
    }

    #[test]
    fn every_model_has_languages() {
        for m in super::WHISPER_MODELS
            .iter()
            .chain(super::PARAKEET_MODELS.iter())
            .chain(super::QWEN_MODELS.iter())
        {
            let langs = if m.kind == super::ModelKind::Whisper {
                super::WHISPER_LANGS
            } else {
                super::model_languages(m.id)
            };
            assert!(!langs.is_empty(), "{}", m.id);
        }
    }
}

/// Capability matrix: (live streaming, dictionary bias).
pub fn capabilities(entry: &ModelEntry) -> (bool, bool) {
    (
        entry.streaming || entry.kind == ModelKind::Whistle,
        entry.id != "cohere-transcribe-03-2026",
    )
}

pub fn find_model(id: &str) -> Option<&'static ModelEntry> {
    WHISPER_MODELS
        .iter()
        .chain(PARAKEET_MODELS.iter())
        .chain(WHISTLE_MODELS.iter())
        .chain(QWEN_MODELS.iter())
        .find(|m| m.id == id)
        .or_else(|| find_cleanup_model(id))
}

// ---------------------------------------------------------------- storage

/// `<data>/models/whisper`, `<data>/models/parakeet`.
pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

pub fn model_dir(data_dir: &Path, entry: &ModelEntry) -> PathBuf {
    let sub = match entry.kind {
        ModelKind::Whisper => "whisper",
        ModelKind::Parakeet => "parakeet",
        ModelKind::Whistle => "whistle",
        ModelKind::Qwen => "qwen",
        ModelKind::Cleanup => "cleanup",
    };
    models_dir(data_dir).join(sub).join(entry.id)
}

/// Every pinned file present, verified by the installer (see
/// `Asset::installed`). A stat per file, so the GTK thread may call it.
pub fn is_installed(data_dir: &Path, entry: &ModelEntry) -> bool {
    model_asset(data_dir, entry).installed()
}

pub fn whisper_file_stem(id: &str) -> &str {
    match id {
        "large" => "large-v3",
        "turbo" => "large-v3-turbo",
        other => other,
    }
}

/// Remove an installed model and any staged files of an unfinished
/// install. Refused while a download or verification owns them.
pub fn delete_model(data_dir: &Path, entry: &ModelEntry) -> std::io::Result<()> {
    model_asset(data_dir, entry).delete()
}

// ---------------------------------------------------------------- install

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Progress { received: u64, total: Option<u64> },
    Installing,
    Done,
}

pub type DownloadCallback = Arc<dyn Fn(DownloadEvent) + Send + Sync + 'static>;

/// Download + install one registry model. Blocking; run on a worker
/// thread. See `Asset::install`.
pub fn download_model(
    data_dir: &Path,
    entry: &ModelEntry,
    cancel: &AtomicBool,
    on_event: &DownloadCallback,
) -> Result<(), String> {
    model_asset(data_dir, entry).install(READ_TIMEOUT, cancel, on_event)
}

/// HTTP bounds: connect, and the idle gap allowed per body read
/// (reqwest blocking applies `timeout` to the headers and to each
/// `read`, not the whole body). A stalled transfer fails, and a
/// pending cancel resolves, within one read timeout.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// What a job returns when the user cancelled it and nothing is left over.
const CANCELLED: &str = "cancelled";

/// Marker the installer writes once every pinned file hashed clean.
const MARKER: &str = ".verified";

/// One installable (model or runtime pack): where it lives, where its
/// pinned files come from, and how they are checked.
struct Asset {
    id: &'static str,
    data_dir: PathBuf,
    dir: PathBuf,
    url: String,
    archive: Option<Archive>,
    files: &'static [PinnedFile],
    /// Runtime binaries and libraries: installed 0755.
    executable: bool,
    /// Old installers wrote no marker; see `installed`.
    legacy: bool,
}

fn model_asset(data_dir: &Path, entry: &ModelEntry) -> Asset {
    Asset {
        id: entry.id,
        data_dir: data_dir.to_path_buf(),
        dir: model_dir(data_dir, entry),
        url: entry.download_url.to_string(),
        archive: entry.archive,
        files: entry.files,
        executable: false,
        legacy: matches!(entry.kind, ModelKind::Whisper | ModelKind::Whistle),
    }
}

fn asset_lock_dir(data_dir: &Path) -> std::io::Result<PathBuf> {
    // Clear Cache and Reset All remove models/ and bin/. Keep the lock
    // files outside both so every process continues to open the same inodes.
    let locks = data_dir.join(".asset-locks");
    crate::private_fs::directory(&locks)?;
    Ok(locks)
}

#[derive(Debug)]
pub(crate) struct AssetLock(std::fs::File);

impl Drop for AssetLock {
    fn drop(&mut self) {
        // A concurrent fork can hold a copy of the descriptor until
        // exec. Unlock now so that copy cannot delay the next operation.
        let _ = fs2::FileExt::unlock(&self.0);
    }
}

pub(crate) fn try_lock_download_cache(data_dir: &Path) -> std::io::Result<AssetLock> {
    crate::private_fs::try_lock(&asset_lock_dir(data_dir)?.join("cache.lock")).map(AssetLock)
}

fn lock_asset_change(data_dir: &Path, id: &str) -> std::io::Result<(AssetLock, AssetLock)> {
    let locks = asset_lock_dir(data_dir)?;
    let cache = AssetLock(crate::private_fs::try_lock_shared(
        &locks.join("cache.lock"),
    )?);
    let asset = AssetLock(crate::private_fs::try_lock(
        &locks.join(format!("{id}.lock")),
    )?);
    Ok((asset, cache))
}

/// First pin per name. A name listed twice is a file upstream replaced
/// in place; either build verifies.
fn unique(files: &[PinnedFile]) -> impl Iterator<Item = &PinnedFile> {
    files
        .iter()
        .enumerate()
        .filter(|(i, f)| !files[..*i].iter().any(|g| g.name == f.name))
        .map(|(_, f)| f)
}

/// `name size mtime_ns ctime_ns` per pinned file; `None` when one is
/// missing or has no pinned size. Any write moves ctime (even one that
/// restores mtime), so a stale marker sends the install back through
/// the installer, which re-hashes the files on its worker thread and
/// keeps good ones.
fn fingerprint(dir: &Path, files: &[PinnedFile]) -> Option<String> {
    let mut out = String::new();
    for pin in unique(files) {
        let meta = std::fs::metadata(dir.join(pin.name)).ok()?;
        let bytes = meta.len();
        if !meta.is_file() || !files.iter().any(|f| f.name == pin.name && f.bytes == bytes) {
            return None;
        }
        let mtime = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        // ctime can't be set by userspace; renaming the parent dir keeps it.
        #[cfg(unix)]
        let ctime = {
            use std::os::unix::fs::MetadataExt;
            (meta.ctime(), meta.ctime_nsec())
        };
        #[cfg(not(unix))]
        let ctime = (0i64, 0i64);
        out.push_str(&format!(
            "{} {bytes} {mtime} {}.{}\n",
            pin.name, ctime.0, ctime.1
        ));
    }
    Some(out)
}

/// Record `dir`'s current files as verified (installer, and tests that
/// fake an install).
pub(crate) fn write_marker(dir: &Path, files: &[PinnedFile]) -> Result<(), String> {
    let marker = fingerprint(dir, files).ok_or("marker: install incomplete")?;
    std::fs::write(dir.join(MARKER), marker).map_err(|e| format!("marker: {e}"))
}

impl Asset {
    /// The marker matches every pinned file's current size, mtime and
    /// ctime. Hashes are checked before the marker is written, so a
    /// stat per file is enough here (called on every UI refresh).
    /// An install from before markers existed has none: it counts at
    /// its pinned sizes until `spawn_legacy_verification` hashes it.
    fn installed(&self) -> bool {
        match std::fs::read_to_string(self.dir.join(MARKER)) {
            Ok(marker) => fingerprint(&self.dir, self.files).is_some_and(|f| f == marker),
            Err(e) => {
                self.legacy
                    && e.kind() == std::io::ErrorKind::NotFound
                    && fingerprint(&self.dir, self.files).is_some()
            }
        }
    }

    fn staging(&self) -> PathBuf {
        staging_dir(&self.dir)
    }

    fn lock_for_change(&self) -> std::io::Result<(AssetLock, AssetLock)> {
        lock_asset_change(&self.data_dir, self.id)
    }

    fn recover_interrupted_parts(&self) -> std::io::Result<()> {
        let staging = self.staging();
        let has_staging = || staging.symlink_metadata().is_ok_and(|meta| meta.is_dir());
        if !has_staging() {
            return Ok(());
        }
        let _locks = self.lock_for_change()?;
        if !has_staging() {
            return Ok(());
        }
        let mut partials: Vec<_> = unique(self.files)
            .map(|pin| staging.join(format!("{}.part", pin.name)))
            .collect();
        if self.archive.is_some() {
            partials.push(staging.join(".archive.part"));
        }
        remove_interrupted_parts(&staging, &partials)
    }

    fn delete(&self) -> std::io::Result<()> {
        // A stale Delete button must not remove files a running job owns.
        if busy(self.id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "download in progress",
            ));
        }
        let _locks = self.lock_for_change()?;
        for dir in [self.staging(), self.dir.clone()] {
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
        }
        Ok(())
    }

    /// Install: pinned files stream into a staging dir (each from
    /// `{url}/{name}`, or extracted from the pinned archive at `url`),
    /// must match their exact size and SHA-256, and the staging dir is
    /// renamed onto `dir` only once all of them verified. `.part`
    /// files are removed on every error; after a failure verified files
    /// stay staged and are re-hashed before reuse. A cancel removes the
    /// staging dir. Blocking; run on a worker thread.
    fn install(
        &self,
        read_timeout: std::time::Duration,
        cancel: &AtomicBool,
        on_event: &DownloadCallback,
    ) -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED.to_string());
        }
        let _locks = self
            .lock_for_change()
            .map_err(|e| format!("asset lock: {e}"))?;
        let result = self.install_locked(read_timeout, cancel, on_event);
        if result.as_ref().is_err_and(|e| e == CANCELLED) {
            remove_dir_if_present(&self.staging())
                .map_err(|e| format!("remove incomplete download: {e}"))?;
        }
        result
    }

    fn install_locked(
        &self,
        read_timeout: std::time::Duration,
        cancel: &AtomicBool,
        on_event: &DownloadCallback,
    ) -> Result<(), String> {
        let cancelled = || cancel.load(Ordering::SeqCst);
        let cancel_err = || CANCELLED.to_string();
        if self.dir.join(MARKER).is_file() && self.installed() {
            on_event(DownloadEvent::Done);
            return Ok(());
        }
        let staging = self.staging();
        std::fs::create_dir_all(&staging).map_err(|e| format!("mkdir: {e}"))?;
        if !staging.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("staging is not a directory".to_string());
        }
        let paths: Vec<_> = unique(self.files).map(|p| staging.join(p.name)).collect();
        prune_staging(&staging, &paths).map_err(|e| format!("clean staging: {e}"))?;
        let total = match &self.archive {
            Some(a) => a.file.bytes,
            None => unique(self.files).map(|f| f.bytes).sum(),
        };
        let mut received = 0u64;
        let mut progress = |n: u64| {
            received += n;
            on_event(DownloadEvent::Progress {
                received,
                total: Some(total),
            });
        };
        let mut missing = Vec::new();
        for pin in unique(self.files) {
            if cancelled() {
                return Err(cancel_err());
            }
            let path = staging.join(pin.name);
            if !verified(&path, pin.name, self.files, cancel) {
                // A cancel mid-hash is not a mismatch: keep the staged file.
                if cancelled() {
                    return Err(cancel_err());
                }
                remove_if_present(&path)
                    .map_err(|e| format!("discard staged {}: {e}", pin.name))?;
                if !self.reuse_live_file(pin.name, &path, cancel)? {
                    if cancelled() {
                        return Err(cancel_err());
                    }
                    remove_if_present(&path)
                        .map_err(|e| format!("discard staged {}: {e}", pin.name))?;
                    missing.push(pin);
                    continue;
                }
            }
            if self.archive.is_none() {
                progress(pin.bytes);
            }
        }
        if !missing.is_empty() {
            let client = reqwest::blocking::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(read_timeout)
                .build()
                .map_err(|e| format!("http client: {e}"))?;
            let fetched = match &self.archive {
                None => missing.iter().try_for_each(|pin| {
                    let part = staging.join(format!("{}.part", pin.name));
                    let url = format!("{}/{}", self.url, pin.name);
                    fetch_pinned(
                        &client,
                        &url,
                        &part,
                        pin.name,
                        std::slice::from_ref(*pin),
                        cancel,
                        &mut progress,
                    )
                    .and_then(|()| {
                        std::fs::rename(&part, staging.join(pin.name))
                            .map_err(|e| format!("stage {}: {e}", pin.name))
                    })
                    .inspect_err(|_| {
                        let _ = std::fs::remove_file(&part);
                    })
                }),
                Some(archive) => {
                    let part = staging.join(".archive.part");
                    let pinned = std::slice::from_ref(&archive.file);
                    let name = archive.file.name;
                    let result = fetch_pinned(
                        &client,
                        &self.url,
                        &part,
                        name,
                        pinned,
                        cancel,
                        &mut progress,
                    )
                    .and_then(|()| {
                        on_event(DownloadEvent::Installing);
                        extract_pinned(&part, archive, self.files, &missing, &staging, cancel)
                    });
                    let cleanup = remove_if_present(&part);
                    result.and(cleanup.map_err(|e| format!("discard archive: {e}")))
                }
            };
            fetched.map_err(|e| if cancelled() { cancel_err() } else { e })?;
        }
        on_event(DownloadEvent::Installing);
        #[cfg(unix)]
        if self.executable {
            use std::os::unix::fs::PermissionsExt;
            for pin in unique(self.files) {
                std::fs::set_permissions(
                    staging.join(pin.name),
                    std::fs::Permissions::from_mode(0o755),
                )
                .map_err(|e| format!("chmod {}: {e}", pin.name))?;
            }
        }
        // The dir rename keeps the files' times, so the marker stays valid.
        write_marker(&staging, self.files)?;
        sync_install_tree(&staging, cancel).map_err(|e| {
            if cancelled() {
                cancel_err()
            } else {
                format!("sync staging: {e}")
            }
        })?;
        // A first install can create the model/runtime parent directories.
        // Persist their entries before publishing into the immediate parent.
        for ancestor in staging
            .ancestors()
            .skip(2)
            .take_while(|dir| dir.starts_with(&self.data_dir))
        {
            open_install_dir(ancestor)
                .and_then(|dir| dir.sync_all())
                .map_err(|e| format!("sync install ancestors: {e}"))?;
        }
        if cancelled() {
            return Err(cancel_err());
        }
        publish_install(&staging, &self.dir, std::fs::File::sync_all)
            .map_err(|e| format!("install: {e}"))?;
        on_event(DownloadEvent::Done);
        Ok(())
    }

    /// Copy a candidate into staging so a failed or cancelled repair
    /// leaves the live file and its metadata intact.
    fn reuse_live_file(
        &self,
        name: &str,
        staged: &Path,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        let live = self.dir.join(name);
        if cancel.load(Ordering::SeqCst)
            || !live.metadata().is_ok_and(|m| {
                m.is_file()
                    && self
                        .files
                        .iter()
                        .any(|p| p.name == name && p.bytes == m.len())
            })
        {
            return Ok(false);
        }
        std::fs::create_dir_all(staged.parent().unwrap())
            .and_then(|()| std::fs::copy(&live, staged))
            .map_err(|e| format!("stage {name} from live install: {e}"))?;
        Ok(verified(staged, name, self.files, cancel))
    }

    /// Hash an install that has no marker yet in place. On mismatch,
    /// record that it needs repair without moving any files.
    fn adopt(&self, cancel: &AtomicBool, on_event: &DownloadCallback) -> Result<(), String> {
        let _locks = self
            .lock_for_change()
            .map_err(|e| format!("asset lock: {e}"))?;
        on_event(DownloadEvent::Installing);
        let before = fingerprint(&self.dir, self.files).ok_or("install incomplete")?;
        for pin in unique(self.files) {
            if verified(&self.dir.join(pin.name), pin.name, self.files, cancel) {
                continue;
            }
            if cancel.load(Ordering::SeqCst) {
                return Err("cancelled".to_string());
            }
            std::fs::write(self.dir.join(MARKER), "verification failed\n")
                .map_err(|e| format!("marker: {e}"))?;
            return Err(format!(
                "{} failed verification; download it again",
                pin.name
            ));
        }
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".to_string());
        }
        // Hashes only vouch for the files as they were when hashed.
        if fingerprint(&self.dir, self.files).as_ref() != Some(&before) {
            return Err("files changed during verification".to_string());
        }
        write_marker(&self.dir, self.files)
    }
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Keep pinned file paths and their parent directories. A retry may
/// find partial downloads or a marker left by an interrupted run.
fn prune_staging(dir: &Path, pinned: &[PathBuf]) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() {
            if pinned.iter().any(|p| p != &path && p.starts_with(&path)) {
                prune_staging(&path, pinned)?;
            } else {
                std::fs::remove_dir_all(&path)?;
            }
        } else if !ty.is_file() || !pinned.contains(&path) {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Startup cleanup only removes regular files at known partial paths.
/// Completed stage members remain available for verification on retry.
fn remove_interrupted_parts(dir: &Path, partials: &[PathBuf]) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() && partials.iter().any(|part| part.starts_with(&path)) {
            remove_interrupted_parts(&path, partials)?;
        } else if kind.is_file() && partials.contains(&path) {
            remove_if_present(&path)?;
        }
    }
    Ok(())
}

fn open_install_dir(path: &Path) -> std::io::Result<std::fs::File> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    std::fs::File::open(path)
}

fn sync_install_tree(dir: &Path, cancel: &AtomicBool) -> std::io::Result<()> {
    for item in std::fs::read_dir(dir)? {
        if cancel.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let item = item?;
        if item.file_type()?.is_dir() {
            sync_install_tree(&item.path(), cancel)?;
        } else {
            crate::private_fs::open_regular(&item.path())?.sync_all()?;
        }
    }
    open_install_dir(dir)?.sync_all()
}

fn exchange_install(left: &Path, right: &Path) -> std::io::Result<()> {
    let left = std::ffi::CString::new(left.as_os_str().as_encoded_bytes())?;
    let right = std::ffi::CString::new(right.as_os_str().as_encoded_bytes())?;
    // SAFETY: Both pointers refer to live, NUL-terminated paths. Exchange
    // commits both renames together or leaves both directories untouched.
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            left.as_ptr(),
            libc::AT_FDCWD,
            right.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn publish_install(
    staging: &Path,
    dest: &Path,
    sync_parent: impl FnOnce(&std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let parent = open_install_dir(
        dest.parent()
            .ok_or_else(|| std::io::Error::other("install directory has no parent"))?,
    )?;
    let replacing = dest.try_exists()?;
    if replacing {
        exchange_install(staging, dest)?;
    } else {
        std::fs::rename(staging, dest)?;
    }
    if let Err(error) = sync_parent(&parent) {
        // Until the new name is durable, keep the old tree intact.
        let rollback = if replacing {
            exchange_install(staging, dest)
        } else {
            std::fs::rename(dest, staging)
        };
        rollback
            .and_then(|()| parent.sync_all())
            .map_err(|rollback| {
                std::io::Error::other(format!(
                    "sync install: {error}; restore prior state: {rollback}"
                ))
            })?;
        return Err(error);
    }
    // The previous install is now at staging. Cleanup is retryable.
    if replacing && let Err(error) = std::fs::remove_dir_all(staging) {
        tracing::warn!(%error, path = %staging.display(), "could not remove replaced install");
    }
    Ok(())
}

/// Staging dir of the model or runtime pack `id`.
fn staging_of(data_dir: &Path, id: &str) -> Option<PathBuf> {
    find_asset(data_dir, id).map(|a| a.staging())
}

/// Leftover staged files (failed or interrupted install) that no running
/// download owns; Settings offers to remove them.
pub fn has_incomplete(data_dir: &Path, id: &str) -> bool {
    // A failed request leaves the dir empty: nothing to remove.
    let staged = staging_of(data_dir, id).and_then(|dir| std::fs::read_dir(dir).ok());
    staged.is_some_and(|mut files| files.next().is_some()) && !busy(id)
}

/// Remove the unfinished files of `id` and forget its failed attempt.
/// A working install stays. Refused while a job owns the files.
pub fn discard_incomplete(data_dir: &Path, id: &str) -> std::io::Result<()> {
    if busy(id) {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    let _locks = lock_asset_change(data_dir, id)?;
    if let Some(staging) = staging_of(data_dir, id) {
        remove_dir_if_present(&staging)?;
    }
    if let Ok(mut map) = downloads().lock()
        && map
            .get(id)
            .is_some_and(|(s, _)| matches!(s.phase, DlPhase::Failed(_)))
    {
        map.remove(id);
    }
    Ok(())
}

fn remove_dir_if_present(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Verified files of an unfinished install, beside the final dir.
fn staging_dir(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    dest.with_file_name(format!(".{name}.staging"))
}

fn sha256_hex(hasher: sha2::Sha256) -> String {
    use sha2::Digest;
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `path` is exactly one of `name`'s pins (size, then SHA-256).
/// A cancel mid-hash answers `false`; the caller checks the flag.
fn verified(path: &Path, name: &str, files: &[PinnedFile], cancel: &AtomicBool) -> bool {
    use sha2::Digest;
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let pins: Vec<_> = files
        .iter()
        .filter(|f| f.name == name && f.bytes == meta.len())
        .collect();
    if !meta.is_file() || pins.is_empty() {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut hasher = sha2::Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let digest = sha256_hex(hasher);
    pins.iter().any(|p| p.sha256 == digest)
}

/// Stream one pinned file to `part`, failing on cancel or any HTTP
/// error status, then as `copy_pinned`.
fn fetch_pinned(
    client: &reqwest::blocking::Client,
    url: &str,
    part: &Path,
    name: &str,
    files: &[PinnedFile],
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let mut resp = client
        .get(url)
        .send()
        .map_err(|e| format!("request {name}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("http status for {name}: {}", resp.status()));
    }
    copy_pinned(&mut resp, part, name, files, cancel, on_bytes)
}

/// Copy `src` to `part`, failing on cancel, a byte past the pinned
/// size, a short body or a SHA-256 that matches no pin of `name`.
fn copy_pinned(
    src: &mut dyn Read,
    part: &Path,
    name: &str,
    files: &[PinnedFile],
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), String> {
    use sha2::Digest;
    let pins: Vec<_> = files.iter().filter(|f| f.name == name).collect();
    let limit = pins.iter().map(|p| p.bytes).max().unwrap_or(0);
    if let Some(parent) = part.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {name}: {e}"))?;
    }
    let mut out = std::fs::File::create(part).map_err(|e| format!("create {name}: {e}"))?;
    let mut hasher = sha2::Sha256::new();
    let mut written = 0u64;
    let mut buf = [0u8; 65536];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".to_string());
        }
        let n = src
            .read(&mut buf)
            .map_err(|e| format!("read {name}: {e}"))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > limit {
            return Err(format!("{name}: more than the pinned {limit} bytes"));
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("write {name}: {e}"))?;
        on_bytes(n as u64);
    }
    out.sync_all().map_err(|e| format!("sync {name}: {e}"))?;
    let sized: Vec<_> = pins.iter().filter(|p| p.bytes == written).collect();
    if sized.is_empty() {
        return Err(format!("{name}: got {written} bytes, pinned {limit}"));
    }
    let digest = sha256_hex(hasher);
    if !sized.iter().any(|p| p.sha256 == digest) {
        return Err(format!(
            "{name}: sha256 mismatch (got {digest}, pinned {})",
            sized[0].sha256
        ));
    }
    Ok(())
}

/// Write the pinned members of a verified archive into `staging`, each
/// checked like a download. Links, other entry types and unpinned
/// members are skipped, so no archive path is ever written as given.
fn extract_pinned(
    path: &Path,
    archive: &Archive,
    files: &[PinnedFile],
    missing: &[&PinnedFile],
    staging: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut done: Vec<&str> = Vec::new();
    let mut take = |member: &str, src: &mut dyn Read| -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".to_string());
        }
        let Some(pin) =
            (archive.member)(member).and_then(|name| unique(files).find(|f| f.name == name))
        else {
            return Ok(());
        };
        if done.contains(&pin.name) {
            return Err(format!("archive repeats {}", pin.name));
        }
        done.push(pin.name);
        if !missing.iter().any(|p| p.name == pin.name) {
            return Ok(());
        }
        let part = staging.join(format!("{}.part", pin.name));
        copy_pinned(src, &part, pin.name, files, cancel, &mut |_| {})
            .and_then(|()| {
                std::fs::rename(&part, staging.join(pin.name))
                    .map_err(|e| format!("stage {}: {e}", pin.name))
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&part);
            })?;
        Ok(())
    };
    let file = std::fs::File::open(path).map_err(|e| format!("open archive: {e}"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in tar.entries().map_err(|e| format!("extract: {e}"))? {
        let mut entry = entry.map_err(|e| format!("extract: {e}"))?;
        if entry.header().entry_type().is_file() {
            let member = entry
                .path()
                .map_err(|e| format!("extract: {e}"))?
                .to_string_lossy()
                .into_owned();
            take(&member, &mut entry)?;
        } else if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".to_string());
        }
    }
    let lacking: Vec<_> = unique(files)
        .map(|f| f.name)
        .filter(|n| !done.contains(n))
        .collect();
    if lacking.is_empty() {
        Ok(())
    } else {
        Err(format!("archive lacks {lacking:?}"))
    }
}

// ---------------------------------------------------------------- downloads

#[derive(Debug, Clone)]
pub enum DlPhase {
    Downloading,
    Installing,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct DlSnapshot {
    pub received: u64,
    pub total: Option<u64>,
    pub phase: DlPhase,
}

type DownloadMap =
    std::sync::Mutex<std::collections::HashMap<String, (DlSnapshot, Arc<AtomicBool>)>>;
static DOWNLOADS: std::sync::OnceLock<DownloadMap> = std::sync::OnceLock::new();

fn downloads() -> &'static DownloadMap {
    DOWNLOADS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Snapshot of an in-flight (or just-failed) download, if any.
pub fn download_state(id: &str) -> Option<DlSnapshot> {
    downloads()
        .lock()
        .ok()?
        .get(id)
        .map(|(snap, _)| snap.clone())
}

/// Show `id` as downloading without a download, for the interface tests.
#[doc(hidden)]
pub fn preview_download(id: &str, received: u64, total: u64) {
    let snapshot = DlSnapshot {
        received,
        total: Some(total),
        phase: DlPhase::Downloading,
    };
    if let Ok(mut map) = downloads().lock() {
        map.insert(id.to_string(), (snapshot, Arc::default()));
    }
}

/// A download or verification of `id` is running.
fn busy(id: &str) -> bool {
    download_state(id)
        .is_some_and(|d| matches!(d.phase, DlPhase::Downloading | DlPhase::Installing))
}

type Job = Box<dyn FnOnce(&AtomicBool, &DownloadCallback) -> Result<(), String> + Send>;

/// Register a job for `id` (check and insert under one lock); `None`
/// when one is already running.
fn claim(id: &'static str, total: Option<u64>) -> Option<Arc<AtomicBool>> {
    let mut map = downloads().lock().ok()?;
    if map
        .get(id)
        .is_some_and(|(s, _)| matches!(s.phase, DlPhase::Downloading | DlPhase::Installing))
    {
        return None;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let snap = DlSnapshot {
        received: 0,
        total,
        phase: DlPhase::Downloading,
    };
    map.insert(id.to_string(), (snap, cancel.clone()));
    Some(cancel)
}

/// Run a claimed job, mirroring its events into the state map: removed
/// on success or cancel, `Failed` on error.
fn run_claimed(id: &'static str, cancel: &AtomicBool, job: Job) {
    let cb: DownloadCallback = Arc::new(move |ev| {
        if let Ok(mut map) = downloads().lock()
            && let Some((snap, _)) = map.get_mut(id)
        {
            match ev {
                DownloadEvent::Progress { received, total } => {
                    snap.received = received;
                    snap.total = total;
                    snap.phase = DlPhase::Downloading;
                }
                DownloadEvent::Installing => snap.phase = DlPhase::Installing,
                DownloadEvent::Done => {}
            }
        }
    });
    let result = job(cancel, &cb);
    if let Ok(mut map) = downloads().lock() {
        match result {
            Ok(()) => {
                map.remove(id);
            }
            Err(e) if e == CANCELLED => {
                map.remove(id);
            }
            Err(e) => {
                if let Some((snap, _)) = map.get_mut(id) {
                    snap.phase = DlPhase::Failed(e);
                }
            }
        }
    }
}

/// Start a job for `id` on its own thread. No-op if one is running.
fn start_job(id: &'static str, total: Option<u64>, job: Job) {
    let Some(cancel) = claim(id, total) else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name(format!("dl-{id}"))
        .spawn(move || run_claimed(id, &cancel, job));
    if let Err(e) = spawned {
        run_claimed(
            id,
            &AtomicBool::new(false),
            Box::new(move |_, _| Err(format!("thread: {e}"))),
        );
    }
}

/// Start a download on a worker thread. No-op if one is running.
pub fn start_download(data_dir: PathBuf, id: &'static str) {
    let Some(entry) = find_model(id) else {
        return;
    };
    start_job(
        id,
        None,
        Box::new(move |cancel, cb| download_model(&data_dir, entry, cancel, cb)),
    );
}

/// Cancel an in-flight download.
pub fn cancel_download(id: &str) {
    if let Ok(map) = downloads().lock()
        && let Some((_, cancel)) = map.get(id)
    {
        cancel.store(true, Ordering::SeqCst);
    }
}

fn find_asset(data_dir: &Path, id: &str) -> Option<Asset> {
    if let Some(model) = find_model(id) {
        return Some(model_asset(data_dir, model));
    }
    if id == ENGINE_PACK_ID {
        return engine_asset(data_dir).ok();
    }
    if id == CLEANUP_PACK_ID {
        return cleanup_engine_asset(data_dir).ok();
    }
    needle_asset(data_dir).ok().filter(|a| a.id == id)
}

/// Every installable with its asset view (models, then runtime packs).
fn all_assets(data_dir: &Path) -> Vec<Asset> {
    WHISPER_MODELS
        .iter()
        .chain(PARAKEET_MODELS)
        .chain(WHISTLE_MODELS)
        .chain(QWEN_MODELS)
        .chain(CLEANUP_MODELS)
        .map(|m| model_asset(data_dir, m))
        .chain(engine_asset(data_dir).ok())
        .chain(cleanup_engine_asset(data_dir).ok())
        .chain(needle_asset(data_dir).ok())
        .collect()
}

/// Clean interrupted download parts and verify pre-marker installs on
/// a worker thread. A retry reuses completed stage files that still verify.
pub fn spawn_legacy_verification(
    data_dir: PathBuf,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("verify-installs".to_string())
        .spawn(move || {
            for asset in all_assets(&data_dir) {
                if let Err(error) = asset.recover_interrupted_parts()
                    && error.kind() != std::io::ErrorKind::WouldBlock
                {
                    tracing::warn!(%error, asset = asset.id, "could not clean interrupted download");
                }
                if !asset.legacy || asset.dir.join(MARKER).exists() || !asset.installed() {
                    continue;
                }
                if let Some(cancel) = claim(asset.id, None) {
                    let id = asset.id;
                    run_claimed(id, &cancel, Box::new(move |c, cb| asset.adopt(c, cb)));
                }
            }
        })
}

#[cfg(test)]
/// Sparse files at the pinned sizes plus a marker: a verified install
/// of `id` (model or runtime pack) for tests.
pub(crate) fn fake_install(data_dir: &Path, id: &str) -> PathBuf {
    fake_install_with_script(data_dir, id, None)
}

#[cfg(test)]
pub(crate) fn fake_install_with_script(
    data_dir: &Path,
    id: &str,
    executable: Option<(&str, &str)>,
) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let asset = all_assets(data_dir)
        .into_iter()
        .find(|a| a.id == id)
        .expect(id);
    for pin in unique(asset.files) {
        let path = asset.dir.join(pin.name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if let Some((name, script)) = executable.filter(|(name, _)| *name == pin.name) {
            let mut contents = script.as_bytes().to_vec();
            assert!(contents.len() <= pin.bytes as usize, "{name}");
            contents.resize(pin.bytes as usize, b'\n');
            std::fs::write(&path, &contents).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        } else {
            std::fs::File::create(path)
                .unwrap()
                .set_len(pin.bytes)
                .unwrap();
        }
    }
    write_marker(&asset.dir, asset.files).unwrap();
    asset.dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix() {
        for (id, streams, hints) in [
            ("tiny", false, true),
            ("orukeet-v0.1.0", false, true),
            ("parakeet-tdt-0.6b-v3", false, true),
            ("cohere-transcribe-03-2026", false, false),
            ("qwen3-asr-1.7b", false, true),
            ("nemotron-speech-streaming-en-0.6b", true, true),
            ("whistle-v1", true, true),
        ] {
            assert_eq!(
                capabilities(find_model(id).unwrap()),
                (streams, hints),
                "{id}"
            );
        }
    }

    #[test]
    fn registry_is_complete_and_consistent() {
        for (models, count, recommended) in [
            (WHISPER_MODELS, 6, 1),
            // Parakeet for any computer, Cohere for a graphics card.
            (PARAKEET_MODELS, 6, 2),
            (QWEN_MODELS, 2, 1),
            (WHISTLE_MODELS, 1, 1),
            (CLEANUP_MODELS, 2, 1),
        ] {
            assert_eq!(models.len(), count);
            assert_eq!(models.iter().filter(|m| m.recommended).count(), recommended);
            for m in models {
                assert!(m.size_mb > 0 && m.archive.is_none(), "{}", m.id);
            }
        }
    }

    #[test]
    fn old_engine_files_are_found_and_removed_and_nothing_else() {
        let data = tempfile::tempdir().unwrap();
        let write = |path: &str| {
            let path = data.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"12345").unwrap();
        };
        let old = [
            "bin/whisper-cuda/whisper-server",
            "bin/sherpa-cpu/lib/libonnxruntime.so",
            "bin/qwen-vllm/venv/bin/python",
            "bin/.staging-qwen-qwen-vllm/half",
            "bin/.qwen-qwen-vllm.failed.log",
            "models/bark/bark-3.0/tokens.txt",
            "models/parakeet/parakeet-tdt-0.6b-v3/tokens.txt",
            "models/qwen/qwen3-asr-0.6b/merges.txt",
            "hotwords/orukeet-v0.1.0.txt",
        ];
        let kept = [
            "bin/speech-engine/libtranscribe.so",
            "bin/needle/needle",
            "models/whisper/base/ggml-base.bin",
            "models/whistle/whistle-v1/whistle.cact",
            "models/parakeet/orukeet-v0.1.0/orukeet-Q8_0.gguf",
            "state.db",
        ];
        old.iter().chain(&kept).for_each(|path| write(path));
        assert_eq!(old_engine_bytes(data.path()), 5 * old.len() as u64);
        delete_old_engine_files(data.path()).unwrap();
        assert!(old_engine_files(data.path()).is_empty());
        for path in old {
            assert!(!data.path().join(path).exists(), "{path}");
        }
        for path in kept {
            assert!(data.path().join(path).exists(), "{path}");
        }
    }

    #[test]
    fn an_install_needs_every_pinned_file_at_its_size() {
        let data = tempfile::tempdir().unwrap();
        let entry = find_model("orukeet-v0.1.0").unwrap();
        let dir = model_dir(data.path(), entry);
        std::fs::create_dir_all(&dir).unwrap();
        for pin in entry.files {
            std::fs::File::create(dir.join(pin.name))
                .unwrap()
                .set_len(pin.bytes)
                .unwrap();
        }
        assert!(!is_installed(data.path(), entry), "no verified marker");
        write_marker(&dir, entry.files).unwrap();
        assert!(is_installed(data.path(), entry));
        // Same size, rewritten: the mtime no longer matches the marker.
        let notice = dir.join("NOTICE");
        std::fs::OpenOptions::new()
            .write(true)
            .open(&notice)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1))
            .unwrap();
        assert!(!is_installed(data.path(), entry), "same-size rewrite");
        write_marker(&dir, entry.files).unwrap();
        std::fs::write(&notice, b"").unwrap();
        assert!(!is_installed(data.path(), entry), "empty file");
        std::fs::remove_file(&notice).unwrap();
        assert!(!is_installed(data.path(), entry), "missing file");
    }

    /// Loopback HTTP fixture: `GET /<name>` answers from `routes`
    /// (unknown names: 404). A `Stall` route sends its prefix and then
    /// holds the connection open without further bytes; `Cut` closes
    /// it after the prefix instead.
    enum Route {
        Body(Vec<u8>),
        Stall(Vec<u8>, u64),
        Cut(Vec<u8>, u64),
    }

    fn serve(routes: Vec<(&'static str, Route)>) -> String {
        use std::io::BufRead;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes = Arc::new(routes);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let routes = routes.clone();
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                            break;
                        }
                    }
                    let route = routes.iter().find(|(n, _)| format!("/{n}") == path);
                    let (body, length, stall) = match route {
                        Some((_, Route::Body(b))) => (b.as_slice(), b.len() as u64, false),
                        Some((_, Route::Stall(b, len))) => (b.as_slice(), *len, true),
                        Some((_, Route::Cut(b, len))) => (b.as_slice(), *len, false),
                        None => {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            return;
                        }
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                    let _ = stream.flush();
                    if stall {
                        // Hold the socket open until the client gives up.
                        let mut sink = [0u8; 1];
                        let _ = reader.read(&mut sink);
                    }
                });
            }
        });
        base
    }

    fn pin_body(name: &'static str, body: &[u8]) -> PinnedFile {
        use sha2::Digest;
        PinnedFile {
            name,
            bytes: body.len() as u64,
            sha256: Box::leak(sha256_hex(sha2::Sha256::new_with_prefix(body)).into_boxed_str()),
        }
    }

    fn fixture_pack(files: Vec<PinnedFile>) -> &'static [PinnedFile] {
        Box::leak(files.into_boxed_slice())
    }

    /// Loose-file asset (models, needle).
    fn loose(dest: &Path, base: &str, files: &'static [PinnedFile]) -> Asset {
        Asset {
            id: "fixture",
            data_dir: dest.parent().unwrap().to_path_buf(),
            dir: dest.to_path_buf(),
            url: base.to_string(),
            archive: None,
            files,
            executable: false,
            legacy: false,
        }
    }

    fn install(
        dest: &Path,
        pack: &'static [PinnedFile],
        base: &str,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let cb: DownloadCallback = Arc::new(|_| {});
        loose(dest, base, pack).install(std::time::Duration::from_secs(5), cancel, &cb)
    }

    fn leftover_parts(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.ends_with(".part"))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn install_sync_failure_restores_previous_directory_and_allows_retry() {
        for replacing in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let dest = root.path().join("live");
            let staging = staging_dir(&dest);
            std::fs::create_dir(&staging).unwrap();
            std::fs::write(staging.join("model"), "new").unwrap();
            if replacing {
                std::fs::create_dir(&dest).unwrap();
                std::fs::write(dest.join("model"), "old").unwrap();
            }
            let error = publish_install(&staging, &dest, |_| {
                assert_eq!(std::fs::read_to_string(dest.join("model")).unwrap(), "new");
                Err(std::io::Error::other("injected parent sync failure"))
            })
            .unwrap_err();
            assert_eq!(error.to_string(), "injected parent sync failure");
            if replacing {
                assert_eq!(std::fs::read_to_string(dest.join("model")).unwrap(), "old");
            } else {
                assert!(!dest.exists());
            }
            assert_eq!(
                std::fs::read_to_string(staging.join("model")).unwrap(),
                "new"
            );
            publish_install(&staging, &dest, std::fs::File::sync_all).unwrap();
            assert_eq!(std::fs::read_to_string(dest.join("model")).unwrap(), "new");
            assert!(!staging.exists());
        }
    }

    #[test]
    fn delete_rejects_an_install_that_owns_the_staging_directory() {
        let root = tempfile::tempdir().unwrap();
        let data_dir = root.path().to_path_buf();
        let dest = root.path().join("fixture");
        let pack = fixture_pack(vec![pin_body("weights.bin", b"weights")]);
        let asset = loose(&dest, "", pack);
        let same_asset = loose(&dest, "", pack);
        std::fs::create_dir_all(asset.staging()).unwrap();
        std::fs::write(asset.staging().join("weights.bin"), b"weights").unwrap();
        let cb: DownloadCallback = Arc::new(move |event| {
            if matches!(event, DownloadEvent::Installing) {
                assert_eq!(
                    same_asset.delete().unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                assert_eq!(
                    try_lock_download_cache(&data_dir).unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
            }
        });
        asset
            .install(
                std::time::Duration::from_secs(1),
                &AtomicBool::new(false),
                &cb,
            )
            .unwrap();
        assert!(asset.installed());
        let clear_cache = try_lock_download_cache(root.path()).unwrap();
        assert_eq!(
            asset.delete().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            asset.lock_for_change().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let inherited_handle = clear_cache.0.try_clone().unwrap();
        drop(clear_cache);
        asset.delete().unwrap();
        drop(inherited_handle);
        assert!(!asset.installed());
    }

    #[test]
    fn installer_publishes_only_verified_files() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("model").join("fixture");
        let staging = staging_dir(&dest);
        let pack = fixture_pack(vec![
            pin_body("encoder.int8.onnx", b"weights"),
            pin_body("tokens.txt", b"a 0\n"),
        ]);
        let cancel = AtomicBool::new(false);

        // Same size, wrong bytes.
        let base = serve(vec![
            ("encoder.int8.onnx", Route::Body(b"weights".to_vec())),
            ("tokens.txt", Route::Body(b"b 0\n".to_vec())),
        ]);
        let err = install(&dest, pack, &base, &cancel).unwrap_err();
        assert!(err.contains("sha256 mismatch"), "{err}");
        assert!(!dest.exists());
        assert!(leftover_parts(&staging).is_empty());

        // Short, empty and oversized bodies.
        for body in [&b"a "[..], b"", b"a 0\nextra"] {
            let base = serve(vec![
                ("encoder.int8.onnx", Route::Body(b"weights".to_vec())),
                ("tokens.txt", Route::Body(body.to_vec())),
            ]);
            let err = install(&dest, pack, &base, &cancel).unwrap_err();
            assert!(err.contains("bytes"), "{err}");
            assert!(!dest.exists());
            assert!(leftover_parts(&staging).is_empty());
        }

        // 404 is an error, not an empty file.
        let base = serve(vec![(
            "encoder.int8.onnx",
            Route::Body(b"weights".to_vec()),
        )]);
        let err = install(&dest, pack, &base, &cancel).unwrap_err();
        assert!(err.contains("404"), "{err}");
        assert!(!dest.exists());

        // The encoder verified above stays staged and is reused (the
        // server no longer has it); a corrupted staged file is refetched.
        std::fs::write(staging.join("tokens.txt"), b"bad\n").unwrap();
        let base = serve(vec![("tokens.txt", Route::Body(b"a 0\n".to_vec()))]);
        install(&dest, pack, &base, &cancel).unwrap();
        assert_eq!(
            std::fs::read(dest.join("encoder.int8.onnx")).unwrap(),
            b"weights"
        );
        assert_eq!(std::fs::read(dest.join("tokens.txt")).unwrap(), b"a 0\n");
        assert!(!staging.exists());
        assert!(leftover_parts(&dest).is_empty());
        assert!(loose(&dest, "", pack).installed());

        // A flipped byte (same size, original mtime restored) still
        // invalidates the marker through ctime; reinstall re-hashes in
        // place, keeps the encoder and refetches tokens.
        use std::os::unix::fs::FileExt;
        let mtime = std::fs::metadata(dest.join("tokens.txt"))
            .unwrap()
            .modified()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let tokens = std::fs::OpenOptions::new()
            .write(true)
            .open(dest.join("tokens.txt"))
            .unwrap();
        tokens.write_all_at(b"z", 0).unwrap();
        tokens.set_modified(mtime).unwrap();
        assert!(!loose(&dest, "", pack).installed());
        let base = serve(vec![("tokens.txt", Route::Body(b"a 0\n".to_vec()))]);
        install(&dest, pack, &base, &cancel).unwrap();
        assert_eq!(std::fs::read(dest.join("tokens.txt")).unwrap(), b"a 0\n");
        assert!(loose(&dest, "", pack).installed());
    }

    #[test]
    fn cancel_after_a_cached_file_does_not_publish() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("model").join("fixture");
        let staging = staging_dir(&dest);
        let pack = fixture_pack(vec![
            pin_body("encoder.int8.onnx", b"weights"),
            pin_body("tokens.txt", b"a 0\n"),
        ]);
        // Both files already staged and valid: no request is needed.
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("encoder.int8.onnx"), b"weights").unwrap();
        std::fs::write(staging.join("tokens.txt"), b"a 0\n").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        // Cancel lands right after the first cached file verifies.
        let cb: DownloadCallback = Arc::new(move |_| flag.store(true, Ordering::SeqCst));
        let err = loose(&dest, "http://127.0.0.1:9", pack)
            .install(std::time::Duration::from_secs(1), &cancel, &cb)
            .unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(!dest.exists());
        assert!(!staging.exists());

        // Cancel after every file verified still blocks the publish.
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("encoder.int8.onnx"), b"weights").unwrap();
        std::fs::write(staging.join("tokens.txt"), b"a 0\n").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let cb: DownloadCallback = Arc::new(move |ev| {
            if matches!(ev, DownloadEvent::Progress { received, total } if Some(received) == total)
            {
                flag.store(true, Ordering::SeqCst);
            }
        });
        let err = loose(&dest, "http://127.0.0.1:9", pack)
            .install(std::time::Duration::from_secs(1), &cancel, &cb)
            .unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(!dest.exists());
    }

    #[test]
    fn cancel_resolves_during_a_stalled_body() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("model").join("fixture");
        let pack = fixture_pack(vec![pin_body("encoder.int8.onnx", &[7u8; 4096])]);
        let base = serve(vec![(
            "encoder.int8.onnx",
            Route::Stall(vec![7u8; 1024], 4096),
        )]);
        // Cancel lands while the worker is blocked inside the read.
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let tx = std::sync::Mutex::new(tx);
        let cb: DownloadCallback = Arc::new(move |_| {
            let _ = tx.lock().unwrap().send(());
        });
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let _ = rx.recv();
            std::thread::sleep(std::time::Duration::from_millis(200));
            flag.store(true, Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        let err = loose(&dest, &base, pack)
            .install(std::time::Duration::from_secs(1), &cancel, &cb)
            .unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert!(!dest.exists());
        assert!(leftover_parts(&staging_dir(&dest)).is_empty());
    }

    #[test]
    fn find_model_resolves_all_ids() {
        for id in [
            "tiny",
            "base",
            "turbo",
            "orukeet-v0.1.0",
            "cohere-transcribe-03-2026",
            "qwen3-asr-0.6b",
        ] {
            assert!(find_model(id).is_some(), "{id}");
        }
        assert!(find_model("nope").is_none());
    }

    /// Full download round-trip against HuggingFace (75MB).
    /// Ignored by default: needs network. Proves streaming,
    /// progress events, size check and install layout.
    #[test]
    #[ignore]
    fn downloads_tiny_model() {
        let data = std::env::temp_dir().join(format!("mywhisper-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let entry = find_model("tiny").unwrap();
        let cancel = AtomicBool::new(false);
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let ev = events.clone();
        let cb: DownloadCallback = std::sync::Arc::new(move |e| {
            ev.lock().unwrap().push(format!("{e:?}"));
        });
        download_model(&data, entry, &cancel, &cb).expect("tiny download");
        assert!(is_installed(&data, entry));
        let log = events.lock().unwrap();
        assert!(
            log.iter().any(|e| e.contains("Progress")),
            "no progress events"
        );
        assert!(log.last().unwrap().contains("Done"));
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Real round trip of the small pinned assets (needle, Whistle,
    /// speech engine; ~40MB). Ignored by default: needs network.
    /// Proves their URLs, archive members, sizes and hashes upstream.
    #[test]
    #[ignore]
    fn downloads_small_assets() {
        let data = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let cb: DownloadCallback = Arc::new(|_| {});
        download_needle_pack(data.path(), &cancel, &cb).expect("needle");
        assert!(needle_installed(data.path()));
        let whistle = find_model("whistle-v1").unwrap();
        download_model(data.path(), whistle, &cancel, &cb).expect("whistle");
        assert!(is_installed(data.path(), whistle));
        let engine = engine_asset(data.path()).unwrap();
        engine.install(READ_TIMEOUT, &cancel, &cb).expect("engine");
        assert!(engine_installed(data.path()));
    }

    #[test]
    fn whisper_stems_map_to_filenames() {
        assert_eq!(whisper_file_stem("base"), "base");
        assert_eq!(whisper_file_stem("large"), "large-v3");
        assert_eq!(whisper_file_stem("turbo"), "large-v3-turbo");
    }

    /// Every advertised model and runtime pack pins each installed file
    /// (and its archive) to a size and SHA-256, and fetches from a
    /// fixed revision wherever the host has one (GitHub release tags
    /// are names, not commits: those archives are pinned by hash).
    #[test]
    fn every_asset_pins_exact_files() {
        let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
        let data = tempfile::tempdir().unwrap();
        let assets = all_assets(data.path());
        assert_eq!(
            assets.len(),
            WHISPER_MODELS.len()
                + PARAKEET_MODELS.len()
                + WHISTLE_MODELS.len()
                + QWEN_MODELS.len()
                + CLEANUP_MODELS.len()
                + 3
        );
        for a in &assets {
            assert!(!a.files.is_empty(), "{}", a.id);
            for f in a.files.iter().chain(a.archive.as_ref().map(|x| &x.file)) {
                assert!(f.bytes > 0 && hex(f.sha256, 64), "{} {}", a.id, f.name);
                assert!(
                    !f.name.contains("..") && !f.name.starts_with('/'),
                    "{}",
                    f.name
                );
            }
            if a.url.starts_with("https://huggingface.co/") {
                let rev = a.url.split("/resolve/").nth(1).unwrap();
                assert!(hex(&rev[..40], 40), "{} fetches a moving ref", a.id);
            } else {
                assert!(a.url.starts_with("https://github.com/"), "{}", a.id);
                assert!(a.url.ends_with(a.archive.unwrap().file.name), "{}", a.id);
            }
        }
        // What each engine loads is among its pinned files.
        let names = |files: &[PinnedFile]| files.iter().map(|f| f.name).collect::<Vec<_>>();
        for m in PARAKEET_MODELS.iter().chain(QWEN_MODELS) {
            let names = names(m.files);
            assert!(names[0].ends_with(".gguf"), "{}", m.id);
            assert_eq!(names[1..], ["LICENSE", "NOTICE"], "{}", m.id);
        }
        for m in WHISPER_MODELS {
            let bin = format!("ggml-{}.bin", whisper_file_stem(m.id));
            assert_eq!(names(m.files), [bin.as_str()]);
        }
        for files in [ENGINE_X86_64, ENGINE_ARM64] {
            let names = names(files);
            for f in ["libtranscribe.so", "libggml-vulkan.so", "licenses/LICENSE"] {
                assert!(names.contains(&f), "{f}");
            }
        }
    }

    fn tar_gz_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(enc);
        for (name, body) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            // Raw name bytes: the builder itself refuses `..` paths.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            tar.append(&header, *body).unwrap();
        }
        // A link member must never be followed or written.
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        tar.append_link(&mut link, "top/tokens.txt.link", "/etc/passwd")
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }

    /// Archive asset (the speech engine).
    fn archived(
        dest: &Path,
        base: &str,
        archive: Archive,
        files: &'static [PinnedFile],
        executable: bool,
    ) -> Asset {
        Asset {
            url: format!("{base}/{}", archive.file.name),
            archive: Some(archive),
            executable,
            ..loose(dest, base, files)
        }
    }

    fn noop() -> DownloadCallback {
        Arc::new(|_| {})
    }

    #[test]
    fn archive_installs_publish_only_verified_pinned_members() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("parakeet").join("fixture");
        let staging = staging_dir(&dest);
        let files = fixture_pack(vec![
            pin_body("encoder.int8.onnx", b"weights"),
            pin_body("tokens.txt", b"a 0\n"),
        ]);
        let good = tar_gz_of(&[
            ("top/encoder.int8.onnx", b"weights"),
            ("top/tokens.txt", b"a 0\n"),
            ("top/test_wavs/0.wav", b"RIFF"),
            ("top/../../escape.txt", b"x"),
        ]);
        let archive_of = |body: &[u8]| Archive {
            file: pin_body("model.tar.gz", body),
            member: below_top,
        };
        let cancel = AtomicBool::new(false);
        let timeout = std::time::Duration::from_secs(5);
        let run = |asset: &Asset| asset.install(timeout, &cancel, &noop());

        // The archive itself is pinned: same size, other bytes.
        let mut forged = good.clone();
        let last = forged.len() - 1;
        forged[last] ^= 1;
        let base = serve(vec![("model.tar.gz", Route::Body(forged))]);
        let err = run(&archived(&dest, &base, archive_of(&good), files, false)).unwrap_err();
        assert!(err.contains("sha256 mismatch"), "{err}");
        assert!(!dest.exists());
        assert!(!staging.join(".archive.part").exists());

        // A body cut short mid-transfer leaves no partial file.
        let base = serve(vec![(
            "model.tar.gz",
            Route::Cut(good[..good.len() / 2].to_vec(), good.len() as u64),
        )]);
        let err = run(&archived(&dest, &base, archive_of(&good), files, false)).unwrap_err();
        assert!(err.contains("model.tar.gz"), "{err}");
        assert!(!dest.exists());
        assert!(std::fs::read_dir(&staging).unwrap().next().is_none());

        // Archive verifies, but a member is not the pinned file.
        let wrong = tar_gz_of(&[
            ("top/encoder.int8.onnx", b"weightz"),
            ("top/tokens.txt", b"a 0\n"),
        ]);
        let base = serve(vec![("model.tar.gz", Route::Body(wrong.clone()))]);
        let err = run(&archived(&dest, &base, archive_of(&wrong), files, false)).unwrap_err();
        assert!(err.contains("encoder.int8.onnx: sha256 mismatch"), "{err}");
        assert!(!dest.exists());
        assert!(leftover_parts(&staging).is_empty());

        // A pinned member missing from the archive.
        let short = tar_gz_of(&[("top/encoder.int8.onnx", b"weights")]);
        let base = serve(vec![("model.tar.gz", Route::Body(short.clone()))]);
        let err = run(&archived(&dest, &base, archive_of(&short), files, false)).unwrap_err();
        assert!(err.contains("archive lacks"), "{err}");
        assert!(!dest.exists());

        // Good archive: only the pinned files are published.
        let base = serve(vec![("model.tar.gz", Route::Body(good.clone()))]);
        let asset = archived(&dest, &base, archive_of(&good), files, false);
        run(&asset).unwrap();
        assert!(asset.installed());
        assert_eq!(std::fs::read(dest.join("tokens.txt")).unwrap(), b"a 0\n");
        assert!(!dest.join("test_wavs").exists());
        assert!(!dest.join("tokens.txt.link").exists());
        assert!(!root.path().join("escape.txt").exists());
        assert!(!staging.exists());

        // A bad staged file with the same name must not hide a good live
        // one. Failed repair must leave both live files and the marker.
        let offline = archived(&dest, "http://127.0.0.1:9", archive_of(&good), files, false);
        std::fs::write(dest.join("tokens.txt"), b"b 0\n").unwrap();
        assert!(!asset.installed());
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join("encoder.int8.onnx"), b"weightz").unwrap();
        let marker = std::fs::read(dest.join(MARKER)).unwrap();
        assert!(run(&offline).is_err());
        assert_eq!(std::fs::read(dest.join("tokens.txt")).unwrap(), b"b 0\n");
        assert_eq!(std::fs::read(dest.join(MARKER)).unwrap(), marker);
        let staged_encoder = staging.join("encoder.int8.onnx");
        assert_eq!(std::fs::read(&staged_encoder).unwrap(), b"weights");

        // Repair extracts only the missing member and publishes the
        // exact staged encoder that already verified.
        use std::os::unix::fs::MetadataExt;
        let encoder_inode = staged_encoder.metadata().unwrap().ino();
        run(&asset).unwrap();
        assert_eq!(
            dest.join("encoder.int8.onnx").metadata().unwrap().ino(),
            encoder_inode
        );
        assert_eq!(std::fs::read(dest.join("tokens.txt")).unwrap(), b"a 0\n");
        std::fs::remove_file(dest.join(MARKER)).unwrap();
        assert!(!offline.installed(), "no marker, no install");
        // Interrupted extraction left valid members and a partial archive.
        // Cached members let the retry skip the download entirely.
        std::fs::create_dir(&staging).unwrap();
        std::fs::copy(dest.join("encoder.int8.onnx"), &staged_encoder).unwrap();
        std::fs::copy(dest.join("tokens.txt"), staging.join("tokens.txt")).unwrap();
        std::fs::write(staging.join(".archive.part"), b"incomplete").unwrap();
        std::fs::write(staging.join("tokens.txt.part"), b"incomplete").unwrap();
        std::fs::create_dir(staging.join("unexpected")).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let cancel_on_publish = flag.clone();
        let cb: DownloadCallback = Arc::new(move |event| {
            if matches!(event, DownloadEvent::Installing) {
                cancel_on_publish.store(true, Ordering::SeqCst);
            }
        });
        assert_eq!(
            offline.install(timeout, &flag, &cb).unwrap_err(),
            "cancelled"
        );
        assert_eq!(
            dest.join("encoder.int8.onnx").metadata().unwrap().ino(),
            encoder_inode
        );
        run(&offline).unwrap();
        assert!(offline.installed());
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 3);
        assert!(!staging.exists());
    }

    #[test]
    fn cancel_returns_to_download_and_failures_can_be_removed() {
        let data = tempfile::tempdir().unwrap();
        for id in ["small", ENGINE_PACK_ID, NEEDLE_ENGINE_ID] {
            let staging = staging_of(data.path(), id).expect(id);
            let run = |error: &'static str| {
                let cancel = claim(id, None).expect(id);
                assert!(
                    !has_incomplete(data.path(), id),
                    "{id}: a job owns the files"
                );
                assert!(discard_incomplete(data.path(), id).is_err());
                run_claimed(id, &cancel, Box::new(move |_, _| Err(error.to_string())));
            };
            run(CANCELLED);
            assert!(download_state(id).is_none(), "{id}: cancel is not an error");

            std::fs::create_dir_all(&staging).unwrap();
            assert!(!has_incomplete(data.path(), id), "{id}: empty staging");
            std::fs::write(staging.join("weights"), b"half").unwrap();
            // The previous install must survive removing the leftovers.
            let live = find_asset(data.path(), id).map(|_| fake_install(data.path(), id));
            run("http status: 500");
            assert!(has_incomplete(data.path(), id));
            let locks = lock_asset_change(data.path(), id).unwrap();
            assert!(discard_incomplete(data.path(), id).is_err());
            assert!(download_state(id).is_some(), "{id}: still offers removal");
            drop(locks);
            discard_incomplete(data.path(), id).unwrap();
            assert!(!staging.exists() && download_state(id).is_none(), "{id}");
            assert!(live.is_none_or(|dir| dir.join(MARKER).is_file()), "{id}");
        }
    }

    #[test]
    fn precancelled_tiny_reinstall_keeps_verified_model() {
        let data = tempfile::tempdir().unwrap();
        let entry = find_model("tiny").unwrap();
        let dir = fake_install(data.path(), entry.id);
        let marker = std::fs::read(dir.join(MARKER)).unwrap();
        let err = download_model(data.path(), entry, &AtomicBool::new(true), &noop()).unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(is_installed(data.path(), entry));
        assert_eq!(std::fs::read(dir.join(MARKER)).unwrap(), marker);
        assert!(!has_incomplete(data.path(), entry.id));
    }

    #[test]
    fn cancel_during_extraction_does_not_install() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("bin").join("fixture");
        let files = fixture_pack(vec![pin_body("lib/engine.so", b"\x7fELF")]);
        let body = tar_gz_of(&[("top/lib/engine.so", b"\x7fELF")]);
        let archive = Archive {
            file: pin_body("engine.tar.gz", &body),
            member: below_top,
        };
        let base = serve(vec![("engine.tar.gz", Route::Body(body))]);
        let asset = archived(&dest, &base, archive, files, true);
        // Cancel lands once the archive verified, as extraction starts.
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let cb: DownloadCallback = Arc::new(move |ev| {
            if matches!(ev, DownloadEvent::Installing) {
                flag.store(true, Ordering::SeqCst);
            }
        });
        let err = asset
            .install(std::time::Duration::from_secs(5), &cancel, &cb)
            .unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(!dest.exists());
        assert!(!asset.installed());
        assert!(leftover_parts(&staging_dir(&dest)).is_empty());

        // Uncancelled: the release files install executable.
        asset
            .install(
                std::time::Duration::from_secs(5),
                &AtomicBool::new(false),
                &noop(),
            )
            .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dest.join("lib/engine.so"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        assert!(asset.installed());
    }

    #[test]
    fn loose_downloads_clean_up_cut_bodies() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("whisper").join("fixture");
        let files = fixture_pack(vec![pin_body("ggml-fixture.bin", &[3u8; 4096])]);
        let base = serve(vec![(
            "ggml-fixture.bin",
            Route::Cut(vec![3u8; 1024], 4096),
        )]);
        let err = install(&dest, files, &base, &AtomicBool::new(false)).unwrap_err();
        assert!(err.contains("ggml-fixture.bin"), "{err}");
        assert!(!dest.exists());
        assert!(leftover_parts(&staging_dir(&dest)).is_empty());
    }

    #[test]
    fn unmarked_installs_count_at_pinned_sizes_until_verified() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("whisper").join("fixture");
        let files = fixture_pack(vec![
            pin_body("encoder.int8.onnx", b"weights"),
            pin_body("tokens.txt", b"a 0\n"),
            // Second accepted build of a file upstream replaced in place.
            pin_body("encoder.int8.onnx", b"weights-v2"),
        ]);
        let legacy = Asset {
            legacy: true,
            ..loose(&dest, "http://127.0.0.1:9", files)
        };
        let cancel = AtomicBool::new(false);
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("encoder.int8.onnx"), b"weights-v2").unwrap();
        // Truncated by an interrupted old install: not installed.
        std::fs::write(dest.join("tokens.txt"), b"a ").unwrap();
        assert!(!legacy.installed());
        std::fs::write(dest.join("tokens.txt"), b"a 0\n").unwrap();
        assert!(legacy.installed(), "pinned sizes, no marker yet");
        legacy.adopt(&cancel, &noop()).unwrap();
        assert!(legacy.installed());
        assert!(dest.join(MARKER).exists());

        // Same size, wrong bytes: counts until hashed, then reads as
        // not installed while keeping the original files.
        std::fs::remove_file(dest.join(MARKER)).unwrap();
        std::fs::write(dest.join("tokens.txt"), b"b 0\n").unwrap();
        assert!(legacy.installed());
        let err = legacy.adopt(&cancel, &noop()).unwrap_err();
        assert!(err.contains("tokens.txt failed verification"), "{err}");
        assert!(!legacy.installed());
        assert_eq!(
            std::fs::read(dest.join("encoder.int8.onnx")).unwrap(),
            b"weights-v2"
        );
        assert!(!staging_dir(&dest).exists());
        // A download then refetches only the bad file.
        let base = serve(vec![("tokens.txt", Route::Body(b"a 0\n".to_vec()))]);
        install(&dest, files, &base, &cancel).unwrap();
        assert!(legacy.installed());
        assert!(dest.join(MARKER).exists());
    }

    #[test]
    fn startup_cleans_only_unlocked_installer_parts() {
        let data = tempfile::tempdir().unwrap();
        let model = model_asset(data.path(), find_model("tiny").unwrap());
        let model_stage = model.staging();
        std::fs::create_dir_all(model_stage.parent().unwrap()).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let untouched = elsewhere.path().join("ggml-tiny.bin.part");
        std::fs::write(&untouched, b"outside staging").unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &model_stage).unwrap();

        let runtime = engine_asset(data.path()).unwrap();
        let stage = runtime.staging();
        std::fs::create_dir_all(stage.join("licenses")).unwrap();
        let library = stage.join("licenses/LICENSE");
        let library_part = stage.join("licenses/LICENSE.part");
        let archive_part = stage.join(".archive.part");
        let unknown_part = stage.join("custom.part");
        for path in [&library, &library_part, &archive_part, &unknown_part] {
            std::fs::write(path, b"fixture").unwrap();
        }

        let start = || {
            spawn_legacy_verification(data.path().to_path_buf())
                .unwrap()
                .join()
                .unwrap();
        };
        let live_install = runtime.lock_for_change().unwrap();
        start();
        assert!(library_part.is_file() && archive_part.is_file());
        drop(live_install);
        start();
        assert!(!library_part.exists() && !archive_part.exists());
        assert!(library.is_file() && unknown_part.is_file());
        assert_eq!(std::fs::read(&untouched).unwrap(), b"outside staging");
    }

    #[test]
    fn legacy_verification_runs_off_thread_and_flags_bad_installs() {
        let data = tempfile::tempdir().unwrap();
        let entry = find_model("whistle-v1").unwrap();
        // Right size, wrong bytes, no marker: an old install.
        let dir = model_dir(data.path(), entry);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::File::create(dir.join("whistle.cact"))
            .unwrap()
            .set_len(entry.files[0].bytes)
            .unwrap();
        let sidecar = dir.join("whistle.json");
        std::fs::write(&sidecar, b"legacy sidecar").unwrap();
        assert!(is_installed(data.path(), entry));
        spawn_legacy_verification(data.path().to_path_buf())
            .unwrap()
            .join()
            .unwrap();
        assert!(!is_installed(data.path(), entry));
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"legacy sidecar");
        assert!(dir.join("whistle.cact").is_file());
        assert!(!has_incomplete(data.path(), entry.id));
        match download_state(entry.id).map(|d| d.phase) {
            Some(DlPhase::Failed(e)) => assert!(e.contains("failed verification"), "{e}"),
            other => panic!("unexpected {other:?}"),
        }
        delete_model(data.path(), entry).unwrap();
        assert!(!has_incomplete(data.path(), entry.id));
        downloads().lock().unwrap().remove(entry.id);
    }

    #[test]
    fn delete_waits_for_running_jobs() {
        let data = tempfile::tempdir().unwrap();
        let dir = fake_install(data.path(), ENGINE_PACK_ID);
        let cancel = claim(ENGINE_PACK_ID, None).unwrap();
        assert!(claim(ENGINE_PACK_ID, None).is_none(), "one job per id");
        assert!(delete_engine(data.path()).is_err());
        assert!(dir.exists());
        run_claimed(ENGINE_PACK_ID, &cancel, Box::new(|_, _| Ok(())));
        delete_engine(data.path()).unwrap();
        assert!(!dir.exists());
    }
}

// ---------------------------------------------------------------- engine pack

/// transcribe.cpp, the library every local model except Whistle runs on:
/// its release build with one module per processor generation, plus
/// Vulkan for graphics cards of any maker. [`crate::engine`] loads it.
pub const ENGINE_PACK_ID: &str = "speech-engine";

const ENGINE_RELEASE: &str =
    "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0";

const ENGINE_X86_64: &[PinnedFile] = &[
    pin(
        "libggml-base.so",
        857_936,
        "7869e9bb3f918e543228b3b192ac228e4a02dd41f31a84a9abd9d8b3cd97930e",
    ),
    pin(
        "libggml-cpu-alderlake.so",
        1_335_368,
        "d44678a4d2b8ecdd2cdb21219fa74bae9da33da0a0558bede2911ed6864a3db3",
    ),
    pin(
        "libggml-cpu-cannonlake.so",
        1_523_784,
        "b7d2fd4e7a0c41b9875ebc5d7019b06c1d76032e35084deef4832e1f03c833f6",
    ),
    pin(
        "libggml-cpu-cascadelake.so",
        1_536_072,
        "836d8d74d354dccfaaa7e76a1cc8a6bc78cfa5ca914c2a31f77ad64b3a8a2fd1",
    ),
    pin(
        "libggml-cpu-cooperlake.so",
        1_536_072,
        "eb3a3688b4da149bbb68f38da0790efeb1b7bd9cbf73bbb237f11762a483fe23",
    ),
    pin(
        "libggml-cpu-haswell.so",
        1_335_368,
        "a0733a2a7fc2921bb93c24f241cf1dab26bcef7b50b83e322ede751d3ff5ad10",
    ),
    pin(
        "libggml-cpu-icelake.so",
        1_536_072,
        "fda61b36a7e3b061fa64e0cf32b65bc1b0b3e915dcfe3705111d2d4f9e3193d8",
    ),
    pin(
        "libggml-cpu-ivybridge.so",
        1_265_736,
        "e668bcb790574ceb819e70e8e200a7022c3ab34eb7bbdeef29532ffbfbbed48a",
    ),
    pin(
        "libggml-cpu-piledriver.so",
        1_261_640,
        "54b06c91eb8b915b28bb4d8502647db48ba70dad85d1425c15c57f0fa9f749ab",
    ),
    pin(
        "libggml-cpu-sandybridge.so",
        1_249_352,
        "5c5a4fcba5c2635ff22d99022e5b62862142b320621b179cf33d235f2b6e62c3",
    ),
    pin(
        "libggml-cpu-sapphirerapids.so",
        1_818_920,
        "37604fb8df5b50751f99b09d23549cfe77efc512527d3bf7eb3ff07465db6f06",
    ),
    pin(
        "libggml-cpu-skylakex.so",
        1_527_880,
        "d0c9e442ff57eeb61e753fa990a4e21f053b744817cd76be8396d3b9eb6f67a4",
    ),
    pin(
        "libggml-cpu-sse42.so",
        946_248,
        "6bece7bd519ddc86a792867badd23737435485cbf28a5e8dcbfcfd737ac50f1c",
    ),
    pin(
        "libggml-cpu-x64.so",
        921_672,
        "bb0b773429822a14d9dfc4c522a2aadbb2e3990dbcc6cd2c241612331a2bcb53",
    ),
    pin(
        "libggml-cpu-zen4.so",
        1_536_072,
        "a641dcbdfcee68ff9538869f88e6277ce06bafff581196c2ae9a5f66a8859157",
    ),
    pin(
        "libggml-vulkan.so",
        43_688_072,
        "c41cde31f5145e2b0f926f14afdd29badb4fd001be11b4a981278b00f2eab072",
    ),
    pin(
        "libggml.so",
        220_776,
        "33d3f90688fc5438b54c9e8068725879eb6a4fd0617d845e601b6f4524f79536",
    ),
    pin(
        "libtranscribe.so",
        3_130_856,
        "3db83a5f0e13455a3523d21933c985b3d6b4984ec4def9f2f8138d4620ffbfcf",
    ),
    pin(
        "licenses/LICENSE",
        1_083,
        "86a53633b56f6b029d3cb42158bcc7aac0cdff898aceb13e83b93e368bbc4ac6",
    ),
    pin(
        "licenses/ggml/LICENSE",
        1_078,
        "94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d",
    ),
    pin(
        "licenses/src/third_party/miniz/LICENSE",
        1_162,
        "6f20fa7672b00e2e975c291df737cf227addf3ad32e36fef3fe0f416e4664d3d",
    ),
    pin(
        "licenses/src/third_party/silero_vad/LICENSE",
        1_075,
        "2e63e9a38b6e8fc0c7bc37ce174caca1862870856c6daf5697cfb785e925520b",
    ),
];
const ENGINE_ARM64: &[PinnedFile] = &[
    pin(
        "libggml-base.so",
        857_944,
        "9917647b0307f2d2a0754cf045480fd375db7a55033cbaa2518fd8d30a01f94b",
    ),
    pin(
        "libggml-cpu-armv8.0_1.so",
        987_216,
        "d8006e001a85437e2aacaa132fa1fbe7fe5d593d5fce9be9adf5bc4317108ed0",
    ),
    pin(
        "libggml-cpu-armv8.2_1.so",
        987_200,
        "cd8028167818e07f7339207411b7519eb869dc7353f655c5864085505daeb184",
    ),
    pin(
        "libggml-cpu-armv8.2_2.so",
        987_200,
        "289a2433382a947b81c0d410cd91dfe903a2ba7ddfc5987621faa6f57199e4e8",
    ),
    pin(
        "libggml-cpu-armv8.2_3.so",
        987_192,
        "05fc01039ccb73cbea9f040b6868a9ef2bac05d9ee810ba711a7e3e4ae67cf1b",
    ),
    pin(
        "libggml-cpu-armv8.6_1.so",
        987_192,
        "671a3ef2a088d3595f78ba2c5629fab30052bc84f6d8b1bdb1f09fc4db0e1236",
    ),
    pin(
        "libggml-cpu-armv8.6_2.so",
        987_192,
        "0c381e7fef95133349c928f1b22efe5915a9ce168f3fbfcba0e68f161252c65e",
    ),
    pin(
        "libggml-cpu-armv9.2_1.so",
        1_052_728,
        "95efd3d79dcfb32fb585788a48948c30afa094386fa4a32a180aac55d7e26cd7",
    ),
    pin(
        "libggml-cpu-armv9.2_2.so",
        1_052_728,
        "6669af0a3150e8bc87336bdbf5768fdd1e21e40bcd70ed0798fd21f14e6e9096",
    ),
    pin(
        "libggml-vulkan.so",
        43_655_392,
        "0b9d3c3d26daf4b0f73b1aea38a47e2d90af81d6c897f393d496c1fe22802476",
    ),
    pin(
        "libggml.so",
        266_024,
        "0fc2eee5d550965d0cdb5cb22c1654b03da6dadb9abb5848a1c00c8a9174eabf",
    ),
    pin(
        "libtranscribe.so",
        2_627_120,
        "4a1bcb4ccebdf974f2eabb4c506d6b644bd0c107bb8fbe1e9ae27f57144dc157",
    ),
    pin(
        "licenses/LICENSE",
        1_083,
        "86a53633b56f6b029d3cb42158bcc7aac0cdff898aceb13e83b93e368bbc4ac6",
    ),
    pin(
        "licenses/ggml/LICENSE",
        1_078,
        "94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d",
    ),
    pin(
        "licenses/src/third_party/miniz/LICENSE",
        1_162,
        "6f20fa7672b00e2e975c291df737cf227addf3ad32e36fef3fe0f416e4664d3d",
    ),
    pin(
        "licenses/src/third_party/silero_vad/LICENSE",
        1_075,
        "2e63e9a38b6e8fc0c7bc37ce174caca1862870856c6daf5697cfb785e925520b",
    ),
];

const fn tar_gz(name: &'static str, bytes: u64, sha256: &'static str) -> Archive {
    Archive {
        file: pin(name, bytes, sha256),
        member: below_top,
    }
}

/// This arch's release archive and the files installed from it.
fn engine_build() -> Result<(Archive, &'static [PinnedFile]), String> {
    match std::env::consts::ARCH {
        "x86_64" => Ok((
            tar_gz(
                "transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz",
                22_614_272,
                "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d",
            ),
            ENGINE_X86_64,
        )),
        "aarch64" => Ok((
            tar_gz(
                "transcribe-native-0.6.0-linux-aarch64-cpu-vulkan.tar.gz",
                18_271_700,
                "22f68478b923c78cb3a9bd2e7a014dc3f978397db81cffc379d47c53299184f4",
            ),
            ENGINE_ARM64,
        )),
        other => Err(format!("the speech engine has no build for {other}")),
    }
}

pub fn engine_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join(ENGINE_PACK_ID)
}

fn engine_asset(data_dir: &Path) -> Result<Asset, String> {
    let (archive, files) = engine_build()?;
    Ok(Asset {
        id: ENGINE_PACK_ID,
        data_dir: data_dir.to_path_buf(),
        dir: engine_dir(data_dir),
        url: format!("{ENGINE_RELEASE}/{}", archive.file.name),
        archive: Some(archive),
        files,
        executable: true,
        legacy: false,
    })
}

pub fn engine_installed(data_dir: &Path) -> bool {
    engine_asset(data_dir).is_ok_and(|a| a.installed())
}

pub fn delete_engine(data_dir: &Path) -> std::io::Result<()> {
    engine_asset(data_dir).map_or(Ok(()), |a| a.delete())
}

/// Download the engine on a worker thread. No-op if running; fails
/// visibly when this arch has no build.
pub fn start_engine_download(data_dir: PathBuf) {
    let total = engine_build().ok().map(|(archive, _)| archive.file.bytes);
    start_job(
        ENGINE_PACK_ID,
        total,
        Box::new(move |cancel, cb| engine_asset(&data_dir)?.install(READ_TIMEOUT, cancel, cb)),
    );
}

/// What earlier versions downloaded and nothing uses any more: their
/// server programs, the Python environment and the models in the old
/// formats. All of it was fetched by the app and none of it is user data.
pub fn old_engine_files(data_dir: &Path) -> Vec<PathBuf> {
    let bin = data_dir.join("bin");
    let models = models_dir(data_dir);
    // Installs, and what an interrupted one left beside them.
    let mut old: Vec<PathBuf> = std::fs::read_dir(bin)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            ["whisper-", "sherpa-", "qwen-"]
                .iter()
                .any(|engine| name.contains(engine))
        })
        .map(|entry| entry.path())
        .chain([models.join("bark"), data_dir.join("hotwords")])
        .collect();
    // An old and a new install of the same model share a directory, and
    // installing the new one replaces it.
    for model in PARAKEET_MODELS.iter().chain(QWEN_MODELS) {
        let dir = model_dir(data_dir, model);
        if dir.join("tokens.txt").exists() || dir.join("merges.txt").exists() {
            old.push(dir);
        }
    }
    old.retain(|path| path.exists());
    old
}

/// Bytes used by [`old_engine_files`]. Walks directories: not for the
/// GTK thread.
pub fn old_engine_bytes(data_dir: &Path) -> u64 {
    fn size(path: &Path) -> u64 {
        let Ok(meta) = path.symlink_metadata() else {
            return 0;
        };
        if !meta.is_dir() {
            return meta.len();
        }
        std::fs::read_dir(path)
            .map(|dir| dir.flatten().map(|entry| size(&entry.path())).sum())
            .unwrap_or(0)
    }
    old_engine_files(data_dir)
        .iter()
        .map(|path| size(path))
        .sum()
}

pub fn delete_old_engine_files(data_dir: &Path) -> std::io::Result<()> {
    let _cache = try_lock_download_cache(data_dir)?;
    for path in old_engine_files(data_dir) {
        if path.is_dir() {
            remove_dir_if_present(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- needle engine

// Whistle's `needle` binary: one file per arch, no archive. The first
// pin is the download from the last needle3 commit shipping the CLI.
// The second accepts the previous build on disk. Both hashes are LFS oids.

pub const NEEDLE_ENGINE_ID: &str = "needle-engine";

const NEEDLE_REVISION: &str = "d6c7d6a2e9655505e0f8e23339356dd1705900eb";

const NEEDLE_X86_64: &[PinnedFile] = &[
    pin(
        "needle",
        1_550_176,
        "77cd35ee75c53df8532b397e11ed7cf94a45d89a9f14f50881fd9c68ba54a2d0",
    ),
    pin(
        "needle",
        1_541_680,
        "f38dc4b0345d66b4e385734ad0f12af43ac6e2cfa1752d0795af5c137200c8e4",
    ),
];
const NEEDLE_ARM64: &[PinnedFile] = &[
    pin(
        "needle",
        1_439_720,
        "a7dd07f740763507edbca760dc7e7065b6da6b6bd6c3a05288ca974f14ce0fcb",
    ),
    pin(
        "needle",
        1_431_816,
        "6fc25a97def475e1c7d1933a4a219d4e37076be77974e76dd331d9e0cd97f3cb",
    ),
];

/// Release folder and pin of this arch's build.
fn needle_build() -> Result<(&'static str, &'static [PinnedFile]), String> {
    match std::env::consts::ARCH {
        "x86_64" => Ok(("linux-x86_64", NEEDLE_X86_64)),
        "aarch64" => Ok(("linux-arm64", NEEDLE_ARM64)),
        other => Err(format!("needle engine has no build for {other}")),
    }
}

pub fn needle_bin_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join("needle")
}

fn needle_asset(data_dir: &Path) -> Result<Asset, String> {
    let (folder, files) = needle_build()?;
    Ok(Asset {
        id: NEEDLE_ENGINE_ID,
        data_dir: data_dir.to_path_buf(),
        dir: needle_bin_dir(data_dir),
        url: format!(
            "https://huggingface.co/Cactus-Compute/needle3/resolve/{NEEDLE_REVISION}/{folder}"
        ),
        archive: None,
        files,
        executable: true,
        legacy: true,
    })
}

/// Installed = the verified engine binary (see `is_installed`).
pub fn needle_installed(data_dir: &Path) -> bool {
    needle_asset(data_dir).is_ok_and(|a| a.installed())
}

/// Download + verify + install the needle engine binary. Blocking;
/// run on a worker thread.
pub fn download_needle_pack(
    data_dir: &Path,
    cancel: &AtomicBool,
    on_event: &DownloadCallback,
) -> Result<(), String> {
    needle_asset(data_dir)?.install(READ_TIMEOUT, cancel, on_event)
}

pub fn delete_needle_pack(data_dir: &Path) -> std::io::Result<()> {
    needle_asset(data_dir).map_or(Ok(()), |a| a.delete())
}

/// Start a needle engine download on a worker thread. No-op if
/// running; fails visibly when this arch has no build.
pub fn start_needle_download(data_dir: PathBuf) {
    let total = needle_build().ok().map(|(_, f)| f[0].bytes);
    start_job(
        NEEDLE_ENGINE_ID,
        total,
        Box::new(move |cancel, cb| download_needle_pack(&data_dir, cancel, cb)),
    );
}
