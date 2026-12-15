package com.agentsanywhere.app.ui.screens.devices

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.config.AppConfig
import com.agentsanywhere.app.feature.devices.DeviceAgentOperations
import com.agentsanywhere.app.feature.devices.DevicePairingStatus
import com.agentsanywhere.app.feature.devices.DevicePairingStep
import com.agentsanywhere.app.feature.devices.DeviceSetupCredential
import com.agentsanywhere.app.feature.devices.randomPairingDeviceName
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AAToastHost
import com.agentsanywhere.app.ui.designsystem.AAToastVisuals
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.ScreenScaffold
import com.agentsanywhere.app.ui.designsystem.rememberReducedMotion
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.X
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
private fun PairingWaitingDot() {
    val colors = LocalAAColors.current
    val reduced = rememberReducedMotion()
    val transition = rememberInfiniteTransition(label = "pairing-wait")
    val pulse by transition.animateFloat(
        initialValue = 0.35f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(durationMillis = 900), RepeatMode.Reverse),
        label = "pairing-wait-pulse",
    )
    Box(
        modifier = Modifier
            .size(8.dp)
            .clip(CircleShape)
            .background(colors.signalLive.copy(alpha = if (reduced) 1f else pulse)),
    )
}

/** Desktop pairing steps presented with the Android full-screen page shell. */
@Composable
fun AddDeviceScreen(
    devices: List<AgentDevice>,
    pairingStates: Map<String, DevicePairingStatus>,
    agentOperations: DeviceAgentOperations,
    onCheckAgents: suspend () -> Result<Boolean>,
    onBack: () -> Unit,
    onComplete: () -> Unit,
    onCreateCredential: suspend (String) -> Result<DeviceSetupCredential>,
    onRenameDevice: suspend (String, String) -> Result<AgentDevice>,
    onClaimPairCode: suspend (DeviceSetupCredential, String) -> Result<AgentDevice>,
    onWaitForDevice: (String) -> Unit,
    onClearPairing: (String) -> Unit,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val uriHandler = LocalUriHandler.current
    val toastState = remember { SnackbarHostState() }
    var step by remember { mutableStateOf(DevicePairingStep.ConnectionMethod) }
    var name by rememberSaveable { mutableStateOf(randomPairingDeviceName()) }
    var credential by remember { mutableStateOf<DeviceSetupCredential?>(null) }
    var pairCode by rememberSaveable { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var waitingOnline by remember { mutableStateOf(false) }
    var createdThisFlow by remember { mutableStateOf(false) }
    var showAgentReminder by remember { mutableStateOf(false) }
    var showExitConfirmation by remember { mutableStateOf(false) }
    var setupDeviceId by remember { mutableStateOf<String?>(null) }
    var onlineSuccess by remember { mutableStateOf(false) }
    var waitingSeconds by remember { mutableIntStateOf(0) }
    val connectorId = credential?.device?.id
    fun isOnline(id: String) = pairingStates[id] == DevicePairingStatus.Online || devices.any { it.id == id && it.online }
    val online = connectorId != null && isOnline(connectorId)
    val scrollState = rememberScrollState()

    fun unfocus() {
        focus.clearFocus()
        keyboard?.hide()
    }

    fun showError(message: String) {
        scope.launch {
            toastState.currentSnackbarData?.dismiss()
            toastState.showSnackbar(AAToastVisuals(message = message, isError = true))
        }
    }

    fun leave() {
        if (busy) return
        unfocus()
        if (credential != null && createdThisFlow) showExitConfirmation = true else onBack()
    }

    fun goBack() {
        if (busy) return
        if (step == DevicePairingStep.ConnectionMethod) leave() else {
            unfocus()
            waitingOnline = false
            step = step.previous()
        }
    }

    fun showStep(next: DevicePairingStep) {
        if (busy) return
        unfocus()
        waitingOnline = false
        if (next == DevicePairingStep.Command || next == DevicePairingStep.PairCode) {
            val current = credential
            if (current == null) {
                step = DevicePairingStep.Name
                return
            }
            if (next == DevicePairingStep.Command) {
                onWaitForDevice(current.device.id)
                waitingOnline = true
            }
        }
        step = next
    }

    fun createCredential() {
        val cleanName = name.trim()
        if (busy || cleanName.isBlank()) return
        val previous = credential
        busy = true
        scope.launch {
            try {
                val prepared = when {
                    previous == null -> onCreateCredential(cleanName).getOrThrow()
                    previous.device.name == cleanName -> previous
                    else -> previous.copy(device = onRenameDevice(previous.device.id, cleanName).getOrThrow())
                }
                credential = prepared
                name = prepared.device.name
                if (previous == null) createdThisFlow = true
                unfocus()
                step = DevicePairingStep.CliMethod
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                showError(error.message ?: context.getString(R.string.device_pairing_errors_create_failed))
            } finally {
                busy = false
            }
        }
    }

    suspend fun checkAndComplete() {
        if (onCheckAgents().getOrThrow()) onComplete() else showAgentReminder = true
    }

    fun completeSetup() {
        if (busy) return
        busy = true
        scope.launch {
            try { checkAndComplete() }
            catch (error: CancellationException) { throw error }
            catch (error: Exception) { showError(error.message ?: context.getString(R.string.device_runtime_load_failed)) }
            finally { busy = false }
        }
    }

    fun claimPairCode() {
        val current = credential ?: return
        if (busy || waitingOnline || pairCode.length != 6) return
        busy = true
        unfocus()
        scope.launch {
            try {
                onClaimPairCode(current, pairCode).getOrThrow()
                // The code is consumed now; wait for the device instead of claiming again.
                onWaitForDevice(current.device.id)
                waitingOnline = true
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                showError(error.message ?: context.getString(R.string.device_pairing_errors_claim_failed))
            } finally {
                busy = false
            }
        }
    }

    LaunchedEffect(step) { scrollState.scrollTo(0) }
    LaunchedEffect(waitingOnline) {
        waitingSeconds = 0
        while (waitingOnline) {
            delay(1_000)
            waitingSeconds += 1
        }
    }
    LaunchedEffect(waitingOnline, online, connectorId) {
        if (waitingOnline && online && connectorId != null) {
            onClearPairing(connectorId)
            unfocus()
            waitingOnline = false
            // Let the user see that it worked before the Agent setup sheet takes over.
            onlineSuccess = true
            delay(1_200)
            onlineSuccess = false
            setupDeviceId = connectorId
        }
    }
    BackHandler(onBack = ::goBack)

    ScreenScaffold {
        Box(Modifier.fillMaxSize().imePadding().navigationBarsPadding().pointerInput(focus, keyboard) {
            detectTapGestures(onTap = { unfocus() })
        }) {
            Column(Modifier.widthIn(max = 640.dp).fillMaxSize().align(Alignment.TopCenter)) {
                Row(Modifier.fillMaxWidth().height(64.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                    BackIconButton(onClick = ::goBack, enabled = !busy)
                    Text(stringResource(R.string.device_setup_page_title), modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                        color = colors.ink, style = AAText.pageTitle, textAlign = TextAlign.Center)
                    if (step == DevicePairingStep.ConnectionMethod) Spacer(Modifier.size(44.dp)) else {
                        AAIconButton(
                            icon = Lucide.X,
                            contentDescription = stringResource(R.string.common_close),
                            onClick = ::leave,
                            enabled = !busy,
                            size = 44.dp,
                            iconSize = 20.dp,
                            tint = colors.muted,
                        )
                    }
                }
                val stepIndex = DevicePairingStep.entries.indexOf(step) + 1
                val stepCount = DevicePairingStep.entries.size
                Column(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = stringResource(R.string.device_pairing_step_progress, stepIndex, stepCount),
                        style = AAText.caption,
                        color = colors.faint,
                    )
                    Box(Modifier.fillMaxWidth().height(2.dp).clip(CircleShape).background(colors.subtle)) {
                        Box(
                            Modifier
                                .fillMaxWidth(stepIndex.toFloat() / stepCount)
                                .height(2.dp)
                                .clip(CircleShape)
                                .background(colors.ink),
                        )
                    }
                }
                Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(scrollState).padding(horizontal = 16.dp, vertical = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(20.dp)) {
                    key(step) {
                        DevicePairingStepContent(
                            step = step, name = name, credential = credential, code = pairCode, busy = busy || waitingOnline,
                            waitingOnline = waitingOnline,
                            onNameChange = { name = it }, onCodeChange = { pairCode = it }, onStep = ::showStep,
                            onCreate = ::createCredential, onClaim = ::claimPairCode,
                            onCopyError = { showError(context.getString(R.string.device_pairing_errors_copy_failed)) },
                        )
                    }
                }
                Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (waitingOnline) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            PairingWaitingDot()
                            Text(
                                text = stringResource(R.string.device_pairing_waiting_elapsed, waitingSeconds),
                                style = AAText.caption,
                                color = colors.muted,
                            )
                        }
                    }
                    DevicePairingStepActions(
                        step = step, name = name, code = pairCode, busy = busy || waitingOnline, onStep = ::showStep,
                        onCreate = ::createCredential, onClaim = ::claimPairCode, onComplete = ::completeSetup,
                        onDownload = {
                            runCatching { uriHandler.openUri(AppConfig.DESKTOP_DOWNLOAD_URL) }
                                .onFailure { showError(context.getString(R.string.device_pairing_open_download_failed)) }
                        },
                    )
                }
            }
            if (onlineSuccess) {
                Box(
                    modifier = Modifier.fillMaxSize().background(colors.canvas),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Box(
                            modifier = Modifier.size(48.dp).clip(CircleShape).background(colors.signalLiveSoft),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = Lucide.Check,
                                contentDescription = null,
                                tint = colors.signalLive,
                                modifier = Modifier.size(24.dp),
                            )
                        }
                        Text(
                            text = stringResource(R.string.device_pairing_device_online),
                            style = AAText.pageTitle,
                            color = colors.ink,
                        )
                    }
                }
            }
            // AAToastHost already pads 8dp, so 54dp lands the capsule 62dp from the top.
            AAToastHost(toastState, Modifier.align(Alignment.TopCenter).padding(top = 54.dp, start = 16.dp, end = 16.dp))
        }
    }

    if (showAgentReminder) {
        DeviceConfirmDialog(
            title = stringResource(R.string.agent_reminder_title),
            body = stringResource(R.string.agent_reminder_description),
            confirmLabel = stringResource(R.string.agent_reminder_add),
            dismissLabel = stringResource(R.string.agent_reminder_skip),
            onDismiss = { showAgentReminder = false; onComplete() },
            onConfirm = {
                showAgentReminder = false
                val device = devices.firstOrNull { it.id == connectorId && it.online } ?: devices.firstOrNull { it.online }
                if (device != null) setupDeviceId = device.id else onComplete()
            },
            onDismissRequest = { showAgentReminder = false },
        )
    }
    setupDeviceId?.let { id ->
        val device = devices.firstOrNull { it.id == id } ?: credential?.device?.takeIf { it.id == id }
        if (device != null) {
            DeviceAgentSetupSheet(
                devices = listOf(device.copy(online = isOnline(id))),
                operations = agentOperations,
                onCheckAgents = onCheckAgents,
                onFinish = {
                    setupDeviceId = null
                    onComplete()
                },
            )
        }
    }
    if (showExitConfirmation) {
        DeviceConfirmDialog(
            title = stringResource(R.string.device_pairing_exit_title),
            body = stringResource(
                if (waitingOnline) R.string.device_pairing_exit_waiting_description
                else R.string.device_pairing_exit_description,
                name,
            ),
            dismissLabel = stringResource(R.string.device_pairing_continue_pairing),
            confirmLabel = stringResource(R.string.device_pairing_close_anyway),
            onDismiss = { showExitConfirmation = false },
            onConfirm = {
                showExitConfirmation = false
                onBack()
            },
        )
    }
}
