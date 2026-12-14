package app.unseal.kit

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.yield

class PendingItem(val desktopId: String, val request: UnlockRequest) {
    val id: String get() = request.id
}

/**
 * State of the whole app. Requests live only here, in memory. The interface shows snapshots of it and sends
 * commands back; whether a command is allowed right now is decided here, never by the interface.
 * The twin of `AppController.swift`. Everything runs on the single thread of [scope].
 */
class AppController(
    private val store: PairingStore,
    private val net: LocalNetwork,
    private val scope: CoroutineScope,
    private val phoneName: () -> String,
    makeProvider: () -> UnlockKeyProvider,
) {
    /** Called once after any number of changes made in one go. */
    var onChange: (() -> Unit)? = null
    private var changePending = false

    var records: List<PairingRecord> = emptyList()
        private set
    var pending: List<PendingItem> = emptyList()
        private set
    var status = ""
        private set
    var fatal: String? = null
        private set
    var banner: String? = null
        private set

    /** The Mac whose error calls for pairing again. */
    var repairSuggested: String? = null
        private set

    /** What the main screen shows now (one request at a time). */
    sealed interface Flow {
        val item: PendingItem? get() = null

        data object Idle : Flow
        class Requested(override val item: PendingItem) : Flow

        /** The fingerprint is being asked for; the system draws its own panel on top. */
        class Authenticating(override val item: PendingItem) : Flow

        /** The share is sent, waiting for `result` from the Mac. */
        class Sending(override val item: PendingItem) : Flow

        /** The Mac answered `ok`. */
        class Success(override val item: PendingItem) : Flow

        /** [item]: the request that can be retried (if it is still live). */
        class Failure(val title: String, val message: String, override val item: PendingItem?) : Flow
    }

    var flow: Flow = Flow.Idle
        private set

    /** Macs with an open session. */
    var online: Set<String> = emptySet()
        private set

    /** Counters that trigger animations and haptics. */
    var successCount = 0L
        private set
    var failureCount = 0L
        private set
    var requestCount = 0L
        private set
    private var flowTask: Job? = null
    private var approval: Job? = null

    /**
     * Confirming is enabled a moment after a new request appears: a touch that began on the previous
     * screen must not confirm another request.
     */
    var armed = false
        private set
    private var armTask: Job? = null
    private var shownRequest: String? = null

    /** How many times in a row the key of a record has failed (per Mac). */
    private val keyFailures = mutableMapOf<String, Int>()

    sealed interface PairUI {
        data object Idle : PairUI
        data object Connecting : PairUI
        class Sas(val code: String, val known: PairingSession.Known) : PairUI
        data object WaitingMac : PairUI
        class Failed(val message: String) : PairUI
    }

    var pairUi: PairUI = PairUI.Idle
        private set
    private var pairing: PairingSession? = null
    private var pairTask: Job? = null

    private var provider: UnlockKeyProvider? = null
    private var monitor: RequestsMonitor? = null

    init {
        try { provider = makeProvider() } catch (e: UnsealError) { fatal = e.message }
        val loaded = reload()
        if (loaded.complete) provider?.deleteKeysExcept(loaded.records.mapTo(mutableSetOf()) { it.unlockKey })
    }

    private fun changed() {
        if (changePending) return
        changePending = true
        scope.launch {
            yield()
            changePending = false
            onChange?.invoke()
        }
    }

    private fun reload(): Loaded = store.load().also { records = it.records; changed() }

    // ---- monitoring (only while the app is on screen) ----

    fun startMonitoring() {
        if (fatal != null || monitor != null) return
        reload()
        if (records.isEmpty()) return
        status = "Ищу Mac в сети…"
        monitor = RequestsMonitor(records, net, scope, ::handle).also { it.start() }
        changed()
    }

    fun stopMonitoring() {
        monitor?.stop()
        monitor = null
        pending = emptyList() // requests do not outlive the screen
        status = ""
        online = emptySet()
        flowTask?.cancel()
        approval?.cancel()
        flow = Flow.Idle
        changed()
    }

    private fun name(id: String): String = records.firstOrNull { it.id == id }?.desktopName ?: "Mac"

    internal fun handle(ev: MonitorEvent) {
        changed()
        when (ev) {
            is MonitorEvent.DesktopFound -> status = "Подключаюсь к ${name(ev.desktopId)}…"
            is MonitorEvent.Requests -> {
                online += ev.desktopId
                val before = pending.mapTo(mutableSetOf()) { it.id }
                pending = pending.filter { it.desktopId != ev.desktopId } + ev.requests.map { PendingItem(ev.desktopId, it) }
                if (pending.any { it.id !in before }) requestCount += 1
                status = ""
                val asked = (flow as? Flow.Authenticating)?.item
                if (asked != null && asked.desktopId == ev.desktopId && pending.none { it.id == asked.id }) {
                    // Withdrawn while the fingerprint was being asked for: nothing is left to approve.
                    fail(resultTitle(ResultStatus.CANCELLED), resultMessage(ResultStatus.CANCELLED, name(ev.desktopId)), null)
                } else {
                    syncFlow()
                }
            }
            is MonitorEvent.Result -> {
                pending = pending.filter { it.id != ev.rid }
                val cur = inFlight
                when {
                    cur == null || cur.id != ev.rid -> syncFlow()
                    ev.status == ResultStatus.OK && flow is Flow.Sending -> {
                        flowTask?.cancel()
                        flow = Flow.Success(cur)
                        successCount += 1
                        settle()
                    }
                    else -> {
                        if (ev.status == ResultStatus.DECRYPT_FAILED) repairSuggested = ev.desktopId
                        fail(resultTitle(ev.status), resultMessage(ev.status, name(ev.desktopId)), null)
                    }
                }
            }
            is MonitorEvent.SessionClosed -> {
                val err = ev.error
                pending = pending.filter { it.desktopId != ev.desktopId }
                online -= ev.desktopId
                if (err?.suggestsRepairing == true) repairSuggested = ev.desktopId
                if (inFlight?.desktopId == ev.desktopId) {
                    fail("Связь с Mac прервалась", err?.message ?: "Mac закрыл соединение до ответа.", null)
                } else {
                    if (err?.suggestsRepairing == true) {
                        fail("Нужно сопряжение заново", err.message, null)
                    } else if (err != null && err != UnsealError.ConnectionClosed) {
                        status = err.message // quiet: an ordinary network drop must not alarm
                    }
                    syncFlow()
                }
            }
        }
    }

    // ---- main screen ----

    /** The request that the fingerprint is asked for or that waits for the Mac. */
    private val inFlight: PendingItem? get() = when (val f = flow) {
        is Flow.Authenticating, is Flow.Sending -> f.item
        else -> null
    }

    private fun live(item: PendingItem) = pending.any { it.id == item.id } && item.request.remainingMs() > 0

    /** Work out idle/requested from the list of requests. Leaves the busy states alone. */
    private fun syncFlow() {
        val f = flow
        if (f !is Flow.Idle && f !is Flow.Requested) return
        // The request on screen stays while it is live, even if another Mac sends its own.
        if (f is Flow.Requested && live(f.item)) return
        changed()
        flowTask?.cancel()
        val first = pending.firstOrNull { it.request.remainingMs() > 0 }
        if (first == null) {
            flow = Flow.Idle
            return
        }
        flow = Flow.Requested(first)
        arm(first)
        flowTask = scope.launch {
            delay(first.request.remainingMs() + 150)
            pending = pending.filter { it.id != first.id }
            syncFlow()
        }
    }

    private fun arm(item: PendingItem) {
        if (shownRequest == item.id) return // back to the same request
        shownRequest = item.id
        armed = false
        armTask?.cancel()
        armTask = scope.launch {
            delay(600)
            armed = true
            changed()
        }
    }

    private fun settle() {
        flowTask = scope.launch {
            delay(2400)
            flow = Flow.Idle
            changed()
            syncFlow()
        }
    }

    /** Also takes the question about the fingerprint off the screen. */
    private fun fail(title: String, message: String, retry: PendingItem?) {
        flowTask?.cancel()
        approval?.cancel()
        flow = Flow.Failure(title, message, retry)
        failureCount += 1
        changed()
    }

    /** Whether the request can be retried from the error screen. */
    val canRetry: Boolean get() = (flow as? Flow.Failure)?.item?.let(::live) ?: false

    fun retry() {
        val item = (flow as? Flow.Failure)?.item ?: return
        if (live(item)) approve(item.id)
    }

    fun dismissFailure() {
        if (flow !is Flow.Failure) return
        flow = Flow.Idle
        changed()
        syncFlow()
    }

    fun dismissBanner() {
        banner = null
        changed()
    }

    /** The request named by the interface, if it is the one on screen: it may have been replaced meanwhile. */
    private fun shown(id: String): PendingItem? = flow.item?.takeIf { it.id == id }

    fun approve(requestId: String) {
        val item = shown(requestId) ?: return
        val provider = provider ?: return
        when (flow) {
            is Flow.Requested -> if (!armed) return
            is Flow.Failure -> Unit
            else -> return
        }
        if (records.none { it.id == item.desktopId }) return
        val session = monitor?.session(item.desktopId)
        flowTask?.cancel()
        flow = Flow.Authenticating(item)
        changed()
        // A finger may take its time. An expired request must not be left on the panel of the system.
        flowTask = scope.launch {
            delay(item.request.remainingMs())
            fail(resultTitle(ResultStatus.EXPIRED), resultMessage(ResultStatus.EXPIRED, name(item.desktopId)), null)
        }
        approval = scope.launch {
            try {
                if (session == null) throw UnsealError.ConnectionClosed
                session.approve(item.request, provider) {
                    keyFailures -= item.desktopId
                    flow = Flow.Sending(item)
                    changed()
                    flowTask?.cancel()
                    flowTask = scope.launch {
                        delay(10_000)
                        fail("Mac не ответил", "Ключ отправлен, но ответа нет. Проверьте браузер на Mac.", null)
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: UnsealError) {
                if (inFlight?.id == item.id) refused(e, item)
            }
        }
    }

    private fun refused(e: UnsealError, item: PendingItem) {
        if (e == UnsealError.BiometryCancelled) { // back to the request
            flowTask?.cancel()
            flow = Flow.Idle
            changed()
            return syncFlow()
        }
        if (e == UnsealError.UnlockKeyInvalidated) {
            // One failure is no reason to pair again: the system has temporary faults too.
            val times = (keyFailures[item.desktopId] ?: 0) + 1
            keyFailures[item.desktopId] = times
            if (times < 2) return fail("Не удалось разблокировать", "Ключ на телефоне не ответил. Попробуйте ещё раз.", item)
        }
        if (e.suggestsRepairing) repairSuggested = item.desktopId
        fail("Не удалось разблокировать", e.message, if (e.suggestsRepairing) null else item)
    }

    fun deny(requestId: String) {
        val item = (flow as? Flow.Requested)?.item?.takeIf { it.id == requestId } ?: return
        pending = pending.filter { it.id != item.id }
        flow = Flow.Idle
        changed()
        syncFlow()
        val session = monitor?.session(item.desktopId) ?: return
        scope.launch { try { session.deny(item.request) } catch (_: UnsealError) { } }
    }

    // ---- pairing ----

    fun beginPairing(uri: String) {
        val provider = provider ?: return
        if (pairing != null) return
        val ps = PairingSession(provider, store, phoneName()) { inv -> Connector.connectForPairing(net, inv) }
        pairing = ps
        pairUi = PairUI.Connecting
        changed()
        pairStep(ps) { pairUi = PairUI.Sas(ps.start(uri), ps.known) }
    }

    fun confirmCodes() {
        val ps = pairing ?: return
        if (pairUi !is PairUI.Sas) return
        pairUi = PairUI.WaitingMac
        changed()
        pairStep(ps) {
            ps.confirm()
            pairUi = PairUI.Idle
            pairing = null
            banner = "Mac добавлен"
            repairSuggested = null
            keyFailures.clear()
            stopMonitoring()
            startMonitoring() // listen to the new Mac too
        }
    }

    private fun pairStep(ps: PairingSession, step: suspend () -> Unit) {
        pairTask = scope.launch {
            try {
                step()
            } catch (e: UnsealError) {
                if (pairing === ps) pairUi = PairUI.Failed(e.message)
            }
            changed()
        }
    }

    fun cancelPairing() {
        val ps = pairing
        val task = pairTask
        pairing = null
        pairUi = PairUI.Idle
        changed()
        if (ps != null) {
            scope.launch {
                // Said while the connection is still open, so that the Mac closes its question at once.
                ps.cancel()
                task?.cancelAndJoin()
            }
        }
    }

    // ---- removal ----

    /** Unpair (if the Mac is reachable) and delete the record with its keys. */
    fun remove(id: String) {
        val rec = records.firstOrNull { it.id == id } ?: return
        scope.launch {
            monitor?.session(id)?.unpair()
            try {
                store.delete(id)
                provider?.deleteKey(rec.unlockKey)
            } catch (e: UnsealError) {
                banner = e.message
            }
            if (repairSuggested == id) repairSuggested = null
            reload()
            if (monitor != null) {
                stopMonitoring()
                startMonitoring()
            }
        }
    }

    companion object {
        private fun resultTitle(status: String) = when (status) {
            ResultStatus.EXPIRED -> "Запрос истёк"
            ResultStatus.CANCELLED -> "Запрос отменён"
            else -> "Не удалось разблокировать"
        }

        private fun resultMessage(status: String, mac: String) = when (status) {
            ResultStatus.EXPIRED -> "Повторите разблокировку в браузере на $mac."
            ResultStatus.CANCELLED -> "Браузер на $mac больше не ждёт разблокировку."
            ResultStatus.UNKNOWN -> "$mac не знает этот запрос."
            ResultStatus.DECRYPT_FAILED -> "$mac не смог расшифровать ключ. Удалите сопряжение и добавьте Mac заново."
            else -> "$mac ответил: ${cleanText(status, 40, "?")}"
        }
    }
}
