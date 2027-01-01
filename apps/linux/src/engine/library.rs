//! transcribe.cpp (`libtranscribe.so`), loaded at runtime from the
//! downloaded engine pack. Only the worker process opens it.
//!
//! Struct layouts follow `include/transcribe.h` of the pinned release
//! ([`crate::stt::ENGINE_PACK`]) and are checked against the library's
//! own sizes before any call uses them.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::worker::{Model, Session, Text};

type Status = c_int;
const OK: Status = 0;
/// Shorter than the model can take: nothing was said.
const TOO_SHORT: Status = 21;
/// The decoder stopped early; what it wrote so far is still readable.
const TRUNCATED: Status = 18;
const REPEATED: Status = 19;
const OUT_OF_MEMORY: Status = 7;
const DEVICE_FAILED: Status = 8;

const LOG_ERROR: c_int = 3;
const STREAM_SLOT: c_int = 1;

#[repr(C)]
struct RunParams {
    struct_size: u64,
    task: c_int,
    timestamps: c_int,
    pnc: c_int,
    itn: c_int,
    diarize: c_int,
    language: *const c_char,
    target_language: *const c_char,
    keep_special_tags: bool,
    family: *const c_void,
    spec_k_drafts: i32,
    vocabulary: *const *const c_char,
    n_vocabulary: i32,
    prompt: *const c_char,
    prefix: *const c_char,
    transcript_style: c_int,
}

#[repr(C)]
struct Capabilities {
    struct_size: u64,
    native_sample_rate: i32,
    n_languages: c_int,
    languages: *const *const c_char,
    max_timestamp_kind: c_int,
    supports_language_detect: bool,
    supports_translate: bool,
    supports_streaming: bool,
    supports_spec_decode: bool,
    max_audio_ms: i64,
    n_translate_target_languages: c_int,
    translate_target_languages: *const *const c_char,
}

#[repr(C)]
struct StreamParams {
    struct_size: u64,
    family: *const c_void,
    commit_policy: c_int,
    stable_prefix_agreement_n: u32,
}

#[repr(C)]
struct Extension {
    size: u64,
    kind: u32,
}

/// `transcribe_parakeet_buffered_stream_ext`: how much sound Parakeet
/// Unified takes at once, and how much it hears ahead.
#[repr(C)]
struct Buffered {
    ext: Extension,
    left_ms: i32,
    chunk_ms: i32,
    right_ms: i32,
}

/// Its text comes 1.1 s after the words instead of 2.1 s, and the published
/// error rates are the same (1.40 and 1.44 %).
static BUFFERED: Buffered = Buffered {
    ext: Extension {
        size: size_of::<Buffered>() as u64,
        kind: 0x5342_4B50,
    },
    left_ms: -1,
    chunk_ms: 560,
    right_ms: 560,
};

#[repr(C)]
struct StreamText {
    struct_size: u64,
    full_text: *const c_char,
    full_text_bytes: u64,
    committed_text: *const c_char,
    committed_text_bytes: u64,
    tentative_text: *const c_char,
    tentative_text_bytes: u64,
    raw_tentative_start_bytes: u64,
}

/// `transcribe_abi_struct` ids of the structs above.
const LAYOUTS: [(c_int, usize, &str); 5] = [
    (2, size_of::<RunParams>(), "run params"),
    (3, size_of::<StreamParams>(), "stream params"),
    (4, size_of::<Capabilities>(), "capabilities"),
    (10, size_of::<StreamText>(), "stream text"),
    (12, size_of::<Extension>(), "extension"),
];

type LogCallback = extern "C" fn(c_int, *const c_char, *mut c_void);

macro_rules! api {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl Api {
            /// # Safety
            /// `handle` must be a loaded transcribe.cpp library.
            unsafe fn resolve(handle: *mut c_void) -> Result<Self, String> {
                Ok(Self { $($name: {
                    let symbol = concat!("transcribe_", stringify!($name), "\0");
                    // SAFETY: a NUL-terminated name and a live handle.
                    let address = unsafe { libc::dlsym(handle, symbol.as_ptr().cast()) };
                    if address.is_null() {
                        return Err(format!("the speech engine lacks {}", stringify!($name)));
                    }
                    // SAFETY: the declared signature is the one in transcribe.h.
                    unsafe { std::mem::transmute::<
                        *mut c_void,
                        unsafe extern "C" fn($($arg),*) $(-> $ret)?,
                    >(address) }
                },)* })
            }
        }
    };
}

