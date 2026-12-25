package com.agentary.app.ui.designsystem

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.ui.unit.dp

/**
 * 44dp circular icon button with a 0.92 press scale (DESIGN.md §4.3, §6).
 * The scale is the outermost modifier, so background, border and icon move together.
 */
@Composable
fun AAIconButton(
    icon: ImageVector,
    contentDescription: String?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    size: Dp = AASpace.Touch,
    iconSize: Dp = 20.dp,
    tint: Color = LocalAAColors.current.ink,
    background: Color = Color.Transparent,
    border: Color? = null,
    interactionSource: MutableInteractionSource = remember { MutableInteractionSource() },
) {
    Box(
        modifier = modifier
            .size(size)
            .aaPressScale(interactionSource, AAMotion.PressIcon, enabled)
            .clip(CircleShape)
            .background(background)
            .then(if (border != null) Modifier.border(1.dp, border, CircleShape) else Modifier)
            .clickable(
                enabled = enabled,
                role = Role.Button,
                interactionSource = interactionSource,
                indication = null,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint.copy(alpha = if (enabled) 1f else 0.38f),
            modifier = Modifier.size(iconSize),
        )
    }
}

enum class AAButtonStyle { Primary, Secondary, Ghost, Danger }

/**
 * The one button. Primary is the monochrome CTA, Secondary is the quiet
 * alternative, Ghost is a text action, Danger is for destructive confirms.
 */
