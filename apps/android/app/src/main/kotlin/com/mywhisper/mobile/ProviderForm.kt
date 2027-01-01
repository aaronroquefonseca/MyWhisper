package com.mywhisper.mobile

import android.content.Intent
import android.view.WindowManager
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.net.toUri
import androidx.core.view.WindowCompat
import org.json.JSONObject

/** What differs between speech and text cleanup providers. */
internal enum class ProviderJob(val serverKind: String, val clouds: List<String>) {
    SPEECH("SelfHosted", listOf("OpenAI", "Groq", "Mistral", "Deepgram", "Gemini")),
    CLEANUP("Ollama", listOf("Groq", "OpenRouter", "OpenAI", "Claude", "Google"));

    /** Filled in for the user; the same models the desktop app starts with. */
    fun defaultModel(cloud: String): String = if (this == SPEECH) when (cloud) {
        "Deepgram" -> "nova-3"
        "Gemini" -> "gemini-3.8-flash"
        "Mistral" -> "voxtral-mini-latest"
        "Groq" -> "whisper-large-v3-turbo"
        else -> "whisper-1"
    } else when (cloud) {
        "Groq" -> "llama-3.3-70b-versatile"
        "OpenRouter" -> "moonshotai/kimi-k2"
        "Claude" -> "claude-haiku-5-5"
        "Google" -> "gemini-3.8-flash"
        else -> "gpt-6-luna"
    }

    /** The list name when the user gives none. */
    fun autoName(kind: String, cloud: String): String = when (kind) {
        "Cloud" -> cloud
        "Local" -> "Local"
        else -> if (this == SPEECH) "Server" else "Ollama"
    }

    /** The model to show after a change of kind or provider: a typed one stays, a suggested one follows the provider. */
    fun modelAfterChange(model: String, toKind: String, toCloud: String): String = when {
        model.isNotBlank() && clouds.none { defaultModel(it) == model } -> model
        toKind == "Cloud" -> defaultModel(toCloud)
        else -> ""
    }
}

/** Where each cloud provider hands out API keys. */
internal fun apiKeyPage(cloud: String): String = when (cloud) {
    "Groq" -> "https://console.groq.com/keys"
    "Mistral" -> "https://console.mistral.ai/api-keys"
    "Deepgram" -> "https://console.deepgram.com"
    "Gemini", "Google" -> "https://aistudio.google.com/apikey"
    "OpenRouter" -> "https://openrouter.ai/settings/keys"
    "Claude" -> "https://platform.claude.com/settings/keys"
    else -> "https://platform.openai.com/api-keys"
}

/**
 * A page above the current one for filling something in: Save stays in the bar, above the keyboard,
 * and leaving with [changed] fields asks first.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun FormPage(title: String, changed: Boolean, onClose: () -> Unit, onSave: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    var confirmLeave by remember { mutableStateOf(false) }
    val leave = { if (changed) confirmLeave = true else onClose() }
    Dialog(onDismissRequest = leave, properties = DialogProperties(
        usePlatformDefaultWidth = false, decorFitsSystemWindows = false, dismissOnClickOutside = false)) {
        DrawBehindSystemBars()
        Scaffold(
            contentWindowInsets = WindowInsets.safeDrawing,
            topBar = {
                TopAppBar(
                    windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top),
                    title = { Text(title) },
                    navigationIcon = {
                        IconButton(onClick = leave) { Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.action_cancel)) }
                    },
                    actions = { TextButton(onClick = onSave) { Text(stringResource(R.string.action_save)) } },
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent, scrolledContainerColor = Color.Transparent),
                )
            },
        ) { pad -> Centered(Modifier.fillMaxSize().padding(pad)) { TaskPage(content) } }
        if (confirmLeave) AlertDialog(
            onDismissRequest = { confirmLeave = false },
            title = { Text(stringResource(R.string.form_discard_title)) },
            text = { Text(stringResource(R.string.form_discard_body)) },
            confirmButton = { TextButton(onClick = { confirmLeave = false; onClose() }) { Text(stringResource(R.string.form_discard_confirm)) } },
            dismissButton = { TextButton(onClick = { confirmLeave = false }) { Text(stringResource(R.string.form_discard_keep)) } },
        )
    }
}

/** A dialog window has its own system bars, black by default; make them match the page. */
@Suppress("DEPRECATION") // the colours still apply below Android 15
@Composable
private fun DrawBehindSystemBars() {
    val view = LocalView.current
    val light = MaterialTheme.colorScheme.background.luminance() > 0.5f
    SideEffect {
        val window = (view.parent as? DialogWindowProvider)?.window ?: return@SideEffect
        window.setLayout(WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT)
        window.setDimAmount(0f)
        window.statusBarColor = android.graphics.Color.TRANSPARENT
        window.navigationBarColor = android.graphics.Color.TRANSPARENT
        WindowCompat.getInsetsController(window, view).run {
            isAppearanceLightStatusBars = light
            isAppearanceLightNavigationBars = light
        }
    }
}

