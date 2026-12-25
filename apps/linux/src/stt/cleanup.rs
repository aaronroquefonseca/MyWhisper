//! The text cleanup engine's downloads: llama.cpp's server library and
//! the models it runs. [`crate::cleaner`] loads them.

use super::*;

pub const CLEANUP_PACK_ID: &str = "cleanup-engine";

const RELEASE: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b13708";

/// Models that correct a transcript, small enough to share a computer with
/// a speech model.
pub const CLEANUP_MODELS: &[ModelEntry] = &[
    ModelEntry {
        id: "gemma-4-e2b",
        kind: ModelKind::Cleanup,
        name: "Gemma 4 E2B",
        description: "Fast, for most computers",
        size_label: "2.6GB",
        size_mb: 2620,
        download_url: "https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d",
        files: &[
            pin(
                "gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf",
                2_620_370_976,
                "e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889",
            ),
            pin(
                "README.md",
                30_915,
                "f4ed9e307d8f4f8b265691267df85cf4863b61d985dd8e2b59b94751b933ad47",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: true,
    },
    ModelEntry {
        id: "gemma-4-e4b",
        kind: ModelKind::Cleanup,
        name: "Gemma 4 E4B",
        description: "More careful, needs about 3 GB of graphics memory",
        size_label: "4.2GB",
        size_mb: 4216,
        download_url: "https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265",
        files: &[
            pin(
                "gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf",
                4_215_695_776,
                "df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3",
            ),
            pin(
                "README.md",
                30_916,
                "38fc635d171a7135ca87c9c647cdabeade831cedc38e44e48981231bbb5cf41b",
            ),
        ],
        archive: None,
        streaming: false,
        recommended: false,
    },
];

pub fn find_cleanup_model(id: &str) -> Option<&'static ModelEntry> {
    CLEANUP_MODELS.iter().find(|m| m.id == id)
}

const CLEANUP_X86_64: &[PinnedFile] = &[
    pin(
        "LICENSE",
        1_078,
        "94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d",
    ),
    pin(
        "libggml-base.so.1",
        969_736,
        "a93f3e50d1199ed8f0e236cf4b909e01503fc84c7e8f3772d4cd64b6990a16ba",
    ),
    pin(
        "libggml-cpu-alderlake.so",
        1_511_256,
        "5e83865747933b942cd13cb049b3f92739ca065d9700d4136501ae909ade4521",
    ),
    pin(
        "libggml-cpu-cannonlake.so",
        1_682_400,
        "0feae37217eedbb30902732fcf39db400b99d3a985d0bd2cb85e1ebf82196613",
    ),
    pin(
        "libggml-cpu-cascadelake.so",
        1_698_488,
        "1dcd2dc125580b26c3dbefa7b50aebade64b51b73329735d53ce150b211f65bb",
    ),
    pin(
        "libggml-cpu-cooperlake.so",
        1_698_560,
        "b4eacd68d5cf135a2a784a239a349f9b9de2bc3c6d4a6c7191ca66e0d0d8f172",
    ),
    pin(
        "libggml-cpu-haswell.so",
        1_519_240,
        "c4d03a1f7fc5223afeca669b86320504923b66f3772925a1566ef55397bfd88a",
    ),
    pin(
        "libggml-cpu-icelake.so",
        1_698_488,
        "02416eb901da2d430a435796b23d59ec43e237bde3390376892777f6a6df643b",
    ),
    pin(
        "libggml-cpu-ivybridge.so",
        1_454_896,
        "8d138e106819bc387fe129ab637a739a85fbe35fbaab29539c805b7264ab879c",
    ),
    pin(
        "libggml-cpu-piledriver.so",
        1_450_800,
        "d50d3a5004a693f265ea293e8bd3bfad0340d3bbbb4d60ce638d9296ae0cc09b",
    ),
    pin(
        "libggml-cpu-sandybridge.so",
        1_428_272,
        "4506805ef34a1613b3e10d03d1054d57487f43d22e6c024a2cc82bf7de24ded9",
    ),
    pin(
        "libggml-cpu-sapphirerapids.so",
        1_960_800,
        "f5963389df00a85cdcb4b535b0dc86ca558fd9b8e8e6a3ba9b5f190d98af5c33",
    ),
    pin(
        "libggml-cpu-skylakex.so",
        1_682_400,
        "befcc2e81f70fdd2b36b3e51cc5348e02c58280b1eb4c2ee0350b7481379abf7",
    ),
    pin(
        "libggml-cpu-sse42.so",
        1_040_008,
        "ca793b9f549d4f29b94e9c68cb62131a09e1080e07f5c4f3cdd32d8b4071019b",
    ),
    pin(
        "libggml-cpu-x64.so",
        1_031_896,
        "277858608e8805d2eb5296f1684c82b1cab775e31e6971f2ffb5e542e3eb02f5",
    ),
    pin(
        "libggml-cpu-zen4.so",
        1_698_560,
        "6a0a0c6aa0998fd2e3bf2420b88c4753596bf2ff049205e46297e97038a7e2eb",
    ),
    pin(
        "libggml-vulkan.so",
        14_497_056,
        "261b473461c871426dae2cc986be9b719f7af3e64758173861474ee1a6c757b8",
    ),
    pin(
        "libggml.so.1",
        51_040,
        "3ea7cba36f5470e63480fd1ee5c41bb6694bda73606eda50ca5a223110076223",
    ),
    pin(
        "libllama-common.so.1",
        7_595_192,
        "f0a7d83818b50442e60700aa34a6dcc7fb71ad719dddb8cfb5265172372d3b1f",
    ),
    pin(
        "libllama-server-impl.so",
        8_859_616,
        "0a4abd109a18d77e2d8cb56ca7c813a34338e8667358bd77a578bdf3195504fc",
    ),
    pin(
        "libllama.so.1",
        6_404_080,
        "915d9188f4573d32e6ffc79de722e14e452fdbbf2f6c5874fd697220f76b38d3",
    ),
    pin(
        "libmtmd.so.1",
        3_663_736,
        "1b022528b84e398f208a6ac8363721b37142964c9ddf552d84569a281411e912",
    ),
];
const CLEANUP_ARM64: &[PinnedFile] = &[
    pin(
        "LICENSE",
        1_078,
        "94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d",
    ),
    pin(
        "libggml-base.so.1",
        873_544,
        "9a7a7b8959c4358c8a982317429930468f882560dc6715ffad2cde5b432c74bf",
    ),
    pin(
        "libggml-cpu-armv8.0_1.so",
        1_070_912,
        "86a683e9102d808a35e2ea67dd5b950a239dfbaa591c1c101853e88221b78dad",
    ),
    pin(
        "libggml-cpu-armv8.2_1.so",
        1_137_872,
        "3dcf6b1174a86481256370339134ef34cb132eb62dae26d8fd2149031fc4ff3c",
    ),
    pin(
        "libggml-cpu-armv8.2_2.so",
        1_137_896,
        "7199c0c1c15a5a613c7d7887c72a8d452ae99d1fdc4d7a9f26e9c5dab5cf5e82",
    ),
    pin(
        "libggml-cpu-armv8.2_3.so",
        1_072_848,
        "2c5939e95f971ee5a8ffc24af0fe8a7ec15b85f9071f782322485ba2f426561b",
    ),
    pin(
        "libggml-cpu-armv8.6_1.so",
        1_138_760,
        "261acde5845ee5d08a42dd1a2d217035791ef2b08cc2ed0d7194813ef9fb1241",
    ),
    pin(
        "libggml-cpu-armv8.6_2.so",
        1_138_760,
        "3d5828b836dc1fdaf8e9bc7a30b7db903f97b88d6475da753a57c8309e8770cc",
    ),
    pin(
        "libggml-cpu-armv9.2_1.so",
        1_138_776,
        "91b32bf57fc8a9b172f74f920f14c8af1b087980de8d6f604cfc8d231abe0182",
    ),
    pin(
        "libggml-cpu-armv9.2_2.so",
        1_138_776,
        "d494032d048733ddd1c2b87cfa9ad2ab58f05fe0e8bf2d67941636a85d1bb394",
    ),
    pin(
        "libggml-vulkan.so",
        14_098_936,
        "b7650f6b90f2be336c9a3bbdb102f22d5aae41f5c56e4605dd4c1d172b662317",
    ),
    pin(
        "libggml.so.1",
        77_528,
        "b0df5861b34bbf4ee3abf3c7034b3c3bbc92f4fb8edfd8d79e244549bb060b27",
    ),
    pin(
        "libllama-common.so.1",
        6_778_440,
        "611a3e13811d7e6a5ca86bedbe0d8a8d498deb30bc3876d66e6a54e2f707c429",
    ),
    pin(
        "libllama-server-impl.so",
        7_952_320,
        "35905949a3feac428ffa6668b2afe0e82bf83d3dda4b60bad91e0311aa90316e",
    ),
    pin(
        "libllama.so.1",
        6_077_184,
        "6001dd5a7a1ecd814ac479470b74e49603eef2d1f5e0c764eabc4f749f122470",
    ),
    pin(
        "libmtmd.so.1",
        3_370_256,
        "d00d46559c1dc86cdfca24885e000c27e01be30db6be83b978b0cdbe66013b3a",
    ),
];

/// The archive has `libllama.so.1.2.0` and links to it. The libraries look
/// for each other as `libllama.so.1`, so they are installed by that name.
fn installed_name(path: &str) -> Option<&str> {
    let name = below_top(path)?;
    let Some((stem, version)) = name.split_once(".so.") else {
        return Some(name);
    };
    let major = version.split('.').next()?;
    name.get(..stem.len() + ".so.".len() + major.len())
}

/// This arch's release archive and the files installed from it.
fn build() -> Result<(Archive, &'static [PinnedFile]), String> {
    let (file, files) = match std::env::consts::ARCH {
        "x86_64" => (
            pin(
                "llama-b13708-bin-ubuntu-vulkan-x64.tar.gz",
                29_524_701,
                "1daf217746266b015a78422c55085fa010030209ec444f237a40af1cd025a2f4",
            ),
            CLEANUP_X86_64,
        ),
        "aarch64" => (
            pin(
                "llama-b13708-bin-ubuntu-vulkan-arm64.tar.gz",
                24_955_981,
                "a650c6733392b540c868074f36ae2738f4f7e2b7e62049101740f76b113bd538",
            ),
            CLEANUP_ARM64,
        ),
        other => return Err(format!("the text cleanup engine has no build for {other}")),
    };
    let member = installed_name;
    Ok((Archive { file, member }, files))
}

pub fn cleanup_engine_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join(CLEANUP_PACK_ID)
}

