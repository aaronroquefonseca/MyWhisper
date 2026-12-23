package com.mywhisper.mobile

import android.content.SharedPreferences
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.graphics.Color
import androidx.core.content.edit
import androidx.compose.ui.platform.LocalView
import androidx.core.view.HapticFeedbackConstantsCompat
import androidx.core.view.ViewCompat
import kotlin.math.roundToInt

/** The size and idle groups. [split]: these are one screen's own settings, so shared ones (opacity) stay out and the shrink delay comes in. */
@Composable
internal fun BubbleAppearanceSettings(prefs: SharedPreferences, grip: Boolean, split: Boolean, key: (String) -> String, refresh: () -> Unit) {
    val hapticView = LocalView.current
    val sizeKey = key("float_size")
    var size by remember(sizeKey) { mutableIntStateOf(prefs.getInt(sizeKey, 2).takeIf { it in 0..4 } ?: 2) }
    // Stored choice survives Grab point; only the effective choice changes while it is on.
    val stored by rememberIdleBehavior(prefs, key)
    val extraSmall by rememberExtraSmall(prefs, key)
    val uniform by rememberUniformShape(prefs)
    val behavior = BubbleAppearance.effective(stored, grip, extraSmall)
    val idleDelay by rememberIdleDelay(prefs, key)
    var previewOpacity by remember { mutableIntStateOf(prefs.getInt("float_opacity", 65)) }
    DisposableEffect(prefs) {
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { changed, key ->
            if (key == "float_opacity") previewOpacity = changed.getInt(key, 65)
        }
        prefs.registerOnSharedPreferenceChangeListener(listener)
        onDispose { prefs.unregisterOnSharedPreferenceChangeListener(listener) }
    }
    val searchKey = key("float_shrink_search")
    var search by remember(searchKey) { mutableStateOf(prefs.getBoolean(searchKey, false)) }
    SettingsGroup(stringResource(R.string.new_appearance)) {
        SettingsBlock {
            FloatingButtonPreview(BubbleAppearance.buttonSize(size, extraSmall), stored, grip, extraSmall, uniform, previewOpacity, idleDelay)
            Spacer(Modifier.height(16.dp))
            val sizes = listOf(R.string.bubble_xs, R.string.bubble_s, R.string.bubble_m, R.string.bubble_l, R.string.bubble_xl)
            val sizeLabel = stringResource(R.string.bubble_size)
            val selectedSize = stringResource(sizes[size])
            SliderLabel(sizeLabel, selectedSize, enabled = !extraSmall)
            Slider(value = size.toFloat(), valueRange = 0f..4f, steps = 3, enabled = !extraSmall,
                onValueChange = {
                    val next = it.roundToInt().coerceIn(0, 4)
                    if (next != size) {
                        size = next
                        ViewCompat.performHapticFeedback(hapticView, HapticFeedbackConstantsCompat.SEGMENT_TICK)
                    }
                },
                onValueChangeFinished = { prefs.edit { putInt(sizeKey, size) }; refresh() },
                modifier = Modifier.fillMaxWidth().semantics { contentDescription = sizeLabel; stateDescription = selectedSize })
            // Same slot either way so the layout does not jump when Extra small flips.
            StableText(listOf(stringResource(R.string.bubble_default_size), stringResource(R.string.bubble_extra_small_size_paused)),
                if (extraSmall) 1 else 0, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        ToggleSetting(stringResource(R.string.bubble_extra_small), stringResource(R.string.bubble_extra_small_sub), extraSmall) {
            // Size and Shrink smaller stay stored; they come back when Extra small turns off.
            prefs.edit { putBoolean(key("float_extra_small"), it) }
            refresh()
        }
        if (!split) SettingsBlock { OpacitySetting(prefs, refresh) }
    }
    SettingsGroup(stringResource(R.string.bubble_idle)) {
        val choices = listOf(
            Triple(BubbleAppearance.IdleBehavior.FULL, R.string.bubble_tile_keep, R.string.bubble_tile_no_shrink),
            Triple(BubbleAppearance.IdleBehavior.SMALL_AFTER_DELAY, R.string.bubble_tile_small, R.string.bubble_tile_after),
            Triple(BubbleAppearance.IdleBehavior.DOT_AFTER_DELAY, R.string.bubble_tile_dot, R.string.bubble_tile_after),
            Triple(BubbleAppearance.IdleBehavior.ALWAYS_DOT, R.string.bubble_tile_start_dot, R.string.bubble_tile_immediate),
        )
        SettingsBlock {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                choices.chunked(2).forEach { pair ->
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        pair.forEach { (value, title, timing) ->
                            val enabled = BubbleAppearance.effective(value, grip, extraSmall) == value
                            val selected = behavior == value
                            Surface(Modifier.weight(1f).selectable(selected, enabled = enabled, role = Role.RadioButton, onClick = {
                                prefs.edit { putString(key("float_idle_style"), value.key); remove("float_shrink_always") }
                                refresh()
                            }), shape = RoundedCornerShape(16.dp),
                                color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface,
                                border = BorderStroke(if (selected) 2.dp else 1.dp, if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant)) {
                                Column(Modifier.padding(12.dp).heightIn(min = 100.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Row(Modifier.height(28.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                        // Extra small starts from the small circle, so the tiles show that.
                                        if (value != BubbleAppearance.IdleBehavior.ALWAYS_DOT) AppearanceMark(if (extraSmall) 19 else 28)
                                        if (value.usesDelay) Text("→", color = MaterialTheme.colorScheme.onSurfaceVariant)
                                        if (value != BubbleAppearance.IdleBehavior.FULL) AppearanceMark(if (value.usesDot) 8 else 19)
                                    }
                                    val textColor = MaterialTheme.colorScheme.onSurface.copy(alpha = if (enabled) 1f else 0.38f)
                                    Text(stringResource(title), color = textColor, style = MaterialTheme.typography.bodyMedium)
                                    Text(if (value.usesDelay) stringResource(timing, BubbleAppearance.seconds(idleDelay)) else stringResource(timing), color = textColor, style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.height(8.dp))
            Reveal(grip) { HelpText(stringResource(R.string.bubble_dot_grip), Modifier.padding(bottom = 8.dp)) }
            Reveal(extraSmall) { HelpText(stringResource(R.string.bubble_small_extra_small), Modifier.padding(bottom = 8.dp)) }
            Reveal(behavior == BubbleAppearance.IdleBehavior.ALWAYS_DOT) { HelpText(stringResource(R.string.bubble_always_dot_help), Modifier.padding(bottom = 8.dp)) }
            HelpText(stringResource(R.string.bubble_dot_help))
        }
        // Always shown so the layout never jumps; greyed out (value kept) when the idle choice has no delay.
        ToggleSetting(stringResource(R.string.bubble_search), null, search, enabled = behavior.usesDelay) {
            search = it; prefs.edit { putBoolean(searchKey, it) }; refresh()
        }
        if (split) SettingsBlock { IdleDelaySetting(prefs, grip, key, refresh) }
    }
}

@Composable
private fun rememberIdleBehavior(prefs: SharedPreferences, key: (String) -> String): State<BubbleAppearance.IdleBehavior> =
    rememberPref(prefs, key("float_idle_style")) { prefs, k -> BubbleAppearance.idleBehavior(prefs.getString(k, "full")) }

@Composable
private fun rememberExtraSmall(prefs: SharedPreferences, key: (String) -> String): State<Boolean> =
    rememberPref(prefs, key("float_extra_small")) { prefs, k -> prefs.getBoolean(k, false) }

@Composable
private fun rememberUniformShape(prefs: SharedPreferences): State<Boolean> =
    rememberPref(prefs, "float_shape") { prefs, k -> BubbleAppearance.uniformShape(prefs.getString(k, null)) }

/** Shared by both screens of a foldable. */
@Composable
internal fun OpacitySetting(prefs: SharedPreferences, refresh: () -> Unit) {
    var opacity by remember { mutableIntStateOf(prefs.getInt("float_opacity", 65).coerceIn(30, 100)) }
    val label = stringResource(R.string.setup_float_opacity)
    SliderLabel(label, "$opacity%")
    Slider(
        value = opacity.toFloat(),
        onValueChange = { opacity = it.roundToInt() },
        valueRange = 30f..100f,
        modifier = Modifier.semantics { contentDescription = label; stateDescription = "$opacity%" },
        onValueChangeFinished = { prefs.edit { putInt("float_opacity", opacity) }; refresh() },
    )
}

/** Advanced: adaptive corners (fixed radius, rounder when smaller) or one uniform shape at every size. */
@Composable
internal fun ButtonShapeSetting(prefs: SharedPreferences, refresh: () -> Unit) {
    val uniform by rememberUniformShape(prefs)
    val adaptiveLabel = stringResource(R.string.bubble_shape_adaptive)
    val uniformLabel = stringResource(R.string.bubble_shape_uniform)
    ChoiceSetting(stringResource(R.string.bubble_shape), if (uniform) uniformLabel else adaptiveLabel, listOf(adaptiveLabel, uniformLabel), Modifier) { picked ->
        prefs.edit { putString("float_shape", if (picked == uniformLabel) "uniform" else "adaptive") }
        refresh()
    }
    StableText(listOf(stringResource(R.string.bubble_shape_adaptive_sub), stringResource(R.string.bubble_shape_uniform_sub)), if (uniform) 1 else 0,
        Modifier.padding(top = 8.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun rememberIdleDelay(prefs: SharedPreferences, key: (String) -> String): State<Int> =
    rememberPref(prefs, key("float_idle_delay")) { prefs, k -> BubbleAppearance.idleDelayMs(prefs.getInt(k, BubbleAppearance.IDLE_DELAY_DEFAULT_MS)) }

@Composable
private fun <T> rememberPref(prefs: SharedPreferences, key: String, read: (SharedPreferences, String) -> T): State<T> {
    val state = remember(prefs, key) { mutableStateOf(read(prefs, key)) }
    DisposableEffect(prefs, key) {
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { changed, changedKey -> if (changedKey == key) state.value = read(changed, key) }
        prefs.registerOnSharedPreferenceChangeListener(listener)
        onDispose { prefs.unregisterOnSharedPreferenceChangeListener(listener) }
    }
    return state
}

/** Advanced: how long the button stays full size before shrinking. Greyed out when no idle choice uses it. */
@Composable
internal fun IdleDelaySetting(prefs: SharedPreferences, grip: Boolean, key: (String) -> String = { it }, refresh: () -> Unit) {
    val hapticView = LocalView.current
    val behavior = BubbleAppearance.effective(rememberIdleBehavior(prefs, key).value, grip, rememberExtraSmall(prefs, key).value)
    val stored by rememberIdleDelay(prefs, key)
    var delayMs by remember(stored) { mutableIntStateOf(stored) }
    val options = BubbleAppearance.idleDelayOptionsMs
    val enabled = behavior.usesDelay
    val label = stringResource(R.string.bubble_idle_delay)
    val value = stringResource(R.string.bubble_idle_delay_value, BubbleAppearance.seconds(delayMs))
    SliderLabel(label, value, enabled)
    Slider(value = options.indexOf(delayMs).coerceAtLeast(0).toFloat(), valueRange = 0f..options.lastIndex.toFloat(),
        steps = options.size - 2, enabled = enabled,
        onValueChange = {
            val next = options[it.roundToInt().coerceIn(options.indices)]
            if (next != delayMs) {
                delayMs = next
                ViewCompat.performHapticFeedback(hapticView, HapticFeedbackConstantsCompat.SEGMENT_TICK)
            }
        },
        onValueChangeFinished = { prefs.edit { putInt(key("float_idle_delay"), delayMs) }; refresh() },
        modifier = Modifier.fillMaxWidth().semantics { contentDescription = label; stateDescription = value })
    StableText(listOf(stringResource(R.string.bubble_idle_delay_sub), stringResource(R.string.bubble_idle_delay_off)), if (enabled) 0 else 1,
        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun AppearanceMark(size: Int) {
    Surface(Modifier.size(size.dp), shape = RoundedCornerShape(minOf(9, size / 2).dp), color = Color.White,
        border = BorderStroke(1.dp, Color.Black)) {
        if (size > 8) Icon(painterResource(R.drawable.ic_stat_sync), null, Modifier.padding((size * 0.2f).dp), tint = Color.Black)
    }
}

/** Foldables only (#113): opt-in separate settings per screen; turning it off confirms first. */
@Composable
internal fun SplitScreensSetting(split: Boolean, onChange: (Boolean) -> Unit) {
    var confirmOff by remember { mutableStateOf(false) }
    ToggleSetting(stringResource(R.string.fold_split), stringResource(R.string.fold_split_sub), split) {
        if (it) onChange(true) else confirmOff = true
    }
    if (confirmOff) AlertDialog(
        onDismissRequest = { confirmOff = false },
        title = { Text(stringResource(R.string.fold_split_off_title)) },
        text = { Text(stringResource(R.string.fold_split_off_body)) },
        confirmButton = { TextButton(onClick = { confirmOff = false; onChange(false) }) { Text(stringResource(R.string.fold_split_off_confirm)) } },
        dismissButton = { TextButton(onClick = { confirmOff = false }) { Text(stringResource(android.R.string.cancel)) } },
    )
}

/** Per-screen position: placed by dragging on that screen; reset puts it back to the default spot. */
@Composable
internal fun PositionSetting(prefs: SharedPreferences, key: (String) -> String, refresh: () -> Unit) {
    HelpText(stringResource(R.string.fold_position_here), Modifier.padding(bottom = 8.dp))
    OutlinedButton(onClick = {
        prefs.edit { remove(key("float_x")); remove(key("float_y")) }
        refresh()
    }) { Text(stringResource(R.string.fold_position_reset)) }
}
