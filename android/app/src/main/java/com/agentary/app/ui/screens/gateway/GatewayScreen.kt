package com.agentary.app.ui.screens.gateway

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentary.app.api.ApiClient
import com.agentary.app.api.GatewayAccount
import com.agentary.app.api.GatewayApi
import com.agentary.app.api.GatewayConfigView
import com.agentary.app.api.GatewayProvider
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AASurfacePanel
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.BackIconButton
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.ScreenScaffold
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private val CHANNEL_TITLES = mapOf(
    "trae" to "TRAE",
    "raccoon" to "小浣熊",
    "workbuddy" to "WorkBuddy",
    "workbuddy-global" to "WorkBuddy 国际版",
    "minimax" to "MiniMax Code",
)

/** Read-only view of the desktop gateway config. No editing or request forwarding. */
@Composable
fun GatewayScreen(
    apiClient: ApiClient,
    auth: AuthSessionReader,
    onBack: () -> Unit,
) {
    val colors = LocalAAColors.current
    val api = remember(apiClient) { GatewayApi(apiClient) }
    val origin = auth.readServerUrl()
    val token = auth.readAccessToken()
    var config by remember { mutableStateOf<GatewayConfigView?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(true) }
    var reloadTick by remember { mutableIntStateOf(0) }

    BackHandler(onBack = onBack)
    LaunchedEffect(reloadTick) {
        loading = true
        error = null
        // LaunchedEffect 跑在 Main 线程，里面直接调同步 HTTP 会在 21+ 上抛
        // NetworkOnMainThreadException；IO 线程拿数据，回主线程写状态。
        val result = withContext(Dispatchers.IO) {
            runCatching { api.config(origin, token) }
        }
        result
            .onSuccess { config = it }
            .onFailure { error = it.message ?: it.javaClass.simpleName }
        loading = false
    }

    ScreenScaffold {
        LazyColumn(
            modifier = Modifier
                .fillMaxSize()
                .navigationBarsPadding(),
            contentPadding = PaddingValues(horizontal = AASpace.Page, vertical = AASpace.Md),
            verticalArrangement = Arrangement.spacedBy(AASpace.Md),
        ) {
            item("gateway-header") {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
                ) {
                    BackIconButton(onClick = onBack)
                    Text(
                        text = "模型网关",
                        style = AAText.pageTitle,
                        color = colors.ink,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        text = if (loading) "刷新中…" else "刷新",
                        style = AAText.caption,
                        color = colors.accent,
                        modifier = Modifier
                            .clickable { reloadTick += 1 }
                            .padding(horizontal = 8.dp, vertical = 6.dp),
                    )
                }
            }

            error?.let { message ->
                item("gateway-error") {
                    AASurfaceCard(modifier = Modifier.fillMaxWidth()) {
                        Text(
                            text = message,
                            style = AAText.caption,
                            color = colors.signalDanger,
                            modifier = Modifier.padding(AASpace.Md),
                        )
                    }
                }
            }

            val current = config
            if (current != null) {
                item("gateway-summary") {
                    AASurfacePanel(modifier = Modifier.fillMaxWidth()) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(AASpace.Md),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(
                                text = "只读查看（在桌面端修改）",
                                style = AAText.sectionTitle,
                                color = colors.ink,
                            )
                            Text(
                                text = "本机监听 127.0.0.1:${current.port}",
                                style = AAText.caption,
                                color = colors.muted,
                            )
                        }
                    }
                }
                items(current.providers.size, key = { current.providers[it].channel }) { index ->
                    GatewayChannelCard(current.providers[index])
                }
            }
        }
    }
}

@Composable
private fun GatewayChannelCard(provider: GatewayProvider) {
    val colors = LocalAAColors.current
    AASurfaceCard(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(AASpace.Md),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = CHANNEL_TITLES[provider.channel] ?: provider.channel,
                style = AAText.sectionTitle,
                color = colors.ink,
            )
            Text(
                text = "已启用 ${provider.enabledModels.size} 个模型",
                style = AAText.caption,
                color = colors.muted,
            )
            if (provider.enabledModels.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    provider.enabledModels.forEach { model ->
                        Text(
                            text = model,
                            style = AAText.caption,
                            color = colors.ink,
                        )
                    }
                }
            }
            if (provider.accounts.isNotEmpty()) {
                Text(
                    text = "账号（按降级顺序）",
                    style = AAText.caption,
                    color = colors.muted,
                )
                provider.accounts.forEachIndexed { index, account ->
                    GatewayAccountRow(index + 1, account)
                }
            }
        }
    }
}

@Composable
private fun GatewayAccountRow(order: Int, account: GatewayAccount) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(text = order.toString(), style = AAText.caption, color = colors.muted)
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = account.nickname.ifBlank { account.id },
                style = AAText.caption,
                color = colors.ink,
            )
            account.region?.let { region ->
                Text(text = region, style = AAText.caption, color = colors.muted)
            }
        }
        Text(
            text = when {
                account.disabled -> "已停用"
                account.cooling -> "冷却中"
                else -> "可用"
            },
            style = AAText.caption,
            color = when {
                account.disabled -> colors.muted
                account.cooling -> colors.signalWarm
                else -> colors.signalLive
            },
        )
    }
}
