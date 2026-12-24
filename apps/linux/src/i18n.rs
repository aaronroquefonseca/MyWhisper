//! Interface strings: English + Spanish, keyed by tag.
//!
//! Every user-visible string in the desktop app lives here with both
//! languages. Call `tr("tag")` (static) or `trf("tag", &[("name",
//! value)])` for `{placeholders}`. Language is process-global:
//! `System` follows `$LANG` (Spanish when it starts with `es`,
//! English otherwise), `En`/`Es` pin it.

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiLang {
    System,
    En,
    Es,
}

impl UiLang {
    pub fn parse(s: &str) -> Self {
        match s {
            "en" => UiLang::En,
            "es" => UiLang::Es,
            _ => UiLang::System,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            UiLang::System => "system",
            UiLang::En => "en",
            UiLang::Es => "es",
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(lang: UiLang) {
    LANG.store(
        match lang {
            UiLang::System => 0,
            UiLang::En => 1,
            UiLang::Es => 2,
        },
        Ordering::SeqCst,
    );
}

pub fn lang() -> UiLang {
    match LANG.load(Ordering::SeqCst) {
        1 => UiLang::En,
        2 => UiLang::Es,
        _ => UiLang::System,
    }
}

fn system_is_spanish() -> bool {
    std::env::var("LANGUAGE")
        .or_else(|_| std::env::var("LANG"))
        .map(|v| {
            v.split(':')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .starts_with("es")
        })
        .unwrap_or(false)
}

pub(crate) fn spanish() -> bool {
    match lang() {
        UiLang::Es => true,
        UiLang::En => false,
        UiLang::System => system_is_spanish(),
    }
}

/// Look up a string tag. Unknown tags render as-is (leaked once):
/// a missing entry must be visible, never blank.
pub fn tr(tag: &str) -> &'static str {
    let Some((en, es)) = try_lookup(tag) else {
        eprintln!("[i18n] missing string tag: {tag}");
        return Box::leak(tag.to_string().into_boxed_str());
    };
    if spanish() { es } else { en }
}

/// Look up a string with `{placeholder}` substitution.
pub fn trf(tag: &str, args: &[(&str, &str)]) -> String {
    let mut out = tr(tag).to_string();
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

/// Translate registry presentation text while preserving engine IDs and backend data.
pub(crate) fn backend_text(text: &'static str) -> &'static str {
    let tag = match text {
        "Fastest, lower quality" => "backend.caption.0",
        "Good balance" => "backend.caption.1",
        "Better quality, slower" => "backend.caption.2",
        "High quality" => "backend.caption.3",
        "Best quality, slowest" => "backend.caption.4",
        "Fast with good quality" => "backend.caption.5",
        "16.9 MB STT, 7 languages, own CPU engine" => "backend.caption.6",
        "Fast multilingual ASR with auto language detection" => "backend.caption.7",
        "English-only, fast" => "backend.caption.8",
        "English streaming" => "backend.caption.9",
        "Multilingual streaming, 15 languages" => "backend.caption.10",
        "14 languages, no auto-detect (single-language server)" => "backend.caption.11",
        "Multilingual Parakeet fine-tune (CC-BY-SA-4.0)" => "backend.caption.12",
        "Portable whisper-server, works everywhere" => "backend.caption.13",
        "NVIDIA GPUs (Pascal 6.1+, needs proprietary driver)" => "backend.caption.14",
        "AMD/Intel/discrete GPUs via Vulkan" => "backend.caption.15",
        "Offline + online websocket servers, CUDA 13 (needs system CUDA libs)" => {
            "backend.caption.16"
        }
        "Offline + online websocket servers, onnxruntime included" => "backend.caption.17",
        "CPU server" => "backend.caption.18",
        "CUDA server" => "backend.caption.19",
        "Vulkan server" => "backend.caption.20",
        "Sherpa CUDA server" => "backend.caption.21",
        "Sherpa CPU server" => "backend.caption.22",
        "English dictation ASR, drops ums and uhs (CC-BY-4.0)" => "backend.caption.23",
        "English verbatim ASR, SOTA at its size (CC-BY-4.0)" => "backend.caption.24",
        "English verbatim ASR, larger sibling (CC-BY-4.0)" => "backend.caption.25",
        "LLM-based multilingual ASR, 30 languages + dialects" => "backend.caption.26",
        "Lightweight LLM-based ASR, 30 languages + dialects" => "backend.caption.27",
        "Qwen transformers runtime" => "backend.caption.28",
        "Qwen vLLM runtime" => "backend.caption.29",
        "CPU or NVIDIA GPU, offline decode (no live streaming); self-contained Python 3.12" => {
            "backend.caption.30"
        }
        "NVIDIA GPU only, offline + live streaming; self-contained Python 3.12" => {
            "backend.caption.31"
        }
        "Recommended for this machine: CUDA (NVIDIA detected)" => "backend.caption.32",
        "Recommended for this machine: Vulkan" => "backend.caption.33",
        "No GPU runtimes detected: CPU is the safe choice" => "backend.caption.34",
        _ => return text,
    };
    tr(tag)
}

// ---------------------------------------------------------------- rebuild

std::thread_local! {
    static REBUILD: RefCell<Option<Rc<dyn Fn()>>> = RefCell::new(None);
}

/// The app shell registers a window rebuild here; the language picker
/// calls `rebuild_ui()` after persisting, so the new language applies
/// immediately (modal state is not preserved across the rebuild).
pub fn set_rebuild_hook(hook: Rc<dyn Fn()>) {
    REBUILD.with(|r| *r.borrow_mut() = Some(hook));
}

pub fn rebuild_ui() {
    // Take (not clone-under-borrow): the hook rebuilds the window,
    // which registers a fresh hook — holding the borrow across the
    // call would panic on re-entrant borrow_mut.
    let hook = REBUILD.with(|r| r.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

// ---------------------------------------------------------------- table

fn try_lookup(tag: &str) -> Option<(&'static str, &'static str)> {
    Some(match tag {
        // Sidebar + app chrome
        "app.name" => ("MyWhisper", "MyWhisper"),
        "nav.home" => ("Dictation", "Dictado"),
        "nav.insights" => ("Activity", "Actividad"),
        "nav.dictionary" => ("Dictionary", "Diccionario"),
        "nav.providers" => ("Providers", "Proveedores"),
        "nav.devices" => ("Devices & sync", "Dispositivos y sincronización"),
        "nav.back" => ("Back", "Atrás"),
        "devices.subtitle" => (
            "Share words, snippets, and saved dictations between devices.",
            "Comparte palabras, fragmentos y dictados guardados entre dispositivos.",
        ),
        "providers.speech" => ("Speech recognition", "Reconocimiento de voz"),
        "providers.capture" => ("Capture", "Captura"),
        "settings.group.dictation" => ("Dictation", "Dictado"),
        "settings.group.data" => ("Data", "Datos"),
        "settings.group.app" => ("App", "Aplicación"),
        "settings.hotkeys.summary" => (
            "Change the keys and gestures that start and stop dictation.",
            "Cambia las teclas y los gestos que inician y detienen el dictado.",
        ),
        "nav.settings" => ("Settings", "Ajustes"),

        // Settings sections
        "settings.preferences" => ("General", "General"),
        "settings.preferences.sub" => (
            "Choose your appearance, microphone, and recording indicator.",
            "Elige la apariencia, el micrófono y el indicador de grabación.",
        ),
        "settings.hotkeys" => ("Shortcuts", "Atajos"),
        "settings.clipboard" => ("Text delivery", "Entrega de texto"),
        "settings.clipboard.sub" => (
            "Choose how finished dictations reach your apps and clipboard.",
            "Elige cómo llegan los dictados terminados a tus aplicaciones y al portapapeles.",
        ),
        "settings.hotkeys.sub" => (
            "Hold to talk: release to finish. Press to toggle: press again to finish. Smart: tap to toggle, or hold to talk.",
            "Mantener para hablar: suelta para terminar. Pulsar para alternar: pulsa de nuevo para terminar. Inteligente: toca para alternar o mantén para hablar.",
        ),
        "settings.stt" => ("Transcription", "Transcripción"),
        "settings.stt.sub" => (
            "Turn speech into text. Enabled engines are tried from top to bottom until one succeeds. Cloud engines send audio to the selected provider.",
            "Convierte voz en texto. Los motores activos se prueban en orden hasta que uno funciona. Los motores en la nube envían el audio al proveedor elegido.",
        ),
        "settings.lm" => ("Language models", "Modelos de lenguaje"),
        "settings.lm.sub" => (
            "Manage language models and their connections. Choose how they are used in each feature’s settings.",
            "Gestiona los modelos de lenguaje y sus conexiones. Elige cómo se usan en los ajustes de cada función.",
        ),
        "settings.cleanup" => ("Text cleanup", "Limpieza de texto"),
        "settings.cleanup.sub" => (
            "Polish dictations after transcription.",
            "Mejora los dictados después de transcribirlos.",
        ),
        "settings.privacy" => ("Privacy & storage", "Privacidad y almacenamiento"),
        "settings.privacy.sub" => (
            "Control what is saved on this device and how long it is kept.",
            "Controla qué se guarda en este dispositivo y durante cuánto tiempo.",
        ),
        "settings.system" => ("System", "Sistema"),
        "settings.system.sub" => (
            "Check for updates and manage downloaded models and app data.",
            "Busca actualizaciones y gestiona los modelos descargados y los datos de la aplicación.",
        ),
        // Groups
        "group.appearance" => ("Appearance", "Apariencia"),
        "group.sound" => ("Sound", "Sonido"),
        "group.clipboard" => ("Clipboard", "Portapapeles"),
        "group.floating" => ("Recording indicator", "Indicador de grabación"),
        "group.language" => ("Language", "Idioma"),
        "group.microphone" => ("Microphone", "Micrófono"),
        "group.dictation" => ("Dictation", "Dictado"),
        "group.engine" => ("Engine", "Motor"),
        "group.cloud" => (
            "Cloud provider · your API key",
            "Proveedor en la nube · tu clave API",
        ),
        "group.selfhosted" => ("Your own server", "Servidor propio"),
        "group.vad" => ("Voice activity", "Actividad de voz"),
        "group.provider" => ("Provider", "Proveedor"),
        "group.cloudfallback" => ("Cloud fallback (BYOK)", "Respaldo en la nube (BYOK)"),
        "group.cleanup" => ("Dictation cleanup", "Limpieza de dictados"),
        "group.audioret" => ("Audio retention", "Retención de audio"),
        "group.transcripts" => ("Transcripts", "Transcripciones"),
        "group.version" => ("Version", "Versión"),
        "group.modelcache" => ("Model cache", "Caché de modelos"),
        "group.danger" => ("Danger zone", "Zona de peligro"),
        // Rows
        "row.theme" => ("Theme", "Tema"),
        "row.dictsounds" => ("Dictation sounds", "Sonidos de dictado"),
        "row.pausemedia" => ("Pause media while dictating", "Pausar multimedia al dictar"),
        "row.autopaste" => (
            "Auto-paste transcription",
            "Pegar transcripción automáticamente",
        ),
        "row.keepclip" => (
            "Keep transcription in clipboard",
            "Mantener la transcripción en el portapapeles",
        ),
        "row.copybackend" => ("Clipboard tool", "Herramienta de portapapeles"),
        "row.hidehistory" => (
            "Hide transcription from clipboard history",
            "Ocultar la transcripción del historial del portapapeles",
        ),
        "row.pastebackend" => ("Paste tool", "Herramienta de pegado"),
        "row.hotkeysource" => ("Shortcut detection", "Detección de atajos"),
        "opt.hotkeyauto" => ("Automatic", "Automático"),
        "opt.hotkeyevdev" => ("Keyboard devices", "Dispositivos de teclado"),
        "opt.hotkeyportal" => ("Desktop portal", "Portal del escritorio"),
        "opt.hotkeyx11" => ("X11 (XInput2)", "X11 (XInput2)"),
        "opt.hotkeycommand" => ("Compositor keybinds only", "Solo atajos del compositor"),
        "note.hotkeyauto" => (
            "MyWhisper tries the desktop portal first, then X11, then reads the keyboard directly.",
            "MyWhisper prueba primero el portal del escritorio, después X11 y, por último, lee el teclado directamente.",
        ),
        "note.hotkeyportal" => (
            "KDE, GNOME 48 or later and Hyprland ask you to confirm the shortcut, and you can't use Esc to cancel dictation.",
            "En KDE, GNOME 48 o posterior y Hyprland tendrás que confirmar el atajo y no podrás cancelar el dictado con Esc.",
        ),
        "note.hotkeyx11" => (
            "Only works in X11 sessions and requires no extra permissions.",
            "Solo funciona en sesiones X11 y no requiere permisos adicionales.",
        ),
        "note.hotkeyevdev" => (
            "Works on any desktop, but you must belong to the “input” group, which lets any app you run read every keystroke.",
            "Funciona en cualquier escritorio, pero debes pertenecer al grupo «input», lo que permite a cualquier aplicación que ejecutes leer todas las teclas que pulses.",
        ),
        "note.hotkeycommand" => (
            "This disables the other methods, so set up a desktop shortcut that runs mywhisper --dictate toggle.",
            "Esta opción desactiva los demás métodos, así que configura un atajo en el escritorio que ejecute mywhisper --dictate toggle.",
        ),
        "group.advanced" => ("Advanced", "Avanzado"),
        "hotkeys.change" => (
            "Click to change this shortcut",
            "Haz clic para cambiar el atajo",
        ),
        "hotkeys.add" => ("Add shortcut", "Añadir atajo"),
        "hotkeys.type" => ("Enter shortcut manually", "Escribir el atajo a mano"),
        "row.pastecombo" => ("Paste shortcut", "Atajo de pegado"),
        "row.startpos" => ("Start position", "Posición inicial"),
        "row.uilang" => ("Interface language", "Idioma de la interfaz"),
        "row.sttlang" => ("Transcription language", "Idioma de transcripción"),
        "row.micinput" => ("Input", "Entrada"),
        "row.deviceid" => ("Device id", "ID de dispositivo"),
        "row.micwarm" => ("Keep microphone ready", "Mantener el micrófono preparado"),
        "row.micunlisted" => ("Disconnected: ", "Desconectado: "),
        "row.activation" => ("Activation", "Activación"),
        "row.engine" => ("Engine", "Motor"),
        "opt.whisperlocal" => ("Whisper (local)", "Whisper (local)"),
        "opt.parakeetlocal" => ("Parakeet (local)", "Parakeet (local)"),
        "opt.selfhostedserver" => ("Your own server", "Servidor propio"),
        "stt.models.title" => ("Models", "Modelos"),
        "action.use" => ("Use", "Usar"),
        "action.using" => ("Using", "En uso"),
        "action.download" => ("Download", "Descargar"),
        "action.installing" => ("Installing…", "Instalando…"),
        "action.retry" => ("Retry", "Reintentar"),
        "stt.dl.failed" => ("Failed: {err}", "Falló: {err}"),
        "stt.sherpa.installed" => ("Installed", "Instalado"),
        "stt.gpu.title" => ("Engines", "Motores"),
        "stt.gpu.sherpa" => (
            "These models run on the integrated sherpa runtime — server packs above do not apply.",
            "Estos modelos usan el runtime sherpa integrado — los paquetes de servidor no aplican.",
        ),
        "stt.gpu.backend" => ("Backend", "Backend"),
        "stt.gpu.cpu" => ("CPU", "CPU"),
        "stt.gpu.cuda" => ("CUDA (NVIDIA)", "CUDA (NVIDIA)"),
        "stt.gpu.vulkan" => ("Vulkan (AMD/Intel)", "Vulkan (AMD/Intel)"),
        "stt.gpu.detected" => (
            "NVIDIA: {gpu} · Vulkan tools: {vulkan}",
            "NVIDIA: {gpu} · Herramientas de Vulkan: {vulkan}",
        ),
        "stt.gpu.none" => ("none", "ninguna"),
        "opt.yes" => ("yes", "sí"),
        "opt.no" => ("no", "no"),
        "stt.gpu.recommend" => ("Detected hardware", "Hardware detectado"),
        "stt.sherpa.backend" => ("Sherpa backend", "Motor Sherpa"),
        "stt.sherpa.cpu" => ("CPU", "CPU"),
        "stt.sherpa.cuda" => ("CUDA", "CUDA"),
        "stt.qwen.backend" => ("Qwen backend", "Motor Qwen"),
        "stt.qwen.vram" => ("vLLM GPU footprint", "Memoria GPU vLLM"),
        "stt.qwen.vram.compact" => ("Compact (~6 GB, 0.6B only)", "Compacta (~6 GB, solo 0.6B)"),
        "stt.qwen.vram.balanced" => ("Balanced (~9 GB)", "Equilibrada (~9 GB)"),
        "stt.qwen.vram.large" => ("Large (~14 GB)", "Amplia (~14 GB)"),
        "stt.qwen.transformers" => (
            "Transformers (CPU/GPU, offline)",
            "Transformers (CPU/GPU, sin streaming)",
        ),
        "stt.qwen.vllm" => (
            "vLLM (NVIDIA GPU, streaming)",
            "vLLM (GPU NVIDIA, streaming)",
        ),
        "stt.qwen.installed" => ("Installed", "Instalado"),
        "stt.dl.cancelled" => (
            "Cancelled (Retry to resume)",
            "Cancelado (Reintentar para continuar)",
        ),
        "group.sttchain" => ("Transcription priority", "Prioridad de transcripción"),
        "stt.local.add" => ("Add on-device engine", "Añadir motor local"),
        "stt.models.compatnote" => (
            "Not all models support dictionary hinting and live streaming (lower latency).",
            "No todos los modelos admiten sugerencias del diccionario ni streaming en directo (menor latencia).",
        ),
        "stt.models.full" => ("Fully supported", "Totalmente compatible"),
        "stt.models.nostream" => ("No live streaming", "Sin streaming en directo"),
        "stt.models.neither" => (
            "No live streaming nor dictionary hinting",
            "Ni streaming en directo ni sugerencias del diccionario",
        ),
        "stt.models.nodict" => ("No dictionary hinting", "Sin sugerencias del diccionario"),
        "stt.needle.engine" => ("Needle engine", "Motor Needle"),
        "row.resettodefault" => ("Reset to default", "Restablecer valores"),
        "row.mode" => ("Mode", "Modo"),
        "row.localprovider" => ("Local provider", "Proveedor local"),
        "row.whispermodel" => ("Whisper model", "Modelo Whisper"),
        "row.parakeetmodel" => ("Parakeet model", "Modelo Parakeet"),
        "row.provider" => ("Provider", "Proveedor"),
        "row.model" => ("Model", "Modelo"),
        "row.apikey" => ("API key", "Clave API"),
        "row.serverurl" => ("Server URL", "URL del servidor"),
        "row.language" => ("Language", "Idioma"),
        "row.vad" => ("Voice activity detection", "Detección de actividad de voz"),
        "row.vadthreshold" => ("VAD threshold", "Umbral VAD"),
        "group.spec" => (
            "Speculative streaming for whisper",
            "Streaming especulativo para whisper",
        ),
        "spec.note" => (
            "Experimental, not recommended. Decodes while you speak to reduce latency on long holds.",
            "Experimental, no recomendado. Decodifica mientras hablas para reducir la latencia en dictados largos.",
        ),
        "row.specenable" => ("Speculative passes", "Pasadas especulativas"),
        "row.specupdate" => ("Update every (s)", "Actualizar cada (s)"),
        "row.specoverlap" => ("Overlap (s)", "Solapamiento (s)"),
        "row.livepreview" => ("Live transcription preview", "Vista previa en vivo"),
        "stt.live.note" => (
            "Only works with streaming models.",
            "Solo funciona con modelos con streaming.",
        ),
        "row.ollamaurl" => ("Ollama URL", "URL de Ollama"),
        "row.ollamamodel" => ("Ollama model", "Modelo Ollama"),
        "row.localmodel" => ("Local model", "Modelo local"),
        "row.name" => ("Name", "Nombre"),
        "row.keepalive" => ("Keep alive", "Mantener activo"),
        "opt.thinkingdefault" => ("Default", "Predeterminado"),
        "opt.thinkingon" => ("On", "Activado"),
        "opt.thinkingoff" => ("Off", "Desactivado"),
        "row.thinking" => ("Thinking", "Razonamiento"),
        "row.numctx" => ("Context window", "Ventana de contexto"),
        "action.updatenow" => ("Apply to model", "Aplicar al modelo"),
        "action.restore" => ("Restore default", "Restaurar original"),
        "row.lmtype" => ("Type", "Tipo"),
        "group.lmadd" => ("Add a language model", "Añadir un modelo de lenguaje"),
        "group.lmmodels" => ("Configured models", "Modelos configurados"),
        "group.lmchain" => ("Models", "Modelos"),
        "cleanup.priority.note" => (
            "Try enabled models in order. If none succeeds, keep the original text. Cloud models receive your text.",
            "Prueba los modelos activos en orden. Si ninguno funciona, conserva el texto original. Los modelos en la nube reciben tu texto.",
        ),
        "cleanup.models.empty" => (
            "Add a language model to use text cleanup.",
            "Añade un modelo de lenguaje para usar la limpieza de texto.",
        ),
        "lm.usecleanup" => ("Use for text cleanup", "Usar para la limpieza de texto"),
        "action.managelm" => ("Manage language models", "Gestionar modelos de lenguaje"),
        "action.cleanupsettings" => ("Text cleanup settings", "Ajustes de limpieza de texto"),
        "lm.apikey.note" => (
            "Sent as a Bearer token (reverse-proxy setups). Empty means no token.",
            "Se envía como token Bearer (proxies inversos). Vacío significa sin token.",
        ),
        "lm.local.note" => (
            "Local self-managed engines are not implemented yet — use Ollama.",
            "Los motores locales autogestionados aún no están implementados: usa Ollama.",
        ),
        "lm.list.empty" => (
            "No language models configured. Add one to get started.",
            "No hay modelos de lenguaje configurados. Añade uno para empezar.",
        ),
        "row.keeploaded" => ("Keep model loaded", "Mantener el modelo cargado"),
        "row.customprompt" => ("Custom prompt", "Prompt personalizado"),
        "action.editprompt" => ("Edit prompt", "Editar prompt"),
        "prompt.edit.title" => ("Edit cleanup prompt", "Editar prompt de limpieza"),
        "prompt.default" => ("Default prompt", "Prompt predeterminado"),
        "prompt.custom" => ("Custom prompt", "Prompt personalizado"),
        "prompt.default.summary" => (
            "Fix grammar without changing meaning.",
            "Corrige la gramática sin cambiar el sentido.",
        ),
        "action.usedefault" => ("Use default", "Usar predeterminado"),
        "action.fullscreen" => ("Full screen", "Pantalla completa"),
        "action.exitfullscreen" => ("Exit full screen", "Salir de pantalla completa"),
        "row.cleanup" => ("Clean up transcriptions", "Limpiar transcripciones"),
        "row.keepaudio" => ("Keep audio recordings", "Conservar grabaciones de audio"),
        "row.storedaudio" => ("Stored audio", "Audio guardado"),
        "row.storedtranscripts" => ("Stored transcripts", "Transcripciones guardadas"),
        "row.keephistory" => ("Keep dictation history", "Guardar historial de dictados"),
        "row.autodelete" => ("Auto-delete transcripts", "Borrado automático"),
        "group.sttservers" => ("Servers", "Servidores"),
        "row.autostartserver" => ("Auto-start servers", "Iniciar servidores"),
        "row.keepwarm" => ("Keep server ready", "Mantener el servidor preparado"),
        "row.serverstatus" => ("Server status", "Estado del servidor"),
        "server.none" => ("No server running", "Ningún servidor en marcha"),
        "server.running" => ("Running", "En marcha"),
        "server.external" => ("external, not managed", "externo, no gestionado"),
        "servers.note" => (
            "Only one server runs at a time; starting one stops the other.",
            "Solo un servidor funciona a la vez; al iniciar uno se detiene el otro.",
        ),
        "action.coldstart" => ("Start server", "Iniciar servidor"),
        "coldstart.tip.disabled" => (
            "Can't start: add a local option to the chain and enable it.",
            "No se puede iniciar: añade una opción local a la cadena y actívala.",
        ),
        "servers.net.note" => (
            "Not compatible with Whistle (no server: it runs once per dictation).",
            "No compatible con Whistle (sin servidor: se ejecuta una vez por dictado).",
        ),
        "section.network" => ("Network", "Red"),
        "row.netport" => ("Server port", "Puerto del servidor"),
        "net.port.empty" => ("Empty = default", "Vacío = predeterminado"),
        "net.port.tip" => (
            "Empty = default (whisper 8080, sherpa-online 6006, sherpa-offline 6007). Set = that port for whichever server runs. Applies on next server start.",
            "Vacío = predeterminado (whisper 8080, sherpa-online 6006, sherpa-offline 6007). Si se indica, ese puerto para el servidor que se ejecute. Se aplica al próximo arranque.",
        ),
        "row.lanexpose" => ("Expose on local network", "Exponer en la red local"),
        "home.update.open" => ("View update", "Ver actualización"),
        "home.older" => ("Show older dictations", "Ver dictados anteriores"),
        "home.failed.one" => (
            "One dictation couldn't be transcribed",
            "No se ha podido transcribir un dictado",
        ),
        "home.failed.many" => (
            "{n} dictations couldn't be transcribed",
            "No se han podido transcribir {n} dictados",
        ),
        "home.failed.body" => (
            "The recording stays in this computer's memory until you retry the transcription, delete the recording or restart.",
            "La grabación se conserva en la memoria del ordenador hasta que reintentes la transcripción, borres la grabación o reinicies.",
        ),
        "home.failed.retry" => ("Retry", "Reintentar"),
        "home.failed.retrying" => ("Retrying…", "Reintentando…"),
        "home.failed.again" => (
            "Transcription failed again. Check your speech provider and try again.",
            "La transcripción ha vuelto a fallar. Revisa el proveedor de voz y vuelve a intentarlo.",
        ),
        "home.failed.confirm.title" => ("Delete the recording?", "¿Eliminar la grabación?"),
        "home.failed.confirm.body" => (
            "The recording hasn't been transcribed. If you delete it, you'll lose what you dictated.",
            "La grabación aún no se ha transcrito. Si la eliminas, perderás lo que dictaste.",
        ),
        "home.update" => (
            "Version {version} is available.",
            "Ya está disponible la versión {version}.",
        ),
        "stt.lang.locked.tip" => (
            "Single-language model: fixed.",
            "Modelo de un solo idioma: fijo.",
        ),
        "row.appupdate" => ("Updates", "Actualizaciones"),
        "sys.update.new" => (
            "Version {version} is available.",
            "Ya está disponible la versión {version}.",
        ),
        "sys.update.current" => (
            "You're on the latest version ({version}).",
            "Tienes la última versión ({version}).",
        ),
        "sys.update.unknown" => ("Not checked yet.", "Aún no comprobado."),
        "sys.update.checking" => ("Checking…", "Comprobando…"),
        "sys.update.failed" => (
            "Couldn't reach releases (offline?).",
            "No se pudo contactar (¿sin conexión?).",
        ),
        "row.lanexpose.note" => (
            "Except for Sherpa: Sherpa always listens on all interfaces, so disabling this option won't take effect for Sherpa.",
            "Excepto Sherpa: Sherpa siempre escucha en todas las interfaces, así que desactivar esta opción no tendrá efecto en Sherpa.",
        ),
        "row.streaming" => ("Streaming", "Streaming"),
        "stt.selfhost.key.note" => (
            "Bearer token for reverse-proxy setups. Empty means no token.",
            "Token Bearer para proxies inversos. Vacío significa sin token.",
        ),
        "stt.selfhost.stream.note" => (
            "On for ws:// or wss:// servers (sherpa protocol, e.g. our sherpa-online). Off for http(s), which always uses request/response.",
            "Activado para servidores ws:// o wss:// (protocolo sherpa, p. ej. nuestro sherpa-online). Apagado para http(s), que siempre usa petición/respuesta.",
        ),
        "sync.svc.switch" => ("Enable device sync", "Activar sincronización"),
        "sync.svc.advertise" => (
            "Discover this device on the local network",
            "Mostrar este dispositivo en la red local",
        ),
        "sync.svc.note" => (
            "Changes apply automatically while the background service is running. Turning sync off leaves your saved data intact.",
            "Los cambios se aplican automáticamente si el servicio está activo. Desactivar la sincronización conserva los datos guardados.",
        ),
        "home.svc.provider" => (
            "No speech provider enabled",
            "No hay un proveedor de voz activo",
        ),
        "home.svc.resuming" => (
            "Resuming dictation shortcuts",
            "Reanudando los atajos de dictado",
        ),
        "home.svc.on" => ("Ready to dictate", "Ya puedes dictar"),
        "home.svc.off" => ("Dictation service stopped", "Servicio de dictado detenido"),
        "home.svc.unhealthy" => (
            "Transcription needs attention",
            "La transcripción necesita atención",
        ),
        "home.hotkeys" => ("Enable shortcuts", "Activar atajos"),
        "row.autodeleteaudio" => ("Auto-delete audio", "Borrado de audio"),
        "row.savediscarded" => (
            "Keep canceled recording entries",
            "Guardar entradas de grabaciones canceladas",
        ),
        "row.appversion" => ("Application version", "Versión de la aplicación"),
        "row.cachepath" => ("Cache path", "Ruta de caché"),
        "row.cacheactions" => ("Cache actions", "Acciones de caché"),
        "row.resetall" => ("Reset all application data", "Restablecer todos los datos"),
        "row.animation" => ("Animation", "Animación"),
        "row.bars" => ("Bars", "Barras"),
        "row.height" => ("Height", "Altura"),
        "row.viztheme" => ("Theme", "Tema"),
        "row.ornament" => ("Ornament", "Ornamento"),
        "row.idle" => ("Idle animation", "Animación en reposo"),
        // Dropdown options
        "opt.system" => ("System", "Sistema"),
        "opt.light" => ("Light", "Claro"),
        "opt.dark" => ("Dark", "Oscuro"),
        "opt.hold" => ("Hold", "Mantener"),
        "opt.toggle" => ("Toggle", "Alternar"),
        "opt.smart" => ("Smart", "Inteligente"),
        "opt.bottomcenter" => ("Bottom center", "Abajo centro"),
        "opt.bottomleft" => ("Bottom left", "Abajo izquierda"),
        "opt.bottomright" => ("Bottom right", "Abajo derecha"),
        "opt.sysdefault" => ("System default", "Por defecto del sistema"),
        "opt.builtin" => ("Built-in", "Integrado"),
        "opt.specific" => ("Specific device", "Dispositivo específico"),
        "opt.off" => ("Off", "Desactivado"),
        "opt.ms100" => ("100 ms", "100 ms"),
        "opt.ms250" => ("250 ms", "250 ms"),
        "opt.ms500" => ("500 ms", "500 ms"),
        "opt.ms1000" => ("1 second", "1 segundo"),
        "row.micextra" => ("Extra listening delay", "Escucha extra tras soltar"),
        "opt.hold10s" => ("10 seconds", "10 segundos"),
        "opt.hold60s" => ("60 seconds", "60 segundos"),
        "opt.hold15m" => ("15 minutes", "15 minutos"),
        "opt.local" => ("Local (on-device)", "Local (en el dispositivo)"),
        "opt.cloud" => ("Cloud provider", "Proveedor en la nube"),
        "opt.selfhosted" => ("Your own server", "Servidor propio"),
        "opt.ollama" => ("Ollama", "Ollama"),
        "opt.localmodel" => ("Local model", "Modelo local"),
        "opt.localmodel.unavailable" => (
            "Managed local model (unavailable)",
            "Modelo local gestionado (no disponible)",
        ),
        "opt.disabled" => ("Disabled", "Desactivado"),
        "opt.forever" => ("Forever", "Para siempre"),
        "opt.never" => ("Never", "Nunca"),
        "opt.day1" => ("1 day", "1 día"),
        "opt.older1" => ("Older than 1 day", "Anteriores a 1 día"),
        "opt.older7" => ("Older than 7 days", "Anteriores a 7 días"),
        "opt.older14" => ("Older than 14 days", "Anteriores a 14 días"),
        "opt.older30" => ("Older than 30 days", "Anteriores a 30 días"),
        "opt.older60" => ("Older than 60 days", "Anteriores a 60 días"),
        "opt.older90" => ("Older than 90 days", "Anteriores a 90 días"),
        "opt.day7" => ("7 days", "7 días"),
        "opt.day14" => ("14 days", "14 días"),
        "opt.day30" => ("30 days", "30 días"),
        "opt.day60" => ("60 days", "60 días"),
        "opt.day90" => ("90 days", "90 días"),
        "opt.bloom" => ("Center bloom", "Desde el centro"),
        "opt.tape" => ("Tape", "Cinta"),
        "opt.history" => ("History", "Historial"),
        "opt.white" => ("White", "Blanco"),
        "opt.grey" => ("Grey", "Gris"),
        "opt.red" => ("Red", "Rojo"),
        "opt.none" => ("None", "Ninguno"),
        "opt.mark" => ("Mark", "Marca"),
        "opt.mic" => ("Mic", "Micro"),
        "opt.dot" => ("Dot", "Punto"),
        "opt.still" => ("Still", "Quieto"),
        "opt.silhouette" => ("Silhouette", "Silueta"),
        "opt.calm" => ("Calm", "Calma"),
        // Hotkeys capture UI
        "hotkeys.suspending" => ("Pausing shortcuts…", "Pausando atajos…"),
        "hotkeys.suspendfailed" => (
            "Could not pause global shortcuts.",
            "No se pudieron pausar los atajos globales.",
        ),
        "hotkeys.recording" => ("Press keys… (Esc cancels)", "Pulsa teclas… (Esc cancela)"),
        "hotkeys.presskeys" => ("Press keys", "Pulsa teclas"),
        "hotkeys.invalidcombo" => (
            "Enter a valid shortcut, such as Ctrl+Alt+D.",
            "Introduce un atajo válido, como Ctrl+Alt+D.",
        ),
        "hotkeys.unsupported" => ("Key not supported", "Tecla no compatible"),
        // Smart timing
        "smart.label" => (
            "Maximum tap duration (ms)",
            "Duración máxima de una pulsación corta (ms)",
        ),
        // Home
        "home.greeting" => ("Dictation", "Dictado"),
        "home.subtitle" => (
            "Speak in any app. Review and copy your recent dictations here.",
            "Habla en cualquier aplicación. Revisa y copia tus dictados recientes aquí.",
        ),
        "home.empty.title" => ("No dictations yet", "Aún no hay dictados"),
        "home.empty.hint" => (
            "Place your cursor in another app, then use {hotkey} to dictate.\nFinished dictations appear here when history is enabled.",
            "Coloca el cursor en otra aplicación y usa {hotkey} para dictar.\nLos dictados terminados aparecen aquí si el historial está activo.",
        ),
        "home.entry.meta" => ("{date} · {words} words", "{date} · {words} palabras"),
        "home.today" => ("Today", "Hoy"),
        "home.yesterday" => ("Yesterday", "Ayer"),
        "home.copyraw" => ("Copy original", "Copiar original"),
        "home.copy" => ("Copy", "Copiar"),
        "home.delete" => ("Delete", "Eliminar"),
        "home.viewraw" => ("Show original", "Mostrar original"),
        "home.raw.title" => ("Original transcription", "Transcripción original"),
        "home.raw.passthrough" => (
            "The original and final text are identical.",
            "El texto original y el final son idénticos.",
        ),
        "home.wpm" => ("{wpm} wpm", "{wpm} ppm"),
        "home.showdiscarded" => ("Show canceled recordings", "Mostrar grabaciones canceladas"),
        "home.hidediscarded" => ("Hide canceled recordings", "Ocultar grabaciones canceladas"),
        "home.discarded" => ("Recording canceled", "Grabación cancelada"),
        // Insights
        "insights.usage" => ("Usage", "Uso"),
        "insights.title" => ("Activity", "Actividad"),
        "insights.subtitle" => (
            "Your saved dictations, calculated on this device. Deleting history also updates these totals.",
            "Tus dictados guardados, calculados en este dispositivo. Al borrar el historial también cambian estos totales.",
        ),
        "insights.words" => ("Words spoken", "Palabras dictadas"),
        "insights.alltime" => ("Saved history", "Historial guardado"),
        "insights.wpm" => ("Words per minute", "Palabras por minuto"),
        "insights.wpm.caption" => ("Timed dictations", "Dictados cronometrados"),
        "insights.dictations" => ("Dictations", "Dictados"),
        "insights.streak" => ("Current streak", "Racha actual"),
        "insights.streak.value" => ("{n} day{s}", "{n} día{s}"),
        "insights.streak.caption" => ("Consecutive days", "Días consecutivos"),
        "insights.activity" => ("Speaking activity", "Actividad de habla"),
        "insights.less" => ("Less", "Menos"),
        "insights.more" => ("More", "Más"),
        "insights.heat.tooltip" => ("{date}: {words} {unit}", "{date}: {words} {unit}"),
        "insights.word.one" => ("word", "palabra"),
        "insights.word.many" => ("words", "palabras"),
        // Shared actions
        "action.add" => ("Add", "Añadir"),
        "action.delete" => ("Delete", "Eliminar"),
        "action.edit" => ("Edit", "Editar"),
        "action.save" => ("Save", "Guardar"),
        "action.cancel" => ("Cancel", "Cancelar"),
        // Settings actions
        "action.clearallaudio" => ("Clear all audio", "Borrar todo el audio"),
        "action.clearalltranscripts" => ("Clear all transcripts", "Borrar transcripciones"),
        "action.clearcache" => (
            "Delete downloaded models",
            "Eliminar los modelos descargados",
        ),
        "action.openfolder" => ("Open folder", "Abrir carpeta"),
        "action.resetdots" => ("Reset app data…", "Restablecer datos…"),
        "action.finish_reset" => ("Finish reset…", "Completar restablecimiento…"),
        "action.sendrequest" => ("Send request", "Enviar solicitud"),
        "action.syncnow" => ("Sync now", "Sincronizar ahora"),
        "action.check" => ("Check for updates", "Buscar actualizaciones"),
        "action.start" => ("Start", "Iniciar"),
        "action.stop" => ("Stop", "Detener"),
        "action.accept" => ("Accept", "Aceptar"),
        "action.decline" => ("Decline", "Rechazar"),
        "hotkeys.holdlong" => ("Hold to talk", "Mantener para hablar"),
        "hotkeys.presstoggle" => ("Press to toggle", "Pulsar para alternar"),
        // Sync
        "sync.never" => ("never", "nunca"),
        "sync.ago.now" => ("just now", "ahora mismo"),
        "sync.ago.min" => ("{n} min ago", "hace {n} min"),
        "sync.ago.h" => ("{n} h ago", "hace {n} h"),
        "sync.ago.d" => ("{n} d ago", "hace {n} d"),
        "sync.noaddr" => ("no address", "sin dirección"),
        "sync.lastsync" => ("last sync {ago}", "última sincronización {ago}"),
        "sync.trusted" => ("Trusted device", "Dispositivo de confianza"),
        "sync.syncing" => ("Syncing with {id}…", "Sincronizando con {id}…"),
        "sync.synced" => (
            "Sync complete: {words} words, {snippets} snippets, {history} dictations received from {id}.",
            "Sincronización completa: {words} palabras, {snippets} fragmentos y {history} dictados recibidos de {id}.",
        ),
        "sync.failed" => ("Sync failed: {err}", "Falló la sincronización: {err}"),
        "sync.err.untrusted" => (
            "Device is not trusted.",
            "El dispositivo no es de confianza.",
        ),
        "sync.err.noaddr" => (
            "No known address for this device yet.",
            "Aún no se conoce dirección para este dispositivo.",
        ),
        "sync.err.accept" => (
            "Could not accept request.",
            "No se pudo aceptar la solicitud.",
        ),
        "sync.err.save" => (
            "Could not save this device. Try again.",
            "No se pudo guardar este dispositivo. Inténtalo de nuevo.",
        ),
        "sync.err.badid" => (
            "Enter the other device’s full 64-character hexadecimal ID.",
            "Introduce el ID hexadecimal completo de 64 caracteres del otro dispositivo.",
        ),
        "sync.accepted" => (
            "Device accepted. Syncing…",
            "Dispositivo aceptado. Sincronizando…",
        ),
        "sync.declined" => ("Request declined.", "Solicitud rechazada."),
        "sync.listener.off" => (
            "Sync listener is off.",
            "El receptor de sincronización está apagado.",
        ),
        "sync.listener.on" => (
            "Listening for sync on port {port}.",
            "Escuchando sincronización en el puerto {port}.",
        ),
        "sync.reach.unknown" => ("Reachability unknown.", "Alcance desconocido."),
        "sync.reach.checking" => ("Checking…", "Comprobando…"),
        "sync.reach.off" => (
            "Enable device sync and start the dictation service to connect.",
            "Activa la sincronización e inicia el servicio de dictado para conectar.",
        ),
        "sync.reach.down" => (
            "Sync listener is not answering on port {port}.",
            "El receptor no responde en el puerto {port}.",
        ),
        "sync.reach.up" => (
            "Answering on {port}. LAN peers also need {port}/tcp allowed.",
            "Responde en {port}. Los equipos de la red también necesitan {port}/tcp permitido.",
        ),
        "sync.reach.hint" => ("Allow it with: {cmd}", "Permítelo con: {cmd}"),
        "sync.svc.title" => ("Device sync", "Sincronización de dispositivos"),
        "sync.svc.on" => (
            "Running: hotkeys, sync and pill are live.",
            "En marcha: atajos, sincronización y píldora activos.",
        ),
        "sync.svc.off" => (
            "Stopped: hotkeys, sync and the pill are idle. Start it to restore full functionality.",
            "Detenido: atajos, sincronización y píldora inactivos. Inícialo para recuperar la funcionalidad.",
        ),
        "sync.device.title" => ("This device", "Este dispositivo"),
        "sync.device.name" => ("Device name", "Nombre del dispositivo"),
        "sync.device.id" => ("Device ID", "ID del dispositivo"),
        "sync.device.port" => ("Listen port", "Puerto de escucha"),
        "sync.device.porthint" => (
            "Use a port from 1 to 65535. Set 0 to turn off the listener.",
            "Usa un puerto de 1 a 65535. El valor 0 desactiva el receptor.",
        ),
        "sync.add.title" => ("Add device", "Añadir dispositivo"),
        "sync.add.hint" => (
            "Copy the Device ID from MyWhisper on your other device. Send a pairing request, then accept it there. Both devices must be reachable.",
            "Copia el ID de MyWhisper en tu otro dispositivo. Envía una solicitud y acéptala allí. Ambos dispositivos deben ser accesibles.",
        ),
        "sync.add.idhint" => (
            "Other device’s ID (64 hexadecimal characters)",
            "ID del otro dispositivo (64 caracteres hexadecimales)",
        ),
        "sync.add.addrhint" => (
            "Address override, e.g. 192.168.1.31:42973 (optional)",
            "Dirección manual, p. ej. 192.168.1.31:42973 (opcional)",
        ),
        "sync.add.namehint" => ("Name (optional)", "Nombre (opcional)"),
        "sync.nearby.title" => ("Nearby", "Cercanos"),
        "sync.nearby.empty" => (
            "No new devices seen on this network yet.",
            "Aún no se ven dispositivos nuevos en esta red.",
        ),
        "sync.requests.title" => ("Requests", "Solicitudes"),
        "sync.requests.empty" => ("No pending requests.", "No hay solicitudes pendientes."),
        "sync.requests.row" => (
            "{name} · {id} · seen {seen}",
            "{name} · {id} · visto {seen}",
        ),
        "sync.waiting.row" => (
            "{name} · {id} · waiting for response",
            "{name} · {id} · esperando respuesta",
        ),
        "sync.request.cancelled" => ("Request to {id} cancelled.", "Solicitud a {id} cancelada."),
        "sync.devices.title" => ("Devices", "Dispositivos"),
        "sync.devices.empty" => (
            "No paired devices. Send a request below or accept a request from your other device.",
            "No hay dispositivos emparejados. Envía una solicitud o acepta una de tu otro dispositivo.",
        ),
        "sync.request.sent" => (
            "Request recorded for {id}. They accept on their side, then sync starts.",
            "Solicitud registrada para {id}. La aceptarán en su lado y empezará la sincronización.",
        ),
        "sync.request.noaddr" => (
            "Request queued for {id}. Waiting for the device to appear on the network.",
            "Solicitud en cola para {id}. Esperando a que el dispositivo aparezca en la red.",
        ),
        "sync.request.reaching" => ("Reaching {id}…", "Contactando {id}…"),
        "sync.request.delivered" => ("Synced with {id}.", "Sincronizado con {id}."),
        "sync.request.unreachable" => (
            "Request queued. Could not reach the device ({err}).",
            "Solicitud en cola. No se pudo contactar con el dispositivo ({err}).",
        ),
        "action.close" => ("Close", "Cerrar"),
        "action.copy" => ("Copy", "Copiar"),
        "action.remove" => ("Remove", "Quitar"),
        "action.create" => ("Create", "Crear"),
        // Dictionary
        "dict.title" => ("Dictionary", "Diccionario"),
        "dict.tab.words" => ("Words", "Palabras"),
        "dict.tab.snippets" => ("Snippets", "Fragmentos"),
        "dict.words.empty" => (
            "Your dictionary is empty. Add names and terms that MyWhisper misspells.",
            "El diccionario está vacío. Añade los nombres y términos que MyWhisper escribe mal.",
        ),
        "dict.words.add" => (
            "For example, MyWhisper or a person’s name",
            "Por ejemplo, MyWhisper o el nombre de una persona",
        ),
        "dict.snippets.empty" => (
            "No snippets yet. Save text and say its trigger phrase during dictation to insert it.",
            "Aún no hay fragmentos. Guarda un texto y di su frase de activación al dictar para insertarlo.",
        ),
        "dict.snippets.trigger" => (
            "For example, my email signature",
            "Por ejemplo, mi firma de correo",
        ),
        "dict.snippets.create" => ("Create snippet", "Crear fragmento"),
        "feedback.saved" => ("Saved", "Guardado"),
        "feedback.deleted" => ("Deleted", "Eliminado"),
        "feedback.copied" => ("Copied to clipboard", "Copiado al portapapeles"),
        "feedback.copyretry" => ("Copy failed. Retry", "Error al copiar. Reintentar"),
        // Dictation failures on the recording pill (12 words max, no transcript text)
        "dictation.err.mic" => (
            "No microphone audio. Check the microphone in General settings.",
            "Sin audio del micrófono. Revísalo en Ajustes generales.",
        ),
        "dictation.err.toolong" => (
            "Recording limit reached. Your audio is saved in Activity.",
            "Se alcanzó el límite de grabación. Audio guardado en Actividad.",
        ),
        "dictation.err.model" => (
            "Speech engine not ready. Check Providers in MyWhisper.",
            "El motor de voz no está listo. Revisa Proveedores en MyWhisper.",
        ),
        "dictation.err.engine" => (
            "Transcription failed. Recording saved. Retry in Activity.",
            "Falló la transcripción. Grabación guardada. Reinténtalo en Actividad.",
        ),
        "dictation.err.lost" => (
            "Transcription failed. Check the engine or your connection.",
            "La transcripción falló. Revisa el motor o tu conexión.",
        ),
        "dictation.err.paste" => (
            "Couldn't paste. The text is on your clipboard. Press Ctrl+V.",
            "Texto copiado. No se ha podido pegar automáticamente. Pulsa Ctrl+V.",
        ),
        "dictation.err.copy" => (
            "Couldn't copy the text. Find it in MyWhisper under Activity.",
            "No se pudo copiar. Busca el texto en Actividad de MyWhisper.",
        ),
        "dictation.err.busy" => (
            "Still transcribing the previous dictation. This one is saved in Activity.",
            "Aún se transcribe el dictado anterior. Este queda guardado en Actividad.",
        ),
        "lm.applying" => ("Applying…", "Aplicando…"),
        "lm.applied" => ("Model settings applied", "Ajustes del modelo aplicados"),
        "lm.applyfailed" => (
            "Could not reach the model. Check its name and server URL.",
            "No se pudo acceder al modelo. Comprueba su nombre y la URL del servidor.",
        ),
        "action.test" => ("Test", "Probar"),
        "action.test.draft.stt" => ("Test new engine", "Probar motor nuevo"),
        "action.test.draft.lm" => ("Test new model", "Probar modelo nuevo"),
        "provider_test.testing" => ("Testing…", "Probando…"),
        "provider_test.pass" => (
            "Passed in {ms} ms · {detail}",
            "Correcto en {ms} ms · {detail}",
        ),
        "provider_test.fail" => (
            "Failed in {ms} ms · {detail}",
            "Falló en {ms} ms · {detail}",
        ),
        "provider_test.need_url" => (
            "Enter a server URL to test.",
            "Introduce una URL del servidor para probar.",
        ),
        "provider_test.need_model" => {
            ("Enter a model to test.", "Introduce un modelo para probar.")
        }
        "provider_test.bad_url" => (
            "Fix the server URL to test.",
            "Corrige la URL del servidor para probar.",
        ),
        "provider_test.need_key" => (
            "Enter an API key to test.",
            "Introduce una clave API para probar.",
        ),
        "provider_test.needs_streaming" => (
            "Turn on Streaming to use a WebSocket server.",
            "Activa Streaming para usar un servidor WebSocket.",
        ),
        "provider_test.unsupported" => (
            "Dictation doesn't support this provider.",
            "El dictado no admite este proveedor.",
        ),
        "provider_test.local_na" => (
            "Local engines can't be tested yet — use Ollama.",
            "Los motores locales aún no se pueden probar: usa Ollama.",
        ),
        "provider_test.installed" => (
            "{model} is installed and ready.",
            "{model} está instalado y listo.",
        ),
        "provider_test.not_installed" => (
            "{model} isn't ready. Download it below or check its engine files.",
            "{model} no está listo. Descárgalo abajo o revisa los archivos del motor.",
        ),
        "provider_test.model_ok" => ("{model} is available.", "{model} está disponible."),
        "provider_test.key_ok" => (
            "API key accepted ({model} not checked).",
            "Clave API aceptada ({model} sin comprobar).",
        ),
        "provider_test.server_ok" => (
            "Server answered ({model} not checked).",
            "El servidor respondió ({model} sin comprobar).",
        ),
        "provider_test.reachable" => (
            "Server reachable (connection only; transcription not checked).",
            "Servidor accesible (solo conexión; transcripción sin comprobar).",
        ),
        "provider_test.model_missing" => (
            "{model} wasn't found on this provider.",
            "{model} no está disponible en este proveedor.",
        ),
        "provider_test.key_rejected" => ("API key rejected.", "Clave API rechazada."),
        "provider_test.http" => (
            "Server answered HTTP {code}.",
            "El servidor respondió HTTP {code}.",
        ),
        "provider_test.redirected" => (
            "Redirected to another address; not followed.",
            "Redirigido a otra dirección; no se siguió.",
        ),
        "provider_test.timeout" => ("No answer in time.", "Sin respuesta a tiempo."),
        "provider_test.unreachable" => (
            "Couldn't connect to the server.",
            "No se pudo conectar con el servidor.",
        ),
        "provider_test.network" => ("Network error.", "Error de red."),
        "provider_test.bad_reply" => (
            "Unexpected reply from the server.",
            "Respuesta inesperada del servidor.",
        ),
        "feedback.copyfailed" => (
            "Could not copy. Check your clipboard tool in Text delivery.",
            "No se pudo copiar. Comprueba la herramienta en Entrega de texto.",
        ),
        "feedback.savefailed" => (
            "Could not save changes. Try again.",
            "No se pudieron guardar los cambios. Inténtalo de nuevo.",
        ),
        "feedback.deletefailed" => (
            "Could not delete. Try again.",
            "No se pudo eliminar. Inténtalo de nuevo.",
        ),
        "feedback.downloadbusy" => (
            "Models or runtimes are being changed. Wait for the operation to finish, then try again.",
            "Hay cambios en curso en los modelos o motores. Espera a que termine la operación e inténtalo de nuevo.",
        ),
        "feedback.reset_running" => ("Resetting…", "Restableciendo…"),
        "feedback.reset_incomplete" => (
            "Your data was reset. Some downloads or recordings still need to be removed.",
            "Se restablecieron tus datos. Aún quedan descargas o grabaciones por eliminar.",
        ),
        "feedback.cleared" => ("Saved data cleared", "Datos guardados borrados"),
        "home.history" => ("Dictation history", "Historial de dictados"),
        "home.changeshortcut" => ("Change shortcut", "Cambiar atajo"),
        "home.deleted" => ("Dictation deleted", "Dictado eliminado"),
        "home.addword" => ("Add to dictionary", "Añadir al diccionario"),
        "home.addword.menu" => ("Add to dictionary…", "Añadir al diccionario…"),
        "home.addword.help" => (
            "Click a misspelled word, then correct it in the field below.",
            "Haz clic en la palabra mal escrita y corrígela en el campo de abajo.",
        ),
        "home.addword.done" => (
            "Added “{word}” to your dictionary",
            "Se ha añadido «{word}» al diccionario",
        ),
        "paste.auto" => ("Automatic", "Automático"),
        "paste.auto.note" => (
            "MyWhisper chooses a tool that works in your current session.",
            "MyWhisper elige una herramienta compatible con tu sesión actual.",
        ),
        "paste.test" => ("Test pasting", "Probar el pegado"),
        "paste.test.field" => (
            "The test text should appear here",
            "Aquí debería aparecer el texto de prueba",
        ),
        "paste.test.sample" => ("This is a test.", "Esto es una prueba."),
        "paste.test.ok" => (
            "Text pasted successfully.",
            "El texto se ha pegado correctamente.",
        ),
        "paste.test.none" => (
            "The tool ran, but no text appeared. Try another paste tool below.",
            "La herramienta se ha ejecutado, pero no se ha pegado nada. Elige otra herramienta de pegado más abajo.",
        ),
        "paste.test.failed" => (
            "The paste tool failed. {reason}",
            "La herramienta de pegado ha fallado. {reason}",
        ),
        "paste.missing" => ("{tool} isn't installed.", "Falta instalar {tool}."),
        "paste.needsservice" => (
            "ydotool requires its background service to be running.",
            "Para usar ydotool, su servicio debe estar activo en segundo plano.",
        ),
        "group.pastetools" => ("Copy and paste settings", "Ajustes de copiado y pegado"),
        "home.svc.nopermission" => (
            "Shortcut unavailable. Keyboard access required.",
            "Sin permiso para leer el teclado",
        ),
        "home.svc.noshortcut" => (
            "Couldn't register the shortcut with your desktop.",
            "El escritorio no pudo registrar el atajo.",
        ),
        "home.svc.nomodel" => (
            "The selected speech model isn't downloaded.",
            "Falta descargar el modelo de voz elegido.",
        ),
        "home.viewmodels" => ("View models", "Ver modelos"),
        "home.fixshortcut" => ("Shortcut settings", "Ajustes de atajos"),
        "home.svc.noengine" => (
            "The engine for the selected model isn't downloaded.",
            "Falta descargar el motor del modelo elegido.",
        ),
        "home.viewengines" => ("View engines", "Ver motores"),
        "action.undo" => ("Undo", "Deshacer"),
        "feedback.undofailed" => (
            "Couldn't undo the deletion.",
            "No se ha podido deshacer el cambio.",
        ),
        "home.search" => ("Search dictations", "Buscar en los dictados"),
        "home.noresults" => ("No matching dictations", "No hay dictados que coincidan"),
        "home.noresults.hint" => (
            "Try another search or clear the search field.",
            "Prueba otra búsqueda o borra el campo.",
        ),
        "home.more" => ("More actions", "Más acciones"),
        "home.hideraw" => ("Hide original", "Ocultar original"),
        "home.setup" => ("Set up dictation", "Configurar dictado"),
        "home.privacy" => ("History settings", "Ajustes del historial"),
        "home.historyoff" => ("History is turned off", "El historial está desactivado"),
        "home.historyoff.hint" => (
            "Dictations still reach your apps. Turn on history in Privacy & storage to keep a copy here.",
            "Los dictados siguen llegando a tus aplicaciones. Activa el historial en Privacidad y almacenamiento para guardarlos aquí.",
        ),
        "home.paused" => ("Dictation shortcuts paused", "Atajos de dictado en pausa"),
        "home.start" => ("Start service", "Iniciar servicio"),
        "home.starting" => ("Starting…", "Iniciando…"),
        "home.start.failed" => (
            "Could not start the service. Check that mywhisper.service is installed.",
            "No se pudo iniciar el servicio. Comprueba que mywhisper.service está instalado.",
        ),
        "home.start.ok" => ("Service start requested", "Inicio del servicio solicitado"),
        "home.shortcut.hold" => (
            "Hold {key} to talk. Release to finish.",
            "Mantén {key} para hablar. Suelta para terminar.",
        ),
        "home.shortcut.toggle" => (
            "Press {key} to start. Press again to finish.",
            "Pulsa {key} para empezar. Pulsa de nuevo para terminar.",
        ),
        "home.shortcut.smart" => (
            "Tap {key} to toggle, or hold it to talk.",
            "Toca {key} para alternar o mantén para hablar.",
        ),
        "dict.subtitle" => (
            "Add names and terms to help MyWhisper spell them correctly. Use snippets to insert saved text by saying a phrase.",
            "Añade nombres y términos para ayudar a MyWhisper a escribirlos bien. Con los fragmentos puedes insertar un texto guardado con solo decir una frase.",
        ),
        "dict.words.hint" => (
            "Some speech engines use this list to help spell the words you dictate.",
            "Algunos motores de voz usan esta lista como referencia para escribir correctamente las palabras que dictas.",
        ),
        "dict.words.label" => ("Word or phrase", "Palabra o frase"),
        "dict.words.create" => ("Add word", "Añadir palabra"),
        "dict.snippets.hint" => (
            "Enter the phrase you'll say to insert this text. If you want to use several phrases, separate them with commas.",
            "Escribe la frase que dirás para insertar este texto. Si quieres usar varias, sepáralas con comas.",
        ),
        "dict.snippets.label" => ("Spoken triggers", "Frases de activación"),
        "dict.snippets.expansion" => ("Text to insert", "Texto que se insertará"),
        "dict.required" => ("Enter a word or phrase.", "Introduce una palabra o frase."),
        "dict.snippets.required" => (
            "Enter both a trigger phrase and the text to insert.",
            "Introduce la frase de activación y el texto que se insertará.",
        ),
        "dict.word.deleted" => ("Deleted “{word}”", "Se ha eliminado «{word}»"),
        "dict.snippet.deleted" => ("Snippet deleted", "Fragmento eliminado"),
        "dict.duplicate" => (
            "This word or trigger already exists. Edit the existing entry instead.",
            "Esta palabra o frase ya existe. Edita la entrada existente.",
        ),
        "confirm.audio.title" => (
            "Delete all saved audio?",
            "¿Eliminar todo el audio guardado?",
        ),
        "confirm.audio.body" => (
            "All audio recordings saved on this device will be deleted. Your transcripts will stay. This cannot be undone.",
            "Se borrarán todas las grabaciones guardadas en este dispositivo. Las transcripciones se conservarán. No se puede deshacer.",
        ),
        "confirm.history.title" => (
            "Delete all dictation history?",
            "¿Eliminar todo el historial?",
        ),
        "confirm.history.body" => (
            "Saved transcripts and activity totals will be cleared. The deletion also applies to paired devices when they sync. This cannot be undone.",
            "Se borrarán las transcripciones guardadas y los totales de actividad. El borrado también se aplica a los dispositivos emparejados al sincronizar. No se puede deshacer.",
        ),
        "confirm.cache.title" => (
            "Remove downloaded models?",
            "¿Eliminar los modelos descargados?",
        ),
        "confirm.cache.body" => (
            "Downloaded models and runtimes will be removed. Download them again before using on-device transcription.",
            "Se borrarán los modelos y motores descargados. Descárgalos de nuevo para transcribir en este dispositivo.",
        ),
        "confirm.reset.title" => (
            "Reset MyWhisper data?",
            "¿Restablecer los datos de MyWhisper?",
        ),
        "confirm.reset.body" => (
            "Deletes history, words, snippets, recordings, downloads, and settings on this device. Paired devices and device identity are kept, and sync is turned off: turning it back on brings back what paired devices still have. This cannot be undone.",
            "Elimina historial, palabras, fragmentos, grabaciones, descargas y ajustes de este dispositivo. Se conservan los dispositivos emparejados y la identidad, y la sincronización se desactiva: al reactivarla vuelve lo que aún tengan los dispositivos emparejados. No se puede deshacer.",
        ),
        "confirm.finish_reset.title" => ("Finish reset?", "¿Completar el restablecimiento?"),
        "confirm.finish_reset.body" => (
            "Remove the remaining downloads or recordings from the folders still pending. This cannot be undone.",
            "Elimina las descargas o grabaciones de las carpetas pendientes. Esta acción no se puede deshacer.",
        ),
        "settings.title" => ("Settings", "Ajustes"),
        "settings.choose" => ("Section", "Sección"),
        "action.moveup" => ("Move earlier", "Subir prioridad"),
        "action.movedown" => ("Move later", "Bajar prioridad"),
        "stt.remote.add" => ("Add remote engine", "Añadir motor remoto"),
        "stt.required" => (
            "Enter a server URL, or a cloud model and API key.",
            "Introduce una URL de servidor o un modelo en la nube y una clave API.",
        ),
        "lm.required" => (
            "Enter a model and a valid server URL, or a cloud model and API key.",
            "Introduce un modelo y una URL válida o un modelo en la nube y una clave API.",
        ),
        "form.badurl" => (
            "Use a complete http://, https://, ws://, or wss:// server URL.",
            "Usa una URL completa con http://, https://, ws:// o wss://.",
        ),
        "sync.title" => ("Devices", "Dispositivos"),
        "sync.working" => ("Syncing…", "Sincronizando…"),
        "sync.remove.title" => (
            "Remove this paired device?",
            "¿Eliminar este dispositivo emparejado?",
        ),
        "sync.remove.body" => (
            "It will stop syncing with this device. Saved words, snippets, and dictations stay on each device.",
            "Dejará de sincronizar con este dispositivo. Las palabras, los fragmentos y los dictados se conservan en cada dispositivo.",
        ),
        "sync.add.idlabel" => ("Other device’s ID", "ID del otro dispositivo"),
        "sync.add.optional" => (
            "Manual address & name (optional)",
            "Dirección manual y nombre (opcionales)",
        ),
        "sync.subtitle" => (
            "Sync words, snippets, and dictation history directly between your trusted devices.",
            "Sincroniza palabras, fragmentos e historial directamente entre tus dispositivos de confianza.",
        ),
        "sync.port.invalid" => (
            "Enter a port between 0 and 65535.",
            "Introduce un puerto entre 0 y 65535.",
        ),
        "sync.self" => (
            "This is your device’s ID. Enter the ID from your other device.",
            "Este es el ID de tu dispositivo. Introduce el ID del otro.",
        ),
        "sync.address.invalid" => (
            "Enter an address as host:port, for example 192.168.1.31:42973.",
            "Introduce una dirección como host:puerto, por ejemplo 192.168.1.31:42973.",
        ),
        "overlay.title" => ("Dictation result", "Resultado del dictado"),
        "overlay.empty" => (
            "Your finished text appears here.",
            "El texto terminado aparece aquí.",
        ),
        "overlay.dismiss" => ("Dismiss", "Cerrar"),
        "overlay.processing" => ("Transcribing…", "Transcribiendo…"),
        "stt.local.current" => (
            "Uses your local model settings below",
            "Usa los ajustes del modelo local de abajo",
        ),
        "confirm.engine.title" => ("Remove this configuration?", "¿Quitar esta configuración?"),
        "confirm.engine.body" => (
            "Its saved connection settings will be removed from the priority list. Downloaded models and dictation history stay on this device.",
            "Sus ajustes de conexión se quitarán de la lista de prioridad. Los modelos descargados y el historial se conservan en este dispositivo.",
        ),
        "confirm.download.title" => ("Delete this download?", "¿Eliminar esta descarga?"),
        "confirm.download.body" => (
            "You will need to download it again to use it. Your settings and dictation history will be kept.",
            "Tendrás que volver a descargarlo para usarlo. Se conservarán tus ajustes y tu historial de dictados.",
        ),
        "backend.caption.0" => ("Fastest, lower quality", "Máxima velocidad, menor calidad"),
        "backend.caption.1" => ("Good balance", "Buen equilibrio"),
        "backend.caption.2" => ("Better quality, slower", "Mejor calidad, más lento"),
        "backend.caption.3" => ("High quality", "Alta calidad"),
        "backend.caption.4" => ("Best quality, slowest", "Máxima calidad, más lento"),
        "backend.caption.5" => ("Fast with good quality", "Rápido y de buena calidad"),
        "backend.caption.6" => (
            "16.9 MB STT, 7 languages, own CPU engine",
            "16,9 MB, 7 idiomas, motor propio para CPU",
        ),
        "backend.caption.7" => (
            "Fast multilingual ASR with auto language detection",
            "Reconocimiento multilingüe rápido con detección automática del idioma",
        ),
        "backend.caption.8" => ("English-only, fast", "Rápido, solo en inglés"),
        "backend.caption.9" => ("English streaming", "Streaming en inglés"),
        "backend.caption.10" => (
            "Multilingual streaming, 15 languages",
            "Streaming multilingüe, 15 idiomas",
        ),
        "backend.caption.11" => (
            "14 languages, no auto-detect (single-language server)",
            "14 idiomas, sin detección automática (un idioma por servidor)",
        ),
        "backend.caption.12" => (
            "Multilingual Parakeet fine-tune (CC-BY-SA-4.0)",
            "Modelo Parakeet ajustado para varios idiomas (CC-BY-SA-4.0)",
        ),
        "backend.caption.13" => (
            "Portable whisper-server, works everywhere",
            "Servidor Whisper portátil para CPU",
        ),
        "backend.caption.14" => (
            "NVIDIA GPUs (Pascal 6.1+, needs proprietary driver)",
            "GPU NVIDIA (Pascal 6.1 o posterior, requiere controlador propietario)",
        ),
        "backend.caption.15" => (
            "AMD/Intel/discrete GPUs via Vulkan",
            "GPU AMD, Intel y dedicadas mediante Vulkan",
        ),
        "backend.caption.16" => (
            "Offline + online websocket servers, CUDA 13 (needs system CUDA libs)",
            "Servidores WebSocket offline y online, CUDA 13 (requiere bibliotecas CUDA)",
        ),
        "backend.caption.17" => (
            "Offline + online websocket servers, onnxruntime included",
            "Servidores WebSocket offline y online, con onnxruntime incluido",
        ),
        "backend.caption.18" => ("CPU server", "Servidor CPU"),
        "backend.caption.19" => ("CUDA server", "Servidor CUDA"),
        "backend.caption.20" => ("Vulkan server", "Servidor Vulkan"),
        "backend.caption.21" => ("Sherpa CUDA server", "Servidor Sherpa CUDA"),
        "backend.caption.22" => ("Sherpa CPU server", "Servidor Sherpa CPU"),
        "stt.bark.attribution" => (
            "Model by Conway Research ({source}), licensed {license}. Unofficial ONNX conversion with int8 quantization by velddev ({converter}); weights otherwise unchanged. Offered as-is, without warranties. NOTICE, LICENSE and the conversion notes install with the model.",
            "Modelo de Conway Research ({source}), con licencia {license}. Conversión ONNX no oficial con cuantización int8 de velddev ({converter}); pesos sin otros cambios. Se ofrece tal cual, sin garantías. NOTICE, LICENSE y las notas de conversión se instalan con el modelo.",
        ),
        "backend.caption.23" => (
            "English dictation ASR, drops ums and uhs (CC-BY-4.0)",
            "ASR inglés para dictado, omite ums y uhs (CC-BY-4.0)",
        ),
        "backend.caption.24" => (
            "English verbatim ASR, SOTA at its size (CC-BY-4.0)",
            "ASR inglés literal, SOTA en su tamaño (CC-BY-4.0)",
        ),
        "backend.caption.25" => (
            "English verbatim ASR, larger sibling (CC-BY-4.0)",
            "ASR inglés literal, hermano mayor (CC-BY-4.0)",
        ),
        "backend.caption.26" => (
            "LLM-based multilingual ASR, 30 languages + dialects",
            "ASR multilingüe basado en LLM, 30 idiomas + dialectos",
        ),
        "backend.caption.27" => (
            "Lightweight LLM-based ASR, 30 languages + dialects",
            "ASR ligero basado en LLM, 30 idiomas + dialectos",
        ),
        "backend.caption.28" => ("Qwen transformers runtime", "Runtime Qwen transformers"),
        "backend.caption.29" => ("Qwen vLLM runtime", "Runtime Qwen vLLM"),
        "backend.caption.30" => (
            "CPU or NVIDIA GPU, offline decode (no live streaming); self-contained Python 3.12",
            "CPU o GPU NVIDIA, decodificación offline (sin streaming); Python 3.12 incluido",
        ),
        "backend.caption.32" => (
            "Recommended for this machine: CUDA (NVIDIA detected)",
            "Recomendado para este equipo: CUDA (NVIDIA detectada)",
        ),
        "backend.caption.33" => (
            "Recommended for this machine: Vulkan",
            "Recomendado para este equipo: Vulkan",
        ),
        "backend.caption.34" => (
            "No GPU runtimes detected: CPU is the safe choice",
            "No se ha detectado una GPU compatible: la CPU es la opción segura",
        ),
        "backend.caption.31" => (
            "NVIDIA GPU only, offline + live streaming; self-contained Python 3.12",
            "Solo GPU NVIDIA, offline + streaming en directo; Python 3.12 incluido",
        ),
        "lm.residency.default" => ("Ollama default", "Predeterminado de Ollama"),
        "lm.residency.forever" => ("Until server restarts", "Hasta reiniciar el servidor"),
        "lm.residency.unload" => ("Unload immediately", "Descargar de memoria al terminar"),
        "hotkeys.duplicate" => (
            "This shortcut already exists. Change it in the list above.",
            "Este atajo ya existe. Cámbialo en la lista de arriba.",
        ),
        "hotkeys.keepone" => (
            "Keep at least one shortcut. To pause dictation, use the switch in Activity.",
            "Debes conservar al menos un atajo. Para pausar el dictado, usa el interruptor de Actividad.",
        ),
        "engine.keepone" => (
            "Keep at least one configuration. Use its switch to turn it off.",
            "Conserva al menos una configuración. Usa su interruptor para desactivarla.",
        ),
        "server.requested" => (
            "Server request sent to the dictation service",
            "Solicitud de servidor enviada al servicio de dictado",
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split('{')
            .skip(1)
            .filter_map(|tail| tail.split_once('}').map(|(key, _)| key))
            .collect()
    }

    #[test]
    fn english_and_spanish_have_matching_placeholders() {
        let table = include_str!("i18n.rs")
            .split("fn try_lookup")
            .nth(1)
            .unwrap()
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        for line in table.lines() {
            let Some(line) = line.trim_start().strip_prefix('"') else {
                continue;
            };
            let Some((tag, rest)) = line.split_once('"') else {
                continue;
            };
            if !rest.trim_start().starts_with("=>") {
                continue;
            }
            let (en, es) = try_lookup(tag).unwrap();
            assert!(!en.is_empty() && !es.is_empty(), "{tag}");
            assert_eq!(placeholders(en), placeholders(es), "{tag}");
        }
    }

    #[test]
    fn desktop_ui_literal_translation_tags_exist() {
        for source in [
            include_str!("app.rs"),
            include_str!("app_home.rs"),
            include_str!("app_dictionary.rs"),
            include_str!("app_insights.rs"),
            include_str!("app_settings.rs"),
            include_str!("app_sync.rs"),
            include_str!("overlay.rs"),
        ] {
            for prefix in ["tr(\"", "trf(\""] {
                for tail in source.split(prefix).skip(1) {
                    let tag = tail.split('"').next().unwrap();
                    assert!(try_lookup(tag).is_some(), "Missing UI copy: {tag}");
                }
            }
        }
    }
}
