package com.mywhisper.mobile

import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalView
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.core.view.HapticFeedbackConstantsCompat
import androidx.core.view.ViewCompat
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import kotlin.math.roundToInt
import androidx.compose.ui.unit.dp

/** Space between the screen edge and the cards, and between a card's edge and its text. */
internal val PAGE_MARGIN = 16.dp

/** A scrolling page of [SettingsGroup]s. */
@Composable
internal fun TaskPage(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState())
            .padding(start = PAGE_MARGIN, end = PAGE_MARGIN, top = 8.dp, bottom = 24.dp),
        content = content,
    )
}

/**
 * One card with its heading above it, lined up with the text inside. Rows ([DestinationRow],
 * [ToggleSetting]) go straight in and reach the card's edges; anything else goes in a [SettingsBlock].
 */
@Composable
internal fun SettingsGroup(title: String? = null, help: String? = null, content: @Composable ColumnScope.() -> Unit) {
    if (title == null) Spacer(Modifier.height(12.dp))
    else Text(title, Modifier.padding(start = PAGE_MARGIN, end = PAGE_MARGIN, top = 20.dp, bottom = 8.dp).semantics { heading() },
        style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    SettingsCard {
        if (help != null) HelpText(help, Modifier.padding(start = PAGE_MARGIN, end = PAGE_MARGIN, top = 12.dp, bottom = 4.dp))
        content()
    }
}

@Composable
internal fun SettingsCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(modifier, shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column(Modifier.fillMaxWidth(), content = content)
    }
}

/** Sliders, choices, text and buttons inside a [SettingsGroup], lined up with its rows. */
@Composable
internal fun SettingsBlock(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = PAGE_MARGIN, vertical = 12.dp), content = content)
}

/** The one way to add something to a list. */
@Composable
internal fun AddButton(label: String, onClick: () -> Unit) {
    FilledTonalButton(onClick = onClick, contentPadding = ButtonDefaults.ButtonWithIconContentPadding) {
        Icon(Icons.Filled.Add, contentDescription = null, Modifier.size(ButtonDefaults.IconSize))
        Spacer(Modifier.width(ButtonDefaults.IconSpacing))
        Text(label)
    }
}

/** Explains a setting or a group. */
@Composable
internal fun HelpText(text: String, modifier: Modifier = Modifier) {
    Text(text, modifier, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
internal fun DestinationRow(title: String, summary: String, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(summary) },
        trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
        colors = ListItemDefaults.colors(containerColor = androidx.compose.ui.graphics.Color.Transparent),
        modifier = Modifier.clickable(role = Role.Button, onClick = onClick),
    )
}

/** Keyboard setup and notification permission are intentionally optional. */
internal data class BubbleSetupState(
    val microphone: Boolean,
    val overlay: Boolean,
    val dictationService: Boolean,
    val speech: Boolean,
) {
    enum class Step { MICROPHONE, OVERLAY, DICTATION_SERVICE, SPEECH, COMPLETE }
    val next: Step get() = when {
        !microphone -> Step.MICROPHONE
        !overlay -> Step.OVERLAY
        !dictationService -> Step.DICTATION_SERVICE
        !speech -> Step.SPEECH
        else -> Step.COMPLETE
    }
    val completed: Int get() = listOf(microphone, overlay, dictationService, speech).count { it }
}

/** Default cloud endpoints require credentials; custom endpoints may be keyless. */
internal fun cloudCredentialsMissing(kind: String, url: String, apiKey: String): Boolean =
    kind == "Cloud" && url.isBlank() && apiKey.isBlank()

internal fun providerKindAvailable(kind: String, localSupported: Boolean): Boolean = kind != "Local" || localSupported

internal fun availableProviderKinds(kinds: List<String>, localSupported: Boolean): List<String> =
    kinds.filter { providerKindAvailable(it, localSupported) }

@Composable
internal fun LocalUnavailableNote() {
    SettingsGroup(stringResource(R.string.stt_models_title)) {
        SettingsBlock { HelpText(stringResource(localUnavailableRes())) }
    }
}

