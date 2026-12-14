package app.unseal.kit

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

sealed interface MonitorEvent {
    class Requests(val desktopId: String, val requests: List<UnlockRequest>) : MonitorEvent
    class Result(val desktopId: String, val rid: String, val status: String) : MonitorEvent
    class SessionClosed(val desktopId: String, val error: UnsealError?) : MonitorEvent
    class DesktopFound(val desktopId: String) : MonitorEvent
}

/** While the app is on screen: finds Macs over mDNS, opens sessions, collects requests. Used from the thread of [scope] only. */
class RequestsMonitor(
    private val records: List<PairingRecord>,
    private val net: LocalNetwork,
    private val scope: CoroutineScope,
    private val emit: (MonitorEvent) -> Unit,
) {
    private class Open(val name: String, val session: DesktopSession)

    /** The confirmed session with each Mac and the name of the advertisement it was opened from. */
    private val sessions = mutableMapOf<String, Open>()

    /**
     * Advertisements being connected to. Anyone on the network who has heard the tag of a Mac can advertise it,
     * so several are tried at once: a false one must not delay the real one.
     */
    private val connecting = mutableMapOf<String, MutableSet<String>>()
    private val retired = mutableListOf<DesktopSession>()
    private val jobs = Job(scope.coroutineContext[Job])
    private var stopped = false

    fun session(desktopId: String): DesktopSession? = sessions[desktopId]?.session

    fun start() {
        scope.launch(jobs) { net.services().collect { svc -> scope.launch(jobs) { consider(svc) } } }
    }

    internal suspend fun consider(svc: DiscoveredService) {
        val tag = svc.txt["t"] ?: return
        val rec = records.firstOrNull { ProtoBackend.matchesSessionTag(it.kDisc, tag, System.currentTimeMillis() / 1000) } ?: return
        val id = rec.id
        val trying = connecting.getOrPut(id) { mutableSetOf() }
        if (stopped || sessions[id]?.name == svc.name || svc.name in trying || trying.size >= MAX_ATTEMPTS) return
        trying += svc.name
        if (sessions[id] == null) emit(MonitorEvent.DesktopFound(id))
        val s = DesktopSession(rec, scope)
        try {
            s.open(net.connect(svc))
        } catch (e: UnsealError) {
            trying -= svc.name
            // Nothing to report while there is a session or another attempt.
            if (!stopped && sessions[id] == null && trying.isEmpty()) emit(MonitorEvent.SessionClosed(id, e))
            return
        }
        trying -= svc.name
        if (stopped) return s.close()
        val old = sessions.put(id, Open(svc.name, s))?.session
        scope.launch(jobs) { for (ev in s.events) handle(ev, s, id) }
        if (old != null) {
            retired += old
            scope.launch(jobs) {
                delay(GRACE_MS)
                retired -= old
                old.close()
            }
        }
    }

    /** Requests are shown from the current session only; results are accepted from a replaced one too. */
    private fun handle(ev: SessionEvent, s: DesktopSession, id: String) {
        if (stopped) return
        val current = sessions[id]?.session === s
        when {
            ev is SessionEvent.Result -> emit(MonitorEvent.Result(id, ev.rid, ev.status))
            ev is SessionEvent.Pending && current -> emit(MonitorEvent.Requests(id, ev.requests))
            ev is SessionEvent.Closed && current -> {
                sessions -= id
                emit(MonitorEvent.SessionClosed(id, ev.error))
            }
        }
    }

    fun stop() {
        stopped = true
        jobs.cancel()
        (sessions.values.map { it.session } + retired).forEach { it.close() }
        sessions.clear()
        retired.clear()
    }

    private companion object {
        const val MAX_ATTEMPTS = 8

        /** How long a replaced session lives: the answer to a request already on screen may still arrive on it. */
        const val GRACE_MS = 60_000L
    }
}
