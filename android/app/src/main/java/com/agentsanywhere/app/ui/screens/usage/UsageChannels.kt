package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageChannel
import com.agentsanywhere.app.api.UsageGroup
import com.agentsanywhere.app.api.UsageSettings
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetItem
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.screens.devices.DeviceConfirmDialog

@Composable
internal fun UsageChannels(
    settings: UsageSettings, onClose: () -> Unit, onBack: () -> Unit, busy: Boolean, error: Boolean,
    onSaveChannel: (UsageChannel, () -> Unit) -> Unit, onSaveGroup: (UsageGroup, () -> Unit) -> Unit,
) {
    var editor by rememberSaveable { mutableStateOf<String?>(null) }
    var selectedKey by rememberSaveable { mutableStateOf<String?>(null) }
    var showDeleted by rememberSaveable { mutableStateOf(false) }
    val backToList = { editor = null; selectedKey = null }
    val mode = editor
    if (mode != null) {
        val channel = settings.channels.firstOrNull { mode == "channel" && it.key == selectedKey }
        val group = settings.groups.firstOrNull { mode == "group" && it.key == selectedKey }
        ChannelEditor(
            mode == "group", selectedKey, channel, group, settings, onClose, backToList, busy, error,
            onSaveChannel = { onSaveChannel(it, backToList) }, onSaveGroup = { onSaveGroup(it, backToList) },
        )
    } else AABottomSheet(stringResource(R.string.usage_channel_management), onClose, onBack = onBack) {
        UsageHint(stringResource(R.string.usage_channel_hint))
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            UsageHeading(stringResource(R.string.usage_channels), Modifier.weight(1f))
            UsageButton(
                label = stringResource(R.string.usage_add_channel),
                onClick = { editor = "channel" },
                style = AAButtonStyle.Ghost,
            )
        }
        settings.channels.filter { showDeleted || !it.deleted }.sortedBy { it.key }.forEach { channel ->
            AABottomSheetItem(channel.key, { selectedKey = channel.key; editor = "channel" }, showChevron = true,
                supportingText = if (channel.deleted) stringResource(R.string.usage_marked_deleted) else channel.group)
        }
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            UsageHeading(stringResource(R.string.usage_groups), Modifier.weight(1f))
            UsageButton(
                label = stringResource(R.string.usage_add_group),
                onClick = { editor = "group" },
                style = AAButtonStyle.Ghost,
            )
        }
        settings.groups.filter { showDeleted || !it.deleted }.sortedBy { it.key }.forEach { group ->
            AABottomSheetItem(group.key, { selectedKey = group.key; editor = "group" }, showChevron = true,
                supportingText = if (group.deleted) stringResource(R.string.usage_marked_deleted) else null)
        }
        if (settings.channels.any { it.deleted } || settings.groups.any { it.deleted }) {
            UsageSwitch(stringResource(R.string.usage_show_deleted), showDeleted, onChange = { showDeleted = it })
        }
    }
}

@Composable
private fun ChannelEditor(
    editingGroup: Boolean, savedKey: String?, channel: UsageChannel?, group: UsageGroup?, settings: UsageSettings,
    onClose: () -> Unit, onBack: () -> Unit, busy: Boolean, error: Boolean,
    onSaveChannel: (UsageChannel) -> Unit, onSaveGroup: (UsageGroup) -> Unit,
) {
    var name by rememberSaveable(savedKey) { mutableStateOf(savedKey.orEmpty()) }
    var groupKey by rememberSaveable(savedKey) { mutableStateOf(channel?.group) }
    var confirmDelete by rememberSaveable { mutableStateOf(false) }
    val deleted = channel?.deleted ?: group?.deleted ?: false
    val groupAvailable = groupKey == null || settings.groups.any { it.key == groupKey && !it.deleted }
    val duplicates = if (editingGroup) settings.groups.map { it.key } else settings.channels.map { it.key }
    val key = name.trim()
    val valid = usageKey(key) && (savedKey != null || key !in duplicates) && (editingGroup || groupAvailable)
    fun save(markDeleted: Boolean) {
        if (editingGroup) onSaveGroup(UsageGroup(key, markDeleted))
        else onSaveChannel(UsageChannel(key, groupKey, markDeleted))
    }

    AABottomSheet(savedKey ?: stringResource(if (editingGroup) R.string.usage_add_group else R.string.usage_add_channel),
        onClose, dismissEnabled = !busy, onBack = onBack) {
        if (savedKey == null) {
            AATextField(
                value = name,
                onValueChange = { name = it },
                label = stringResource(R.string.usage_name),
            )
        }
        if (!editingGroup) {
            UsageHeading(stringResource(R.string.usage_groups))
            AABottomSheetItem(stringResource(R.string.usage_no_group), { groupKey = null }, selected = groupKey == null)
            if (!groupAvailable) UsageHint(stringResource(R.string.usage_group_unavailable), error = true)
            settings.groups.filterNot { it.deleted }.forEach { item ->
                AABottomSheetItem(item.key, { groupKey = item.key }, selected = groupKey == item.key)
            }
        }
        if (error) UsageHint(stringResource(R.string.usage_save_error), error = true)
        if (name.isNotBlank() && !usageKey(key) || savedKey == null && key in duplicates) {
            UsageHint(stringResource(R.string.usage_name_invalid), error = true)
        }
        UsageButton(
            label = stringResource(if (deleted) R.string.usage_restore else R.string.common_save),
            onClick = { save(false) },
            enabled = valid && !busy,
        )
        if (savedKey != null && !deleted) {
            AABottomSheetItem(stringResource(R.string.common_delete), { confirmDelete = true }, danger = true, enabled = !busy)
        }
    }
    if (confirmDelete) DeviceConfirmDialog(
        title = stringResource(R.string.usage_delete_named, key), body = stringResource(R.string.usage_delete_hint),
        confirmLabel = stringResource(R.string.common_delete), danger = true, busy = busy,
        errorMessage = if (error) stringResource(R.string.usage_save_error) else null,
        onDismiss = { confirmDelete = false }, onConfirm = { save(true) },
    )
}