/** Long lists stay inside a bounded, searchable dialog, clear of system bars. */
@Composable
internal fun SearchableChoiceSetting(label: String, value: String, options: List<String>, onPick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    DestinationRow(label, value) { query = ""; open = true }
    if (open) {
        val maxHeight = (LocalConfiguration.current.screenHeightDp * 0.40f).dp.coerceAtMost(320.dp)
        AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(label) },
            text = {
                Column(Modifier.fillMaxWidth()) {
                    if (options.size > 8) {
                        OutlinedTextField(query, { query = it }, singleLine = true,
                            label = { Text(stringResource(R.string.ux_search_options)) }, modifier = Modifier.fillMaxWidth())
                        Spacer(Modifier.height(8.dp))
                    }
                    val filtered = options.filter { it.contains(query.trim(), ignoreCase = true) }
                    val listState = rememberLazyListState()
                    LaunchedEffect(query) {
                        listState.scrollToItem(if (query.isBlank()) options.indexOf(value).coerceAtLeast(0) else 0)
                    }
                    LazyColumn(Modifier.fillMaxWidth().heightIn(max = maxHeight).selectableGroup(), state = listState) {
                        if (filtered.isEmpty()) item { Text(stringResource(R.string.ux_no_matches), Modifier.padding(vertical = 16.dp)) }
                        items(filtered) { option ->
                            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp)
                                .selectable(value == option, role = Role.RadioButton, onClick = { open = false; onPick(option) })
                                .padding(vertical = 8.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                                RadioButton(selected = value == option, onClick = null)
                                Spacer(Modifier.width(8.dp))
                                Text(option, style = MaterialTheme.typography.bodyLarge)
                            }
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton(onClick = { open = false }) { Text(stringResource(android.R.string.cancel)) } },
        )
    }
}

/**
 * Copy that swaps with a setting: every variant is laid out in the same slot and only [selected] shows,
 * so the slot keeps the tallest variant's height and nothing below it jumps.
 */
@Composable
internal fun StableText(variants: List<String>, selected: Int, modifier: Modifier = Modifier,
                        style: TextStyle = LocalTextStyle.current, color: Color = Color.Unspecified) {
    Box(modifier.fillMaxWidth()) {
        variants.forEachIndexed { index, text ->
            val shown = index == selected
            Text(text, Modifier.graphicsLayer { alpha = if (shown) 1f else 0f }
                .then(if (shown) Modifier else Modifier.clearAndSetSemantics {}), style = style, color = color)
        }
    }
}

/** Content that comes and goes with a setting expands and fades instead of popping in. */
@Composable
internal fun Reveal(visible: Boolean, content: @Composable ColumnScope.() -> Unit) {
    AnimatedVisibility(visible, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) {
        Column(content = content)
    }
}

/** Use Android's semantic effects and compatibility fallback, respecting system settings. */
@Composable
internal fun FeedbackSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val view = LocalView.current
    Switch(
        checked = checked,
        modifier = modifier,
        enabled = enabled,
        onCheckedChange = onCheckedChange?.let { change ->
            { next ->
                if (next != checked) {
                    ViewCompat.performHapticFeedback(view, if (next) HapticFeedbackConstantsCompat.TOGGLE_ON else HapticFeedbackConstantsCompat.TOGGLE_OFF)
                    change(next)
                }
            }
        },
    )
}

/** Exclusive options use segmented buttons when they fit, radio choices otherwise. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChoiceSetting(label: String, value: String, options: List<String>,
                           modifier: Modifier = Modifier.padding(vertical = 8.dp), onPick: (String) -> Unit) {
    val view = LocalView.current
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val labelStyle = MaterialTheme.typography.labelLarge
    var dialogOpen by remember { mutableStateOf(false) }
    fun select(option: String) {
        if (option != value) {
            ViewCompat.performHapticFeedback(view, HapticFeedbackConstantsCompat.SEGMENT_TICK)
            onPick(option)
        }
        dialogOpen = false
    }
    if (options.size > 3) {
        DestinationRow(label, value) { dialogOpen = true }
        if (dialogOpen) {
            AlertDialog(
                onDismissRequest = { dialogOpen = false },
                title = { Text(label) },
                text = { Column(Modifier.verticalScroll(rememberScrollState())) { RadioChoices(value, options, ::select) } },
                confirmButton = {},
                dismissButton = { TextButton(onClick = { dialogOpen = false }) { Text(stringResource(android.R.string.cancel)) } },
            )
        }
    } else {
        Column(modifier.fillMaxWidth()) {
            Text(label, style = MaterialTheme.typography.bodyLarge)
            Spacer(Modifier.height(8.dp))
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val widest = options.maxOfOrNull { measurer.measure(AnnotatedString(it), style = labelStyle).size.width } ?: 0
                val fits = with(density) { (widest + 56.dp.toPx()) * options.size <= maxWidth.toPx() }
                if (fits) {
                    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                        options.forEachIndexed { index, option ->
                            SegmentedButton(
                                selected = option == value,
                                onClick = { select(option) },
                                shape = SegmentedButtonDefaults.itemShape(index, options.size),
                                colors = SegmentedButtonDefaults.colors(
                                    activeContainerColor = MaterialTheme.colorScheme.primary,
                                    activeContentColor = MaterialTheme.colorScheme.onPrimary,
                                    activeBorderColor = MaterialTheme.colorScheme.primary,
                                ),
                                label = { Text(option) },
                            )
                        }
                    }
                } else {
                    RadioChoices(value, options, ::select)
                }
            }
        }
    }
}

@Composable
private fun RadioChoices(value: String, options: List<String>, onSelect: (String) -> Unit) {
    Column(Modifier.fillMaxWidth().selectableGroup()) {
        options.forEach { option ->
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp)
                    .selectable(selected = value == option, role = Role.RadioButton, onClick = { onSelect(option) })
                    .padding(vertical = 4.dp),
                verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
            ) {
                RadioButton(selected = value == option, onClick = null)
                Spacer(Modifier.width(8.dp))
                Text(option, style = MaterialTheme.typography.bodyLarge)
            }
        }
    }
}

/** A switch setting is a single accessible, tappable row. */
@Composable
internal fun ToggleSetting(title: String, summary: String?, checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    val view = LocalView.current
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = summary?.let { { Text(it) } },
        trailingContent = { Switch(checked = checked, onCheckedChange = null, enabled = enabled) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent,
            headlineColor = MaterialTheme.colorScheme.onSurface.copy(alpha = if (enabled) 1f else 0.38f)),
        modifier = Modifier.toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = { next ->
            if (next != checked) {
                ViewCompat.performHapticFeedback(view, if (next) HapticFeedbackConstantsCompat.TOGGLE_ON else HapticFeedbackConstantsCompat.TOGGLE_OFF)
                onChange(next)
            }
        }),
    )
}

