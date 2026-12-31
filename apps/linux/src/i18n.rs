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
        "LLM-based multilingual ASR, 30 languages + dialects" => "backend.caption.26",
        "Lightweight LLM-based ASR, 30 languages + dialects" => "backend.caption.27",
        "Fast, for most computers" => "backend.caption.28",
        "More careful, needs about 3 GB of graphics memory" => "backend.caption.29",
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

pub(crate) fn try_lookup(tag: &str) -> Option<(&'static str, &'static str)> {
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
        "settings.search" => ("Search settings", "Buscar en los ajustes"),
        "settings.noresults" => ("No matching settings", "No hay ajustes que coincidan"),
        "settings.preferences" => ("Appearance & language", "Apariencia e idioma"),
        "settings.preferences.sub" => (
            "Choose the app’s theme and interface language.",
            "Elige el tema y el idioma de la aplicación.",
        ),
        "settings.audio" => ("Microphone & sound", "Micrófono y sonido"),
        "settings.audio.sub" => (
            "Select a microphone, adjust timing and pause media while recording.",
            "Elige el micrófono, ajusta los tiempos y pausa la reproducción al grabar.",
        ),
        "settings.indicator.sub" => (
            "Choose where the indicator appears and how it looks as you speak.",
            "Elige dónde aparece el indicador y cómo se ve mientras hablas.",
        ),
        "settings.speech.sub" => (
            "Choose a model, language and live preview options.",
            "Elige el modelo, el idioma y las opciones de vista previa en directo.",
        ),
        "settings.engine.sub" => (
            "Choose the processor or graphics card and when to load the model.",
            "Elige el procesador o la tarjeta gráfica y cuándo cargar el modelo.",
        ),
        "settings.cleanup.summary" => (
            "Set up language models and edit the cleanup prompt.",
            "Configura los modelos de lenguaje y edita las instrucciones de limpieza.",
        ),
        "settings.privacy.summary" => (
            "Manage recordings, dictation history and automatic deletion.",
            "Gestiona las grabaciones, el historial de dictados y el borrado automático.",
        ),
        "settings.hotkeys" => ("Shortcuts", "Atajos"),
        "settings.clipboard" => ("Copy and paste", "Copiar y pegar"),
        "settings.clipboard.sub" => (
            "Choose how finished dictations reach your apps and clipboard.",
            "Elige cómo llegan los dictados terminados a tus aplicaciones y al portapapeles.",
        ),
        "settings.hotkeys.sub" => (
            "Hold to talk: release to finish. Press to toggle: press again to finish. Smart: tap to toggle, or hold to talk.",
            "Mantener para hablar: suelta para terminar. Pulsar para alternar: pulsa de nuevo para terminar. Inteligente: toca para alternar o mantén para hablar.",
        ),
        "settings.stt" => ("Transcription", "Transcripción"),
        "settings.lm" => ("Language models", "Modelos de lenguaje"),
        "settings.lm.sub" => (
            "Manage language models and their connections. Choose how they are used in each feature’s settings.",
            "Gestiona los modelos de lenguaje y sus conexiones. Elige cómo se usan en los ajustes de cada función.",
        ),
        "settings.cleanup" => ("Text cleanup", "Limpieza de texto"),
        "settings.cleanup.sub" => (
            "After each dictation, the first model below to respond corrects punctuation and grammar. If none responds, you get the original text.",
            "Tras cada dictado, el primer modelo de la lista que responda corrige la puntuación y la gramática. Si ninguno responde, se mantiene el texto original.",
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
        "group.audioret" => ("Audio retention", "Retención de audio"),
        "group.transcripts" => ("Transcripts", "Transcripciones"),
        "group.version" => ("Version", "Versión"),
        "group.modelcache" => ("Model cache", "Caché de modelos"),
        "group.danger" => ("Danger zone", "Zona de peligro"),
        // Rows
        "row.theme" => ("Theme", "Tema"),
        "row.dictsounds" => ("Dictation sounds", "Sonidos de dictado"),
        "row.pausemedia" => (
            "Pause media while dictating",
            "Pausar la reproducción al dictar",
        ),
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
        "opt.hotkeycommand" => ("Desktop shortcuts only", "Solo atajos del escritorio"),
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
        "action.using" => ("In use", "En uso"),
        "action.download" => ("Download", "Descargar"),
        "action.installing" => ("Installing…", "Instalando…"),
        "action.retry" => ("Retry", "Reintentar"),
        "stt.dl.failed" => ("Failed: {err}", "Falló: {err}"),
        "stt.dl.discard" => ("Remove incomplete download", "Eliminar descarga incompleta"),
        "stt.local.add" => ("Add on-device engine", "Añadir motor local"),
        "stt.models.full" => ("Fully supported", "Totalmente compatible"),
        "stt.models.nostream" => (
            "The final text appears when you finish speaking.",
            "El texto definitivo aparece cuando terminas de hablar.",
        ),
        "stt.models.neither" => (
            "The final text appears when you finish speaking. This model doesn't use the dictionary.",
            "El texto definitivo aparece cuando terminas de hablar. Este modelo no usa el diccionario.",
        ),
        "stt.models.nodict" => ("No dictionary support", "No usa el diccionario"),
        "group.speechengine" => ("Local performance", "Rendimiento local"),
        "engine.pack" => ("Speech engine", "Motor de voz"),
        "engine.pack.about" => (
            "Runs speech models on this computer · 23 MB",
            "Ejecuta los modelos de voz en este ordenador · 23 MB",
        ),
        "engine.needle.about" => (
            "Starts Whistle for each dictation",
            "Inicia Whistle con cada dictado",
        ),
        "engine.status" => ("Status", "Estado"),
        "engine.off" => ("Off", "Apagado"),
        "engine.starting" => ("Loading {model}…", "Cargando {model}…"),
        "engine.ready" => ("{model} ready ({device})", "{model} listo ({device})"),
        "engine.busy" => ("Transcribing with {model}…", "Transcribiendo con {model}…"),
        "engine.stopping" => ("Stopping…", "Deteniendo…"),
        "engine.failed" => (
            "{model} stopped because of an error. Press Start to try again.",
            "{model} se ha detenido por un error. Pulsa Iniciar para volver a intentarlo.",
        ),
        "engine.on.cpu" => ("processor", "procesador"),
        "engine.on.gpu" => ("graphics card", "tarjeta gráfica"),
        "engine.needs" => (
            "Download the engine and a model first.",
            "Descarga antes el motor y un modelo.",
        ),
        "engine.device" => ("Run models on", "Ejecutar los modelos en"),
        "engine.device.auto" => (
            "Graphics card, if possible",
            "Tarjeta gráfica, si es posible",
        ),
        "engine.device.cpu" => ("Processor only", "Solo el procesador"),
        "engine.autostart" => ("Load the model at startup", "Cargar el modelo al iniciar"),
        "engine.keepwarm" => ("Keep the model in memory", "Mantener el modelo en memoria"),
        "group.sharing" => ("Share speech model", "Compartir modelo de voz"),
        "share.enable" => (
            "Share this computer's speech model",
            "Compartir el modelo de voz de este ordenador",
        ),
        "share.enable.about" => (
            "Your phone and other devices can send audio here and get the text back.",
            "Tu móvil y otros dispositivos pueden enviar audio a este ordenador y recibir la transcripción.",
        ),
        "share.who" => ("Who can connect", "Quién puede conectarse"),
        "share.who.network" => ("Devices on the network", "Dispositivos de la red"),
        "share.who.local" => ("Only this computer", "Solo este ordenador"),
        "share.port" => ("Port", "Puerto"),
        "share.port.invalid" => (
            "Enter a port from 1024 to 65535",
            "Introduce un puerto entre 1024 y 65535",
        ),
        "share.port.taken" => (
            "Another program is using port {port}. Choose a different one.",
            "Otro programa está usando el puerto {port}. Elige uno distinto.",
        ),
        "share.password" => ("Password", "Contraseña"),
        "share.password.new" => ("Generate", "Generar"),
        "share.password.short" => ("Use at least 8 characters", "Usa al menos 8 caracteres"),
        "share.password.about" => (
            "Enter this password as the API key on the other device. Audio and passwords are sent unencrypted. Only share on networks you trust.",
            "Introduce esta contraseña como clave API en el otro dispositivo. El audio y la contraseña se envían sin cifrar. Comparte solo en redes de confianza.",
        ),
        "share.at_once" => ("Simultaneous transcriptions", "Transcripciones simultáneas"),
        "share.at_once.about" => (
            "Extra recordings from other devices wait their turn.",
            "Las grabaciones de otros dispositivos que superen el límite esperan su turno.",
        ),
        "share.address" => ("Address", "Dirección"),
        "share.starting" => ("Applying changes…", "Aplicando cambios…"),
        "share.failed" => (
            "Port {port} could not be opened. Choose a different one.",
            "No se ha podido abrir el puerto {port}. Elige uno distinto.",
        ),
        "engine.old" => ("Old engine files", "Archivos antiguos del motor"),
        "engine.old.size" => (
            "{size} from previous versions, no longer needed",
            "{size} de versiones anteriores que ya no se necesitan",
        ),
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
        "row.vadthreshold" => ("Minimum speech volume", "Volumen mínimo de la voz"),
        "group.spec" => ("Whisper on this computer", "Whisper en este ordenador"),
        "spec.note" => (
            "Experimental. Not recommended. Whisper uses speculative passes to transcribe parts of the recording as you speak, so there's less to do when you stop.",
            "Función experimental. No se recomienda activarla. Whisper hace pasadas especulativas para transcribir partes de la grabación mientras hablas y reducir la espera al terminar.",
        ),
        "row.specenable" => ("Early transcription", "Transcripción anticipada"),
        "row.specupdate" => ("Update every (s)", "Actualizar cada (s)"),
        "row.specoverlap" => ("Overlap (s)", "Solapamiento (s)"),
        "row.livepreview" => ("Live transcription preview", "Vista previa en directo"),
        "stt.live.note" => (
            "Text appears in the recording indicator as you speak. Works with all models on this computer and with your own server if it supports live transcription. For Whisper, turn off “Early transcription” to use it.",
            "El texto aparece en el indicador de grabación mientras hablas. Funciona con todos los modelos de este ordenador y con tu propio servidor si admite la transcripción en directo. Si usas Whisper, desactiva «Transcripción anticipada».",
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
            "Cloud models receive your text.",
            "Los modelos en la nube reciben tu texto.",
        ),
        "cleanup.models.empty" => (
            "Add a language model to use text cleanup.",
            "Añade un modelo de lenguaje para usar la limpieza de texto.",
        ),
        "lm.usecleanup" => ("Use for text cleanup", "Usar para la limpieza de texto"),
        "action.managelm" => ("Manage language models", "Gestionar modelos de lenguaje"),
        "action.cleanupsettings" => ("Text cleanup settings", "Ajustes de limpieza de texto"),
        "lm.apikey.note" => (
            "MyWhisper sends this key with each request to the server. Leave it blank if the server doesn't require one.",
            "MyWhisper envía esta clave al servidor con cada solicitud. Deja el campo en blanco si el servidor no la pide.",
        ),
        "cleaner.pack" => ("Text cleanup engine", "Motor de limpieza de texto"),
        "cleaner.pack.about" => (
            "Runs language models on this computer · 30 MB",
            "Ejecuta los modelos de lenguaje en este ordenador · 30 MB",
        ),
        "cleaner.ready" => ("{model} ready", "{model} listo"),
        "cleaner.busy" => (
            "Cleaning up text with {model}…",
            "Limpiando el texto con {model}…",
        ),
        "cleaner.off" => (
            "Turn on text cleanup first.",
            "Activa antes la limpieza de texto.",
        ),
        "lm.list.empty" => (
            "No language models configured. Add one to get started.",
            "No hay modelos de lenguaje configurados. Añade uno para empezar.",
        ),
        "row.keeploaded" => ("Keep model loaded", "Mantener el modelo cargado"),
        "row.customprompt" => ("Custom prompt", "Instrucciones personalizadas"),
        "action.editprompt" => ("Edit prompt", "Editar instrucciones"),
        "prompt.edit.title" => ("Edit cleanup prompt", "Editar instrucciones de limpieza"),
        "prompt.default" => ("Default prompt", "Instrucciones predeterminadas"),
        "prompt.custom" => ("Custom prompt", "Instrucciones personalizadas"),
        "prompt.default.summary" => (
            "Fix grammar without changing meaning.",
            "Corrige la gramática sin cambiar el sentido.",
        ),
        "action.usedefault" => ("Use default", "Usar predeterminadas"),
        "action.fullscreen" => ("Full screen", "Pantalla completa"),
        "action.exitfullscreen" => ("Exit full screen", "Salir de pantalla completa"),
        "row.cleanup" => ("Text cleanup", "Limpieza de texto"),
        "row.keepaudio" => ("Keep audio recordings", "Conservar grabaciones de audio"),
        "row.storedaudio" => ("Stored audio", "Audio guardado"),
        "row.storedtranscripts" => ("Stored transcripts", "Transcripciones guardadas"),
        "row.keephistory" => ("Keep dictation history", "Guardar historial de dictados"),
        "row.autodelete" => ("Auto-delete transcripts", "Borrado automático"),
        "home.update.open" => ("View update", "Ver actualización"),
        "home.failed.one" => (
            "One dictation couldn't be transcribed",
            "No se ha podido transcribir un dictado",
        ),
        "home.failed.many" => (
            "{n} dictations couldn't be transcribed",
            "No se han podido transcribir {n} dictados",
        ),
        "home.failed.body" => (
            "Recordings are kept temporarily in memory. Retry before you log out or restart. If space runs out, the oldest recordings are deleted first.",
            "Las grabaciones se guardan temporalmente en memoria. Reintenta la transcripción antes de cerrar sesión o reiniciar. Si falta espacio, se borran primero las más antiguas.",
        ),
        "home.failed.retry" => ("Retry", "Reintentar"),
        "home.failed.retrying" => ("Retrying…", "Reintentando…"),
        "home.failed.again" => (
            "Transcription failed again. Check your speech provider and try again.",
            "La transcripción ha vuelto a fallar. Revisa el proveedor de voz y vuelve a intentarlo.",
        ),
        "home.failed.confirm.title" => (
            "Delete all untranscribed recordings?",
            "¿Eliminar todas las grabaciones sin transcribir?",
        ),
        "home.failed.confirm.body" => (
            "You'll lose everything you dictated in these recordings. This cannot be undone.",
            "Perderás todo lo que dictaste en estas grabaciones. Esta acción no se puede deshacer.",
        ),
        "home.update" => (
            "Version {version} is available.",
            "Ya está disponible la versión {version}.",
        ),
        "stt.lang.locked.tip" => (
            "This model only supports one language.",
            "Este modelo solo admite un idioma.",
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
            "Couldn't check for updates. Check your connection.",
            "No se han podido buscar actualizaciones. Comprueba tu conexión.",
        ),
        "row.streaming" => ("Live text", "En directo"),
        "stt.selfhost.key.note" => (
            "For a computer sharing its model through MyWhisper, enter its sharing password. MyWhisper sends the key with each request. Leave it blank if the server doesn't require one.",
            "Si el otro ordenador comparte su modelo con MyWhisper, introduce la contraseña que usa para compartirlo. MyWhisper envía la clave con cada solicitud. Deja el campo en blanco si el servidor no la pide.",
        ),
        "stt.selfhost.stream.note" => (
            "Turn on streaming for addresses starting with ws:// or wss://. The server transcribes as you speak, so you usually get the final text sooner after you stop. Leave it off for http:// or https://.",
            "Activa el streaming si la dirección empieza por ws:// o wss://. El servidor transcribe mientras hablas, así que al terminar sueles recibir antes el texto definitivo. Déjalo desactivado para http:// y https://.",
        ),
        "sync.svc.switch" => ("Enable device sync", "Activar sincronización"),
        "sync.svc.advertise" => (
            "Show this device on the local network",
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
            "Keep canceled dictations in history",
            "Guardar en el historial los dictados cancelados",
        ),
        "row.appversion" => ("Application version", "Versión de la aplicación"),
        "row.cachepath" => ("Downloaded models folder", "Carpeta de modelos descargados"),
        "row.cacheactions" => ("Downloaded models", "Modelos descargados"),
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
        "home.empty.title" => ("No dictations yet", "Aún no hay dictados"),
        "home.empty.hint" => (
            "Place your cursor in another app, then use {hotkey} to dictate.\nFinished dictations appear here when history is enabled.",
            "Coloca el cursor en otra aplicación y usa {hotkey} para dictar.\nLos dictados terminados aparecen aquí si el historial está activo.",
        ),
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
        "home.discarded" => ("Recording canceled", "Grabación cancelada"),
        // Insights
        "insights.usage" => ("Usage", "Uso"),
        "insights.activity" => ("Dictation activity", "Actividad de dictado"),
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
            "Incoming sync is off.",
            "No se aceptan conexiones de sincronización.",
        ),
        "sync.listener.on" => (
            "Accepting sync requests on port {port}.",
            "Se aceptan solicitudes de sincronización en el puerto {port}.",
        ),
        "sync.reach.unknown" => ("Connection not checked yet.", "Conexión aún sin comprobar."),
        "sync.reach.checking" => ("Checking…", "Comprobando…"),
        "sync.reach.off" => (
            "Enable device sync and start the dictation service to connect.",
            "Activa la sincronización e inicia el servicio de dictado para conectar.",
        ),
        "sync.reach.down" => (
            "No response on port {port}.",
            "El puerto {port} no responde.",
        ),
        "sync.reach.up" => (
            "Port {port} responds on this computer. Other devices also need the firewall to allow {port}/tcp.",
            "El puerto {port} responde en este ordenador. Para que otros dispositivos se conecten, el cortafuegos debe permitir {port}/tcp.",
        ),
        "sync.reach.hint" => (
            "To allow access, run {cmd}",
            "Para permitir el acceso, ejecuta {cmd}",
        ),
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
            "Copy the Device ID from MyWhisper on your other device. Send a pairing request from here and accept it there. Both devices must be able to connect to each other.",
            "Copia el ID del dispositivo que aparece en MyWhisper en el otro dispositivo. Envía la solicitud de emparejamiento desde aquí y acéptala allí. Ambos dispositivos deben poder conectarse entre sí.",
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
            "Request sent to {id}. Accept it on the other device to start syncing.",
            "Solicitud enviada a {id}. Acéptala en el otro dispositivo para iniciar la sincronización.",
        ),
        "sync.request.noaddr" => (
            "Request queued for {id}. Waiting for the device to appear on the network.",
            "Solicitud en cola para {id}. Esperando a que el dispositivo aparezca en la red.",
        ),
        "sync.request.reaching" => ("Connecting to {id}…", "Conectando con {id}…"),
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
            "For example, email signature",
            "Por ejemplo, firma de correo",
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
            "Turn on “Live text” for addresses starting with ws:// or wss://.",
            "Activa «En directo» si la dirección empieza por ws:// o wss://.",
        ),
        "provider_test.unsupported" => (
            "Dictation doesn't support this provider.",
            "El dictado no admite este proveedor.",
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
            "Couldn't copy. Check the clipboard tool in Copy and paste.",
            "No se ha podido copiar. Revisa la herramienta del portapapeles en Copiar y pegar.",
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
            "Models or engines are being changed. Wait for the operation to finish, then try again.",
            "Hay cambios en curso en los modelos o motores. Espera a que termine la operación e inténtalo de nuevo.",
        ),
        "feedback.reset_running" => ("Resetting…", "Restableciendo…"),
        "feedback.reset_incomplete" => (
            "Your data was reset. Some downloads or recordings still need to be removed.",
            "Se restablecieron tus datos. Aún quedan descargas o grabaciones por eliminar.",
        ),
        "feedback.cleared" => ("Saved data cleared", "Datos guardados borrados"),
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
        "stt.local.using" => ("Using {model}", "Modelo en uso: {model}"),
        "cleanup.needstest" => (
            "Test a model before turning this on.",
            "Prueba un modelo antes de activar la limpieza de texto.",
        ),
        "cleanup.ownhint" => (
            "Runs on this computer. The model is downloaded once.",
            "Funciona en este ordenador. El modelo se descarga una sola vez.",
        ),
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
            "Hold {key} while you speak",
            "Mantén pulsada {key} mientras hablas",
        ),
        "home.shortcut.toggle" => (
            "Press {key} to start dictating",
            "Pulsa {key} para empezar a dictar",
        ),
        "home.shortcut.smart" => (
            "Tap or hold {key} to dictate",
            "Pulsa {key} o mantenla pulsada para dictar",
        ),
        "insights.totals" => (
            "**{words} words** in **{dictations} dictations** at **{wpm} words per minute**.",
            "**{words} palabras** en **{dictations} dictados**, a **{wpm} palabras por minuto**.",
        ),
        "insights.totals.one" => (
            "**{words} words** in **1 dictation** at **{wpm} words per minute**.",
            "**{words} palabras** en **1 dictado**, a **{wpm} palabras por minuto**.",
        ),
        "insights.streak.one" => ("1-day streak", "Racha de 1 día"),
        "insights.streak.many" => ("{n}-day streak", "Racha de {n} días"),
        "home.count.one" => ("1 dictation", "1 dictado"),
        "home.count.many" => ("{n} dictations", "{n} dictados"),
        "home.scroller" => ("Browse history by day", "Recorrer el historial por días"),
        "stt.chain.note" => (
            "MyWhisper tries each engine in order until one works. When it tries a cloud engine, it sends your audio to that provider.",
            "MyWhisper prueba los motores por orden hasta que uno funciona. Si prueba uno en la nube, envía el audio al proveedor.",
        ),
        "stt.language.detect" => ("Detect automatically", "Detectar automáticamente"),
        "stt.language.auto" => (
            "The model detects the language of each dictation.",
            "El modelo detecta el idioma de cada dictado.",
        ),
        "stt.thiscomputer" => ("On this computer", "En este ordenador"),
        "stt.changeengine" => ("Change engine", "Cambiar de motor"),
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
            "Downloaded models and engines will be removed. Download them again before using on-device transcription.",
            "Se borrarán los modelos y motores descargados. Descárgalos de nuevo para transcribir en este dispositivo.",
        ),
        "confirm.reset.title" => (
            "Reset MyWhisper data?",
            "¿Restablecer los datos de MyWhisper?",
        ),
        "confirm.reset.body" => (
            "Deletes this device’s history, words, snippets, recordings, downloads and settings. This device keeps its ID and paired devices. Sync turns off. If you turn it back on, data still on paired devices will return. This cannot be undone.",
            "Se borrarán el historial, las palabras, los fragmentos, las grabaciones, las descargas y los ajustes de este dispositivo. Se conservarán su ID y los emparejamientos. La sincronización se desactivará. Si vuelves a activarla, se recuperarán los datos que sigan en los dispositivos emparejados. Esta acción no se puede deshacer.",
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
        "backend.caption.28" => (
            "Fast · Runs on most computers",
            "Rápido · Funciona en la mayoría de los ordenadores",
        ),
        "backend.caption.29" => (
            "More thorough cleanup · Uses about 3 GB of graphics memory",
            "Limpieza más detallada · Usa unos 3 GB de memoria gráfica",
        ),
        "backend.caption.0" => ("Fastest, lower quality", "Máxima velocidad, menor calidad"),
        "backend.caption.1" => ("Good balance", "Buen equilibrio"),
        "backend.caption.2" => ("Better quality, slower", "Mejor calidad, más lento"),
        "backend.caption.3" => ("High quality", "Alta calidad"),
        "backend.caption.4" => ("Best quality, slowest", "Máxima calidad, más lento"),
        "backend.caption.5" => ("Fast with good quality", "Rápido y de buena calidad"),
        "backend.caption.6" => (
            "Small · 7 languages · Dedicated engine for the processor (16.9 MB)",
            "Pequeño · 7 idiomas · Motor propio para el procesador (16,9 MB)",
        ),
        "backend.caption.7" => (
            "Fast · Many languages · Automatic language detection",
            "Rápido · Muchos idiomas · Detecta el idioma automáticamente",
        ),
        "backend.caption.8" => ("English-only, fast", "Rápido, solo en inglés"),
        "backend.caption.9" => (
            "English · Text appears as you speak",
            "Inglés · El texto aparece mientras hablas",
        ),
        "backend.caption.10" => (
            "15 languages · Text appears as you speak",
            "15 idiomas · El texto aparece mientras hablas",
        ),
        "backend.caption.11" => (
            "14 languages · You must choose the language",
            "14 idiomas · Tienes que elegir el idioma",
        ),
        "backend.caption.12" => (
            "Parakeet with additional training in several languages (CC-BY-SA-4.0)",
            "Versión de Parakeet con entrenamiento adicional en varios idiomas (CC-BY-SA-4.0)",
        ),
        "backend.caption.26" => (
            "30 languages and dialects · Larger model",
            "30 idiomas y dialectos · Modelo más grande",
        ),
        "backend.caption.27" => (
            "30 languages and dialects · Lightweight model",
            "30 idiomas y dialectos · Modelo ligero",
        ),
        "lm.residency.default" => ("Ollama default", "Predeterminado de Ollama"),
        "lm.residency.forever" => ("Until server restarts", "Hasta reiniciar el servidor"),
        "lm.residency.unload" => ("Unload immediately", "Liberar memoria al terminar"),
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
            include_str!("app_settings/overview.rs"),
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
