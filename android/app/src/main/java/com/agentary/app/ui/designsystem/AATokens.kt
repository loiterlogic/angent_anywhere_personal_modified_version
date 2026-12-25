package com.agentary.app.ui.designsystem

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.unit.dp

/**
 * Spacing and radius scale (DESIGN.md §1.4 / §1.5). Screens should reach for
 * these instead of spelling out dp values, so the rhythm stays one rhythm.
 */
object AASpace {
    val Xxs = 2.dp
    val Xs = 4.dp
    val Sm = 8.dp
    val Md = 12.dp
    val Lg = 16.dp
    val Xl = 20.dp
    val Xxl = 24.dp

    /** 主内容左右内边距 */
    val Page = 16.dp

    /** 顶栏左右内边距（配合 44dp 图标按钮） */
    val Header = 12.dp

    /** 最小触控热区 */
    val Touch = 44.dp

    /** 卡片内边距 */
    val CardInset = 16.dp

    /** 页面区块间距 */
    val SectionGap = 16.dp

    /** 卡片之间间距 */
    val CardGap = 12.dp

    /** 大面板/空态内边距 */
    val HeroInset = 18.dp
}

object AARadius {
    /** 小图标容器、代码内嵌条、小徽标 */
    val Sm = 7.dp

    /** 按钮、输入框、选择项 */
    val Md = 10.dp

    /** 卡片、确认弹窗 */
    val Lg = 16.dp

    /** 大面板、空态 */
    val Panel = 20.dp

    /** 底部抽屉顶部 */
    val Sheet = 24.dp

    /** 胶囊 */
    val Pill = 999.dp

    val Card = RoundedCornerShape(Lg)
    val PanelShape = RoundedCornerShape(Panel)
    val Control = RoundedCornerShape(Md)
    val Small = RoundedCornerShape(Sm)
    val Capsule = RoundedCornerShape(Pill)
}
