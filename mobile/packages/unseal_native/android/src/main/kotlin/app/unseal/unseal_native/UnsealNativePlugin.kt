package app.unseal.unseal_native

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import androidx.core.content.edit
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import app.unseal.kit.AppController
import app.unseal.kit.AppController.Flow
import app.unseal.kit.AppController.PairUI
import app.unseal.kit.PairingRecord
import app.unseal.kit.PairingSession.Known
import app.unseal.kit.PairingStore
import app.unseal.kit.PendingItem
import io.flutter.embedding.engine.plugins.FlutterPlugin
import io.flutter.embedding.engine.plugins.activity.ActivityAware
import io.flutter.embedding.engine.plugins.activity.ActivityPluginBinding
import io.flutter.plugin.common.PluginRegistry
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/** Connects the app state to Dart. Decides nothing itself: [AppController] does. */
class UnsealNativePlugin : FlutterPlugin, ActivityAware, DefaultLifecycleObserver, PluginRegistry.RequestPermissionsResultListener {
    private var host: HostApi? = null
    private var scope: CoroutineScope? = null
    private var binding: ActivityPluginBinding? = null
    private var cameraAnswer: ((Boolean) -> Unit)? = null

    override fun onAttachedToEngine(engine: FlutterPlugin.FlutterPluginBinding) {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main).also { scope = it }
        val activity = { binding?.activity }
        val host = HostApi(engine.applicationContext, scope, UnsealFlutterApi(engine.binaryMessenger), activity).also { host = it }
        UnsealHostApi.setUp(engine.binaryMessenger, host)
        PlatformUiApi.setUp(engine.binaryMessenger, PlatformUi(engine.applicationContext, activity))
        engine.platformViewRegistry.registerViewFactory(
            "unseal/qr-scanner",
            QrScannerFactory({ binding?.activity as? LifecycleOwner }, ::askForCamera, host.model::beginPairing),
        )
    }

    override fun onDetachedFromEngine(engine: FlutterPlugin.FlutterPluginBinding) {
        UnsealHostApi.setUp(engine.binaryMessenger, null)
        PlatformUiApi.setUp(engine.binaryMessenger, null)
        host?.visible(false)
        scope?.cancel()
        host = null
    }

    override fun onAttachedToActivity(binding: ActivityPluginBinding) {
        this.binding = binding
        binding.addRequestPermissionsResultListener(this)
        // Other apps may not draw over the question that is being answered here.
        binding.activity.window.setHideOverlayWindows(true)
        (binding.activity as LifecycleOwner).lifecycle.addObserver(this)
    }

    override fun onDetachedFromActivity() {
        val binding = binding ?: return
        binding.removeRequestPermissionsResultListener(this)
        (binding.activity as LifecycleOwner).lifecycle.removeObserver(this)
        this.binding = null
        host?.visible(false)
    }

    override fun onReattachedToActivityForConfigChanges(binding: ActivityPluginBinding) = onAttachedToActivity(binding)
    override fun onDetachedFromActivityForConfigChanges() = onDetachedFromActivity()

    // The network lives until the app leaves the screen. It must survive `onPause`: the panel of the fingerprint may cause
    // that too, and the approval would go into a closed connection.
    override fun onStart(owner: LifecycleOwner) { host?.visible(true) }
    override fun onStop(owner: LifecycleOwner) { host?.visible(false) }

    private fun askForCamera(answer: (Boolean) -> Unit) {
        val activity = binding?.activity ?: return answer(false)
        cameraAnswer = answer
        activity.requestPermissions(arrayOf(Manifest.permission.CAMERA), CAMERA_REQUEST)
    }

    override fun onRequestPermissionsResult(code: Int, permissions: Array<out String>, results: IntArray): Boolean {
        if (code != CAMERA_REQUEST) return false
        cameraAnswer?.invoke(results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        cameraAnswer = null
        return true
    }

    private companion object {
        const val CAMERA_REQUEST = 0x7153
    }
}

private class HostApi(context: Context, private val scope: CoroutineScope, private val dart: UnsealFlutterApi, activity: () -> Activity?) : UnsealHostApi {
    private val settings = context.getSharedPreferences("unseal", Context.MODE_PRIVATE)
    val model = AppController(
        // Never part of a backup: the keys would not come along anyway.
        PairingStore(File(context.noBackupFilesDir, "macs"), KeystoreVault()),
        WifiNetwork(context),
        scope,
        phoneName = { Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL },
    ) { KeystoreUnlockKeys(context, activity) }
    private var started = false
    private var visible = false