api! {
    abi_struct_size: fn(c_int) -> usize;
    log_set: fn(LogCallback, *mut c_void);
    status_string: fn(Status) -> *const c_char;
    init_backends: fn(*const c_char) -> Status;
    model_load_file: fn(*const c_char, *const c_void, *mut *mut c_void) -> Status;
    model_backend: fn(*const c_void) -> *const c_char;
    model_get_capabilities: fn(*const c_void, *mut Capabilities) -> Status;
    capabilities_init: fn(*mut Capabilities);
    session_init: fn(*mut c_void, *const c_void, *mut *mut c_void) -> Status;
    session_free: fn(*mut c_void);
    set_abort_callback: fn(*mut c_void, extern "C" fn(*mut c_void) -> bool, *mut c_void);
    run_params_init: fn(*mut RunParams);
    run: fn(*mut c_void, *const f32, c_int, *const RunParams) -> Status;
    full_text: fn(*const c_void) -> *const c_char;
    model_accepts_ext_kind: fn(*const c_void, c_int, u32) -> bool;
    stream_params_init: fn(*mut StreamParams);
    stream_begin: fn(*mut c_void, *const RunParams, *const StreamParams) -> Status;
    stream_feed: fn(*mut c_void, *const f32, c_int, *mut c_void) -> Status;
    stream_finalize: fn(*mut c_void, *mut c_void) -> Status;
    stream_text_init: fn(*mut StreamText);
    stream_get_text: fn(*const c_void, *mut StreamText) -> Status;
}

/// Only errors reach the service log: warnings can quote dictionary words.
extern "C" fn log(level: c_int, message: *const c_char, _: *mut c_void) {
    if level == LOG_ERROR && !message.is_null() {
        // SAFETY: the library passes a NUL-terminated string.
        let message = unsafe { CStr::from_ptr(message) }.to_string_lossy();
        eprintln!("[engine] {}", message.trim_end());
    }
}

fn c_path(path: &Path) -> Result<CString, String> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| "path contains NUL".to_string())
}

/// # Safety
/// `text` is null or a NUL-terminated string that outlives the call.
unsafe fn owned(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: checked above, promised by the caller.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .trim()
        .to_string()
}

/// One loaded model. Model and library live as long as the process: the
/// worker serves a single model and exits to release it.
pub(super) struct Library {
    api: Api,
    model: *mut c_void,
    languages: Vec<String>,
}

// SAFETY: the library allows using a model from any thread, and one
// computation at a time, which `worker::TURNS` takes care of.
unsafe impl Send for Library {}
// SAFETY: as above.
unsafe impl Sync for Library {}

struct LibrarySession {
    library: &'static Library,
    session: *mut c_void,
}

// SAFETY: a session may move between threads that do not use it at once.
unsafe impl Send for LibrarySession {}

impl Drop for LibrarySession {
    fn drop(&mut self) {
        // SAFETY: made by `session`, and nothing points into it any more.
        unsafe { (self.library.api.session_free)(self.session) };
    }
}

/// The library calls this between windows and between the words it writes.
/// It asks whether to give up; here others get their turn meanwhile.
extern "C" fn pause(_: *mut c_void) -> bool {
    super::worker::TURNS.pass();
    false
}

impl Model for &'static Library {
    fn session(&self) -> Result<Box<dyn Session>, String> {
        let mut session = std::ptr::null_mut();
        // SAFETY: a live model; the callback needs no data.
        unsafe {
            check(
                &self.api,
                "prepare the model",
                (self.api.session_init)(self.model, std::ptr::null(), &mut session),
            )?;
            (self.api.set_abort_callback)(session, pause, std::ptr::null_mut());
        }
        Ok(Box::new(LibrarySession {
            library: self,
            session,
        }))
    }
}

impl Library {
    /// Open the pack in `dir` and load `model`. Returns the name of the
    /// device it runs on.
    pub(super) fn load(dir: &Path, model: &Path) -> Result<(&'static Self, String), String> {
        let library = c_path(&dir.join("libtranscribe.so"))?;
        // SAFETY: a NUL-terminated path; the pack is a verified download
        // and finds its own libraries next to itself.
        let handle = unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            // SAFETY: `dlerror` describes the failure above.
            let reason = unsafe { owned(libc::dlerror()) };
            return Err(format!("the speech engine did not load: {reason}"));
        }
        // SAFETY: `handle` is that library; every pointer passed below is
        // valid for its call and every struct is filled by its own init.
        unsafe {
            let api = Api::resolve(handle)?;
            for (id, size, name) in LAYOUTS {
                if (api.abi_struct_size)(id) != size {
                    return Err(format!("this speech engine is not supported ({name})"));
                }
            }
            (api.log_set)(log, std::ptr::null_mut());
            let check = |what: &str, status| check(&api, what, status);
            check("find a device", (api.init_backends)(c_path(dir)?.as_ptr()))?;
            let mut loaded = std::ptr::null_mut();
            check(
                "load the model",
                (api.model_load_file)(c_path(model)?.as_ptr(), std::ptr::null(), &mut loaded),
            )?;
            let mut caps = std::mem::zeroed::<Capabilities>();
            (api.capabilities_init)(&mut caps);
            check(
                "read the model",
                (api.model_get_capabilities)(loaded, &mut caps),
            )?;
            let languages = (0..caps.n_languages.max(0) as usize)
                .map(|i| owned(*caps.languages.add(i)))
                .collect();
            let device = owned((api.model_backend)(loaded));
            let library = Self {
                api,
                model: loaded,
                languages,
            };
            Ok((Box::leak(Box::new(library)), device))
        }
    }

    /// Call `f` with run params for this language and these words.
    fn with_params<R>(
        &self,
        language: &str,
        words: &[String],
        f: impl FnOnce(&RunParams) -> R,
    ) -> R {
        // Unknown to this model (or "auto"): let it detect.
        let language = self
            .languages
            .iter()
            .any(|known| known == language)
            .then(|| CString::new(language).ok())
            .flatten();
        let words: Vec<CString> = words
            .iter()
            .filter_map(|word| CString::new(word.trim()).ok())
            .collect();
        let pointers: Vec<*const c_char> = words.iter().map(|word| word.as_ptr()).collect();
        // SAFETY: plain data, filled by the library's own init.
        let mut params = unsafe { std::mem::zeroed::<RunParams>() };
        // SAFETY: a valid, correctly sized struct (see `LAYOUTS`).
        unsafe { (self.api.run_params_init)(&mut params) };
        if let Some(language) = &language {
            params.language = language.as_ptr();
        }
        if !pointers.is_empty() {
            params.vocabulary = pointers.as_ptr();
            params.n_vocabulary = pointers.len() as i32;
        }
        f(&params)
    }
}

