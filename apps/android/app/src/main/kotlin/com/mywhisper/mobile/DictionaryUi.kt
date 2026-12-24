package com.mywhisper.mobile

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp

/** The different words of a dictation without the punctuation around them, in the order they were said. */
internal fun wordsIn(text: String): List<String> =
    text.split(Regex("\\s+")).map { it.trim { c -> !c.isLetterOrDigit() } }.filter { it.isNotEmpty() }.distinct()

/** One row of a long list that reads as a single card: only the first and last rows are rounded. */
@Composable
internal fun ListCardRow(index: Int, count: Int, onClick: () -> Unit, content: @Composable RowScope.() -> Unit) {
    val top = if (index == 0) 16.dp else 0.dp
    val bottom = if (index == count - 1) 16.dp else 0.dp
    Surface(onClick = onClick, shape = RoundedCornerShape(top, top, bottom, bottom), color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column {
            if (index > 0) HorizontalDivider(Modifier.padding(horizontal = PAGE_MARGIN), color = MaterialTheme.colorScheme.outlineVariant)
            Row(Modifier.fillMaxWidth().padding(start = PAGE_MARGIN, end = 4.dp, top = 4.dp, bottom = 4.dp).heightIn(min = 48.dp),
                verticalAlignment = androidx.compose.ui.Alignment.CenterVertically, content = content)
        }
    }
}

@Composable
internal fun SearchField(query: String, hint: String, onChange: (String) -> Unit) {
    OutlinedTextField(
        value = query, onValueChange = onChange,
        placeholder = { Text(hint) },
        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
        trailingIcon = {
            if (query.isNotEmpty()) IconButton(onClick = { onChange("") }) {
                Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.action_clear))
            }
        },
        shape = MaterialTheme.shapes.large, singleLine = true, modifier = Modifier.fillMaxWidth(),
    )
}

/**
 * Types or corrects one dictionary word. [picks] are words to start from, such as those of a dictation;
 * [taken] says whether a word is already listed.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun WordDialog(title: String, initial: String, picks: List<String>, taken: (String) -> Boolean,
                        onDismiss: () -> Unit, onSave: (String) -> Unit) {
    var word by rememberSaveable { mutableStateOf(initial) }
    val dup = word.isNotBlank() && taken(word.trim())
    val ready = word.isNotBlank() && !dup
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column {
                if (picks.isNotEmpty()) {
                    Text(stringResource(R.string.dict_add_from_history_help))
                    FlowRow(Modifier.padding(vertical = 8.dp).heightIn(max = 200.dp).verticalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        picks.forEach { SuggestionChip(onClick = { word = it }, label = { Text(it) }) }
                    }
                }
                OutlinedTextField(
                    value = word, onValueChange = { word = it }, singleLine = true,
                    label = { Text(stringResource(R.string.dict_word_label)) },
                    isError = dup,
                    supportingText = if (dup) { { Text(stringResource(R.string.dict_dup)) } } else null,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { if (ready) onSave(word.trim()) }),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { onSave(word.trim()) }, enabled = ready) { Text(stringResource(R.string.action_save)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) } },
    )
}