pub(super) fn cleanup_engine_asset(data_dir: &Path) -> Result<Asset, String> {
    let (archive, files) = build()?;
    Ok(Asset {
        id: CLEANUP_PACK_ID,
        data_dir: data_dir.to_path_buf(),
        dir: cleanup_engine_dir(data_dir),
        url: format!("{RELEASE}/{}", archive.file.name),
        archive: Some(archive),
        files,
        executable: true,
        legacy: false,
    })
}

pub fn cleanup_engine_installed(data_dir: &Path) -> bool {
    cleanup_engine_asset(data_dir).is_ok_and(|a| a.installed())
}

pub fn delete_cleanup_engine(data_dir: &Path) -> std::io::Result<()> {
    cleanup_engine_asset(data_dir).map_or(Ok(()), |a| a.delete())
}

/// Download the engine on a worker thread. No-op if running; fails
/// visibly when this arch has no build.
pub fn start_cleanup_engine_download(data_dir: PathBuf) {
    let total = build().ok().map(|(archive, _)| archive.file.bytes);
    start_job(
        CLEANUP_PACK_ID,
        total,
        Box::new(move |cancel, cb| {
            cleanup_engine_asset(&data_dir)?.install(READ_TIMEOUT, cancel, cb)
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_are_installed_by_the_name_they_look_for() {
        for (member, name) in [
            ("llama-b1/libllama.so.1.2.0", "libllama.so.1"),
            (
                "llama-b1/libllama-server-impl.so",
                "libllama-server-impl.so",
            ),
            ("llama-b1/LICENSE", "LICENSE"),
        ] {
            assert_eq!(installed_name(member), Some(name));
        }
        for files in [CLEANUP_X86_64, CLEANUP_ARM64] {
            for name in [
                "libllama-server-impl.so",
                "libllama-common.so.1",
                "libllama.so.1",
                "libmtmd.so.1",
                "libggml.so.1",
                "libggml-base.so.1",
                "libggml-vulkan.so",
                "LICENSE",
            ] {
                assert_eq!(files.iter().filter(|f| f.name == name).count(), 1, "{name}");
            }
        }
    }
}