/** Selected filters use the same system-primary highlight as switches and sliders. */
@Composable
internal fun primaryFilterChipColors() = FilterChipDefaults.filterChipColors(
    selectedContainerColor = MaterialTheme.colorScheme.primary,
    selectedLabelColor = MaterialTheme.colorScheme.onPrimary,
    selectedLeadingIconColor = MaterialTheme.colorScheme.onPrimary,
    selectedTrailingIconColor = MaterialTheme.colorScheme.onPrimary,
)

/** API key / bearer token input, masked by default with an eye toggle so the value can be checked or copied. */
@Composable
internal fun ApiKeyField(
    value: String,
    onValueChange: (String) -> Unit,
    isError: Boolean = false,
    errorText: String? = null,
) {
    var shown by rememberSaveable { mutableStateOf(false) }
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(stringResource(R.string.stt_apikey)) },
        singleLine = true,
        isError = isError,
        supportingText = if (isError && errorText != null) ({ Text(errorText) }) else null,
        visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
        trailingIcon = {
            IconButton(onClick = { shown = !shown }) {
                Icon(
                    painterResource(if (shown) R.drawable.ic_visibility_off else R.drawable.ic_visibility),
                    contentDescription = stringResource(if (shown) R.string.stt_apikey_hide else R.string.stt_apikey_show),
                )
            }
        },
        modifier = Modifier.fillMaxWidth(),
    )
}

/** A slider's name with its current value on the right. */
@Composable
internal fun SliderLabel(label: String, value: String, enabled: Boolean = true) {
    val alpha = if (enabled) 1f else 0.38f
    Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurface.copy(alpha = alpha))
        Text(value, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.primary.copy(alpha = alpha))
    }
}

/**
 * A few discrete values on a slider: shows the picked value live, saves once on
 * release (no Save button), and greys out with its value kept when [enabled] is false.
 */
@Composable
internal fun <T> OptionSlider(
    label: String,
    options: List<T>,
    selected: T,
    valueText: (T) -> String,
    help: String,
    enabled: Boolean = true,
    onPick: (T) -> Unit,
) {
    val view = LocalView.current
    var index by remember(selected) { mutableIntStateOf(options.indexOf(selected).coerceAtLeast(0)) }
    val value = valueText(options[index])
    SliderLabel(label, value, enabled)
    Slider(
        value = index.toFloat(),
        valueRange = 0f..options.lastIndex.toFloat(),
        steps = options.size - 2,
        enabled = enabled,
        onValueChange = {
            val next = it.roundToInt().coerceIn(options.indices)
            if (next != index) {
                index = next
                ViewCompat.performHapticFeedback(view, HapticFeedbackConstantsCompat.SEGMENT_TICK)
            }
        },
        onValueChangeFinished = { if (options[index] != selected) onPick(options[index]) },
        modifier = Modifier.fillMaxWidth().semantics { contentDescription = label; stateDescription = value },
    )
    HelpText(help)
}