    fun visible(now: Boolean) {
        visible = now
        if (!now) model.stopMonitoring() else if (started) model.startMonitoring()
    }

    override fun start(): Snapshot {
        if (!started) {
            started = true
            model.onChange = ::send
            if (visible) model.startMonitoring()
        }
        return snapshot()
    }

    private fun send() {
        val now = snapshot()
        // Fails only if Dart is gone, and then nobody is looking.
        scope.launch { try { dart.onSnapshot(now) } catch (_: FlutterError) { } }
    }

    override fun approve(requestId: String) = model.approve(requestId)
    override fun deny(requestId: String) = model.deny(requestId)
    override fun retry() = model.retry()
    override fun dismissFailure() = model.dismissFailure()
    override fun dismissBanner() = model.dismissBanner()
    override fun confirmCodes() = model.confirmCodes()
    override fun cancelPairing() = model.cancelPairing()
    override fun removeMac(macId: String) = model.remove(macId)

    override fun setConfirmStyle(style: ConfirmStyle) {
        settings.edit { putString(STYLE, style.name) }
        send()
    }

    // ---- snapshot ----

    private fun snapshot() = Snapshot(
        fatal = model.fatal,
        banner = model.banner,
        macs = model.records.map(::mac),
        status = model.status,
        phase = when (model.flow) {
            is Flow.Idle -> Phase.IDLE
            is Flow.Requested -> Phase.REQUESTED
            is Flow.Authenticating -> Phase.AUTHENTICATING
            is Flow.Sending -> Phase.SENDING
            is Flow.Success -> Phase.SUCCESS
            is Flow.Failure -> Phase.FAILURE
        },
        request = model.flow.item?.let(::request),
        failure = (model.flow as? Flow.Failure)?.let { FailureInfo(it.title, it.message, model.canRetry) },
        armed = model.armed,
        pendingCount = model.pending.size.toLong(),
        successCount = model.successCount,
        failureCount = model.failureCount,
        requestCount = model.requestCount,
        pairing = pairing(),
        confirmStyle = if (settings.getString(STYLE, null) == ConfirmStyle.BUTTON.name) ConfirmStyle.BUTTON else ConfirmStyle.SWIPE,
        biometryName = "Отпечаток пальца",
        biometrySymbol = "fingerprint",
    )

    private fun request(i: PendingItem) = i.request.run {
        RequestInfo(id, i.desktopId, account, browser, desktop, ttlMs, remainingMs())
    }

    private fun mac(r: PairingRecord): MacInfo {
        val at = Instant.ofEpochSecond(r.pairedAt).atZone(ZoneId.systemDefault())
        fun date(style: FormatStyle) = DateTimeFormatter.ofLocalizedDateTime(style, FormatStyle.SHORT).format(at)
        return MacInfo(
            id = r.id, name = r.desktopName, online = r.id in model.online,
            pairedShort = date(FormatStyle.MEDIUM), pairedLong = date(FormatStyle.LONG),
            keyKind = r.keyLevel.title, needsRepair = model.repairSuggested == r.id,
        )
    }

    private fun pairing(): PairInfo = when (val p = model.pairUi) {
        PairUI.Idle -> PairInfo(PairPhase.IDLE, noteIsSerious = false)
        PairUI.Connecting -> PairInfo(PairPhase.CONNECTING, noteIsSerious = false)
        PairUI.WaitingMac -> PairInfo(PairPhase.WAITING_FOR_MAC, noteIsSerious = false)
        is PairUI.Failed -> PairInfo(PairPhase.FAILED, noteIsSerious = false, error = p.message)
        is PairUI.Sas -> when (val k = p.known) {
            Known.No -> PairInfo(PairPhase.COMPARE_CODES, code = p.code, noteIsSerious = false)
            is Known.SameKey -> PairInfo(PairPhase.COMPARE_CODES, code = p.code, note = "«${k.name}» уже добавлен. Прежнее сопряжение будет заменено новым.", noteIsSerious = false)
            is Known.OtherKey -> PairInfo(PairPhase.COMPARE_CODES, code = p.code, note = "Этот QR-код выдаёт себя за «${k.name}», но ключ у него другой. Так бывает, если Unseal на Mac настроили заново. Если вы этого не делали, нажмите «Не совпадают».", noteIsSerious = true)
        }
    }

    private companion object {
        const val STYLE = "confirmStyle"
    }
}