/** A text field that shows [error] only after the user left it, or once [showErrors] says they tried to save. */
@Composable
internal fun FormField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    help: String? = null,
    error: String? = null,
    showErrors: Boolean = false,
    placeholder: String? = null,
    keyboard: KeyboardType = KeyboardType.Text,
    secret: Boolean = false,
) {
    var focused by remember { mutableStateOf(false) }
    var left by remember { mutableStateOf(false) }
    var shown by rememberSaveable { mutableStateOf(false) }
    val problem = error?.takeIf { left || showErrors }
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        placeholder = placeholder?.let { { Text(it) } },
        singleLine = true,
        isError = problem != null,
        supportingText = (problem ?: help)?.let { { Text(it) } },
        visualTransformation = if (secret && !shown) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false,
            keyboardType = if (secret) KeyboardType.Password else keyboard),
        trailingIcon = if (secret) ({
            IconButton(onClick = { shown = !shown }) {
                Icon(painterResource(if (shown) R.drawable.ic_visibility_off else R.drawable.ic_visibility),
                    contentDescription = stringResource(if (shown) R.string.stt_apikey_hide else R.string.stt_apikey_show))
            }
        }) else null,
        modifier = Modifier.fillMaxWidth().onFocusChanged {
            if (focused && !it.isFocused) left = true
            focused = it.isFocused
        },
    )
}