@Composable
fun AAButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    style: AAButtonStyle = AAButtonStyle.Primary,
    enabled: Boolean = true,
    loading: Boolean = false,
    icon: ImageVector? = null,
    height: Dp = 44.dp,
) {
    val colors = LocalAAColors.current
    val interactionSource = remember { MutableInteractionSource() }
    val active = enabled && !loading
    val container = when (style) {
        AAButtonStyle.Primary -> colors.accent
        AAButtonStyle.Secondary -> colors.secondaryActionSurface
        AAButtonStyle.Ghost -> Color.Transparent
        AAButtonStyle.Danger -> colors.signalDanger
    }
    val content = when (style) {
        AAButtonStyle.Primary -> colors.accentInk
        AAButtonStyle.Danger -> colors.onDanger
        AAButtonStyle.Secondary -> colors.ink
        AAButtonStyle.Ghost -> colors.muted
    }
    val shape = AARadius.Control
    Row(
        modifier = modifier
            .heightIn(min = height)
            .aaPressScale(interactionSource, AAMotion.PressCard, active)
            .graphicsLayer { alpha = if (active) 1f else 0.45f }
            .shadow(
                elevation = if (colors.isDark || style == AAButtonStyle.Ghost) 0.dp else 1.dp,
                shape = shape,
                ambientColor = colors.appShadow,
                spotColor = colors.appShadow,
            )
            .clip(shape)
            .background(container)
            .then(
                if (style == AAButtonStyle.Secondary) {
                    Modifier.border(1.dp, colors.secondaryActionBorder, shape)
                } else {
                    Modifier
                },
            )
            .clickable(
                enabled = active,
                role = Role.Button,
                interactionSource = interactionSource,
                indication = null,
                onClick = onClick,
            )
            .padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (loading) {
            CircularProgressIndicator(modifier = Modifier.size(16.dp), color = content, strokeWidth = 2.dp)
        } else if (icon != null) {
            Icon(icon, contentDescription = null, tint = content, modifier = Modifier.size(18.dp))
        }
        Text(
            text = label,
            style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
            color = content,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * 32 × 20dp track inside a 44dp touch target, spring-driven, no ripple.
 * Replaces Material's `Switch`, whose unchecked thumb and track resolve to
 * colour roles the app does not theme.
 */
@Composable
fun AASwitch(
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    contentDescription: String? = null,
) {
    val colors = LocalAAColors.current
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val trackColor by animateColorAsState(
        targetValue = if (checked) colors.runtimeSwitchCheckedTrack else colors.runtimeSwitchUncheckedTrack,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-switch-track",
    )
    val thumbColor by animateColorAsState(
        targetValue = if (checked) colors.runtimeSwitchCheckedThumb else colors.runtimeSwitchUncheckedThumb,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-switch-thumb",
    )
    val thumbOffset by animateDpAsState(
        targetValue = if (checked) 19.dp else 3.dp,
        animationSpec = aaSpec(AAMotion.snappy(Dp.VisibilityThreshold)),
        label = "aa-switch-offset",
    )
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) 0.94f else 1f,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-switch-press",
    )
    Box(
        modifier = modifier
            .defaultMinSize(minWidth = AASpace.Touch, minHeight = AASpace.Touch)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .toggleable(
                value = checked,
                enabled = enabled,
                role = Role.Switch,
                interactionSource = interactionSource,
                indication = null,
                onValueChange = onCheckedChange,
            )
            .then(
                if (contentDescription != null) {
                    Modifier.semantics { this.contentDescription = contentDescription }
                } else {
                    Modifier
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(width = 36.dp, height = 20.dp)
                .alpha(if (enabled) 1f else 0.5f)
                .clip(CircleShape)
                .background(trackColor)
                .border(1.dp, colors.border, CircleShape),
        ) {
            Box(
                modifier = Modifier
                    .offset(x = thumbOffset)
                    .padding(vertical = 3.dp)
                    .size(14.dp)
                    .clip(CircleShape)
                    .background(thumbColor),
            )
        }
    }
}

/**
 * Pill for single / multi choice. Selected is ink-filled; unselected is a
 * hairline outline. The touch target is 44dp tall whatever the visual height.
 */
@Composable
fun AAChip(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    enabled: Boolean = true,
    leadingIcon: ImageVector? = null,
    trailingIcon: ImageVector? = null,
    trailingContentDescription: String? = null,
    onTrailingClick: (() -> Unit)? = null,
    height: Dp = 36.dp,
) {
    val colors = LocalAAColors.current
    val container by animateColorAsState(
        targetValue = if (selected) colors.accentSoft else colors.surface,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-chip-container",
    )
    val content = if (selected) colors.accent else colors.inkSoft
    Box(
        modifier = modifier
            .defaultMinSize(minWidth = AASpace.Touch, minHeight = AASpace.Touch)
            .clip(CircleShape)
            .noRippleClickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .height(height)
                .clip(CircleShape)
                .background(container)
                .border(1.dp, if (selected) colors.accentBorder else colors.border, CircleShape)
                .padding(start = 12.dp, end = if (trailingIcon != null) 4.dp else 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            leadingIcon?.let {
                Icon(it, contentDescription = null, tint = content, modifier = Modifier.size(16.dp))
            }
            Text(
                text = label,
                style = AAText.secondary.copy(fontWeight = FontWeight.Medium),
                color = content.copy(alpha = if (enabled) 1f else 0.38f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (trailingIcon != null) {
                Box(
                    modifier = Modifier
                        .size(28.dp)
                        .clip(CircleShape)
                        .noRippleClickable(
                            enabled = enabled && onTrailingClick != null,
                            role = Role.Button,
                        ) { onTrailingClick?.invoke() },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        trailingIcon,
                        contentDescription = trailingContentDescription,
                        tint = content,
                        modifier = Modifier.size(14.dp),
                    )
                }
            }
        }
    }
}

/**
 * Desktop `.segmented` control: warm `surface-2` track, 3dp inset, active item
 * on an ivory pill with a light shadow. Keeps a 44dp touch target while the
 * visible track stays compact.
 */
@Composable
fun AASegmentedControl(
    options: List<String>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    fillWidth: Boolean = false,
) {
    val colors = LocalAAColors.current
    val itemShape = RoundedCornerShape(8.dp)
    Box(
        modifier = modifier.defaultMinSize(minWidth = AASpace.Touch, minHeight = AASpace.Touch),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .matchParentSize()
                .padding(vertical = 4.dp)
                .clip(RoundedCornerShape(11.dp))
                .background(colors.subtle),
        )
        Row(
            modifier = Modifier.height(AASpace.Touch).padding(horizontal = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            options.forEachIndexed { index, label ->
                val selected = index == selectedIndex
                Box(
                    modifier = Modifier
                        .then(if (fillWidth) Modifier.weight(1f) else Modifier)
                        .height(AASpace.Touch)
                        .noRippleClickable(role = Role.Tab) { onSelect(index) }
                        .padding(vertical = 4.dp, horizontal = 1.dp)
                        .clip(itemShape)
                        .then(
                            if (selected) {
                                Modifier
                                    .shadow(
                                        elevation = if (colors.isDark) 0.dp else 1.dp,
                                        shape = itemShape,
                                        ambientColor = colors.appShadow,
                                        spotColor = colors.appShadow,
                                    )
                                    .background(colors.surface)
                                    .border(1.dp, colors.border, itemShape)
                            } else {
                                Modifier
                            },
                        )
                        .padding(horizontal = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = label,
                        style = AAText.secondary.copy(
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        ),
                        color = if (selected) colors.ink else colors.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/** List row with the standard pressed wash, 10dp radius and 52dp minimum. */
@Composable
fun AAListRow(
    title: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    leadingIcon: ImageVector? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,
    selected: Boolean = false,
    danger: Boolean = false,
    enabled: Boolean = true,
    minHeight: Dp = 52.dp,
) {
    val colors = LocalAAColors.current
    val tint = if (danger) colors.signalDanger else colors.ink
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = minHeight)
            .clip(AARadius.Control)
            .background(if (selected) colors.accentSoft else Color.Transparent)
            .noRippleClickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        leadingIcon?.let {
            Icon(it, contentDescription = null, tint = tint, modifier = Modifier.size(20.dp))
        }
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(
                text = title,
                style = AAText.body.copy(fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium),
                color = tint.copy(alpha = if (enabled) 1f else 0.38f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            subtitle?.takeIf(String::isNotBlank)?.let { description ->
                Text(
                    text = description,
                    style = AAText.caption,
                    color = colors.muted.copy(alpha = if (enabled) 1f else 0.38f),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        trailing?.invoke(this)
    }
}