fn check(api: &Api, what: &str, status: Status) -> Result<(), String> {
    if status == OK {
        return Ok(());
    }
    // SAFETY: returns a static string for any value.
    let reason = unsafe { owned((api.status_string)(status)) };
    Err(format!("could not {what}: {reason}"))
}

/// A graphics card that fails mid-work (driver reset, memory taken by a
/// game) does not come back within this process. Ending it makes the
/// service start a new one.
fn check_device(api: &Api, status: Status) {
    if let Err(e) = check(api, "go on", status)
        && matches!(status, OUT_OF_MEMORY | DEVICE_FAILED)
    {
        eprintln!("[engine] {e}");
        // SAFETY: skips destructors, which must not touch a lost device.
        unsafe { libc::_exit(1) }
    }
}

fn samples(audio: &[f32]) -> Result<c_int, String> {
    c_int::try_from(audio.len()).map_err(|_| "recording too long".to_string())
}

impl LibrarySession {
    fn stream_text(&self) -> String {
        // SAFETY: a live session and a struct filled by its own init.
        unsafe {
            let mut text = std::mem::zeroed::<StreamText>();
            (self.library.api.stream_text_init)(&mut text);
            if (self.library.api.stream_get_text)(self.session, &mut text) != OK {
                return String::new();
            }
            owned(text.full_text)
        }
    }
}

impl Session for LibrarySession {
    fn run(&mut self, audio: &[f32], language: &str, words: &[String]) -> Result<Text, String> {
        let api = &self.library.api;
        let len = samples(audio)?;
        let status = self.library.with_params(language, words, |params| {
            // SAFETY: a live session, `len` valid samples, live params.
            unsafe { (api.run)(self.session, audio.as_ptr(), len, params) }
        });
        check_device(api, status);
        let cut = matches!(status, TRUNCATED | REPEATED);
        if status == TOO_SHORT {
            return Ok(Text::default());
        }
        if !cut {
            check(api, "transcribe", status)?;
        }
        // SAFETY: the session holds the result of the run above.
        let text = unsafe { owned((api.full_text)(self.session)) };
        Ok(Text { text, cut })
    }

    fn begin(&mut self, language: &str) -> Result<(), String> {
        let api = &self.library.api;
        let status = self.library.with_params(language, &[], |params| {
            // SAFETY: a live model and session, and a struct filled by its own
            // init. The library copies what it needs of the params.
            unsafe {
                let mut stream = std::mem::zeroed::<StreamParams>();
                (api.stream_params_init)(&mut stream);
                let model = self.library.model;
                if (api.model_accepts_ext_kind)(model, STREAM_SLOT, BUFFERED.ext.kind) {
                    stream.family = (&raw const BUFFERED).cast();
                }
                (api.stream_begin)(self.session, params, &stream)
            }
        });
        check_device(api, status);
        check(api, "start the stream", status)
    }

    fn feed(&mut self, audio: &[f32]) -> Result<String, String> {
        let api = &self.library.api;
        if !audio.is_empty() {
            let len = samples(audio)?;
            // SAFETY: a live stream and `len` valid samples; the update
            // struct is optional.
            let status = unsafe {
                (api.stream_feed)(self.session, audio.as_ptr(), len, std::ptr::null_mut())
            };
            check_device(api, status);
            check(api, "transcribe the stream", status)?;
        }
        Ok(self.stream_text())
    }

    fn finish(&mut self) -> Result<String, String> {
        let api = &self.library.api;
        // SAFETY: a live stream; the update struct is optional.
        let status = unsafe { (api.stream_finalize)(self.session, std::ptr::null_mut()) };
        check_device(api, status);
        check(api, "finish the stream", status).map(|()| self.stream_text())
    }
}