/** Add or edit one provider. [test] runs off the UI thread and reports back on it. */
@Composable
internal fun ProviderForm(
    job: ProviderJob,
    entry: JSONObject,
    isNew: Boolean,
    localSupported: Boolean,
    hasOtherLocal: Boolean,
    testAllowed: (kind: String, url: String, model: String) -> Boolean,
    test: (JSONObject, (ProviderTest.Result) -> Unit) -> Unit,
    testRow: @Composable (kind: String, url: String, model: String, busy: Boolean, result: ProviderTest.Result?, enabled: Boolean, onTest: () -> Unit) -> Unit,
    onClose: () -> Unit,
    onSave: (JSONObject) -> Unit,
) {
    val context = LocalContext.current
    val storedKind = remember { entry.optString("kind").takeIf { it == "Cloud" || it == "Local" } ?: job.serverKind }
    var kind by remember { mutableStateOf(storedKind) }
    var cloud by remember { mutableStateOf(entry.optString("provider", job.clouds.first())) }
    // An automatic name stays automatic, so it follows a change of provider.
    var name by remember { mutableStateOf(entry.optString("name").takeUnless { it == job.autoName(storedKind, cloud) }.orEmpty()) }
    var url by remember { mutableStateOf(entry.optString("url")) }
    var model by remember { mutableStateOf(entry.optString("model").ifBlank { if (isNew) job.modelAfterChange("", storedKind, cloud) else "" }) }
    var key by remember { mutableStateOf(entry.optString("api_key")) }
    var streaming by remember { mutableStateOf(entry.optBoolean("streaming", true)) }
    var keepAlive by remember { mutableStateOf(entry.optString("keep_alive")) }
    var thinking by remember { mutableStateOf(if (entry.isNull("thinking")) null else entry.optBoolean("thinking")) }
    var busy by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<ProviderTest.Result?>(null) }
    var showErrors by remember { mutableStateOf(false) }
    var advanced by rememberSaveable { mutableStateOf(false) }

    val local = kind == "Local"
    val server = kind == job.serverKind
    val singletonBlocked = hasOtherLocal && local && storedKind != "Local"
    val urlMissing = server && url.isBlank()
    val modelOptional = server && job == ProviderJob.SPEECH
    val modelMissing = !local && !modelOptional && model.isBlank()
    val keyMissing = entry.optBoolean("enabled", true) && cloudCredentialsMissing(kind, url, key)
    val canSave = !urlMissing && !modelMissing && !keyMissing && !singletonBlocked && providerKindAvailable(kind, localSupported)

    /** New "Local" providers always start off: the list turns them on only with a verified model. */
    fun put(target: JSONObject): JSONObject {
        target.put("name", name.trim().ifBlank { job.autoName(kind, cloud) }).put("kind", kind).put("provider", cloud)
            .put("url", url.trim()).put("model", model.trim()).put("api_key", key.trim())
            .put("enabled", entry.optBoolean("enabled", true) && !local)
        if (local) target.put("name", MainActivity.LOCAL_ENTRY_NAME)
        if (job == ProviderJob.SPEECH) target.put("streaming", streaming)
        else {
            target.put("keep_alive", keepAlive.trim())
            if (thinking == null) target.remove("thinking") else target.put("thinking", thinking)
        }
        return target
    }
    fun draft() = put(JSONObject(entry.toString()))
    val opened = remember { draft().toString() }
    // Another destination must never receive the previous one's key.
    fun moveTo(toKind: String, toCloud: String) {
        if (toKind == kind && toCloud == cloud) return
        model = job.modelAfterChange(model, toKind, toCloud)
        kind = toKind; cloud = toCloud
        url = ""; key = ""; result = null; showErrors = false
    }

    FormPage(
        title = stringResource(when {
            !isNew -> R.string.form_title_edit
            job == ProviderJob.SPEECH -> R.string.form_title_add_stt
            else -> R.string.form_title_add_llm
        }),
        changed = draft().toString() != opened,
        onClose = onClose,
        onSave = { if (canSave) onSave(put(entry)) else showErrors = true },
    ) {
        if (storedKind != "Local") SettingsGroup {
            val kinds = availableProviderKinds(listOf("Cloud", job.serverKind, "Local"), localSupported)
            val labels = kinds.map {
                stringResource(when (it) { "Cloud" -> R.string.kind_cloud; "Local" -> R.string.kind_local; else -> R.string.kind_server })
            }
            SettingsBlock {
                ChoiceSetting(stringResource(R.string.form_kind), labels[kinds.indexOf(kind)], labels, Modifier) { moveTo(kinds[labels.indexOf(it)], cloud) }
                if (server) HelpText(stringResource(if (job == ProviderJob.SPEECH) R.string.form_kind_server_help else R.string.form_kind_server_llm_help),
                    Modifier.padding(top = 8.dp))
            }
            if (kind == "Cloud") SearchableChoiceSetting(stringResource(R.string.stt_provider), cloud, job.clouds) { moveTo(kind, it) }
        }
        SettingsGroup {
            SettingsBlock {
                if (local) {
                    HelpText(stringResource(if (singletonBlocked) R.string.local_singleton_blocked else R.string.stt_local_note))
                    if (singletonBlocked) TextButton(onClick = onClose) { Text(stringResource(R.string.local_show_existing)) }
                    return@SettingsBlock
                }
                if (server) FormField(url, { url = it; result = null }, stringResource(R.string.stt_url_server),
                    error = stringResource(R.string.provider_test_server_url_required).takeIf { urlMissing }, showErrors = showErrors,
                    placeholder = if (job == ProviderJob.SPEECH) "https://192.168.1.20:8080" else "http://192.168.1.20:11434", keyboard = KeyboardType.Uri)
                FormField(key, { key = it; result = null },
                    stringResource(if (server) R.string.form_key_optional else R.string.stt_apikey),
                    help = if (server) stringResource(R.string.form_key_optional_help) else null,
                    error = stringResource(R.string.task_api_key_required).takeIf { keyMissing }, showErrors = showErrors, secret = true)
                if (!server) TextButton(contentPadding = PaddingValues(horizontal = 0.dp),
                    onClick = { try { context.startActivity(Intent(Intent.ACTION_VIEW, apiKeyPage(cloud).toUri())) } catch (_: Exception) {} }) {
                    Text(stringResource(R.string.form_get_key, cloud))
                }
                FormField(model, { model = it; result = null }, stringResource(if (modelOptional) R.string.form_model_optional else R.string.stt_model),
                    help = stringResource(when {
                        modelOptional -> R.string.form_model_optional_help
                        !server && model == job.defaultModel(cloud) -> R.string.form_model_default
                        else -> R.string.stt_model_help
                    }),
                    error = stringResource(R.string.provider_test_model_required).takeIf { modelMissing }, showErrors = showErrors)
                Spacer(Modifier.height(8.dp))
                testRow(kind, url, model, busy, result, testAllowed(kind, url, model)) {
                    busy = true; result = null
                    test(draft()) { busy = false; result = it }
                }
            }
        }
        if (!local) SettingsGroup {
            ExpandHeader(stringResource(R.string.bubble_advanced), stringResource(R.string.form_advanced_sub), advanced, { advanced = !advanced })
            Reveal(advanced) {
                SettingsBlock {
                    FormField(name, { name = it }, stringResource(R.string.stt_name), placeholder = job.autoName(kind, cloud))
                    if (!server) FormField(url, { url = it; result = null }, stringResource(R.string.form_url_cloud), keyboard = KeyboardType.Uri)
                    if (server && job == ProviderJob.CLEANUP) FormField(keepAlive, { keepAlive = it }, stringResource(R.string.llm_keepalive),
                        help = stringResource(R.string.llm_keepalive_help))
                }
                if (server && job == ProviderJob.SPEECH) ToggleSetting(stringResource(R.string.stt_streaming), stringResource(R.string.stt_streaming_note), streaming) {
                    streaming = it; result = null
                }
                if (server && job == ProviderJob.CLEANUP) SettingsBlock {
                    val options = listOf(null, true, false)
                    val labels = listOf(R.string.llm_thinking_default, R.string.llm_thinking_on, R.string.llm_thinking_off).map { stringResource(it) }
                    ChoiceSetting(stringResource(R.string.llm_thinking), labels[options.indexOf(thinking)], labels, Modifier) { thinking = options[labels.indexOf(it)] }
                }
            }
        }
    }
}
