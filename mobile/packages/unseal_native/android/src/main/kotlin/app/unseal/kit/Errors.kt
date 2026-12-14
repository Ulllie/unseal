package app.unseal.kit

/** Every error of the kit. The texts are shown to the user (Russian). Mirrors `Errors.swift`. */
sealed class UnsealError(override val message: String) : Exception(message) {
    data object QrMalformed : UnsealError("Это не QR-код Unseal.")
    data object QrExpired : UnsealError("QR-код устарел (живёт 120 с). Покажите новый на Mac.")
    data class ConnectFailed(val why: String) : UnsealError("Не удалось подключиться к Mac: $why")
    data class Timeout(val what: String) : UnsealError("Время ожидания истекло: $what")
    data object ConnectionClosed : UnsealError("Соединение закрыто.")

    /** The handshake failed: usually the key of the Mac has changed, or the Mac has forgotten this phone. */
    data object HandshakeFailed : UnsealError("Не удалось установить защищённое соединение. Покажите на Mac новый QR-код.")

    /**
     * Nobody has proved that our Mac is on the other end. Any device on the network can answer like this,
     * so nothing follows from this error: no deletion and no advice to pair again.
     */
    data object MacUnconfirmed : UnsealError("Не удалось убедиться, что это ваш Mac. Если так каждый раз, откройте меню Unseal на Mac и проверьте, подключён ли этот телефон.")

    /** Said by the Mac itself inside the encrypted channel. */
    data object MacForgotPhone : UnsealError("Mac больше не знает этот телефон. Выполните сопряжение заново.")
    data class PairRejected(val reason: String) : UnsealError(
        when (reason) {
            "expired" -> "QR-код устарел."
            "used" -> "QR-код уже использован."
            "user_rejected" -> "Сопряжение отклонено на Mac."
            "replaced" -> "Сопряжение заменено другим телефоном."
            else -> "Сопряжение отклонено ($reason)."
        },
    )
    data class ProtocolViolation(val why: String) : UnsealError("Нарушение протокола: $why")
    data class DesktopError(val code: String) : UnsealError("Mac вернул ошибку: $code")

    /** P_unlock is no longer valid (fingerprints were added or all of them removed). Pairing again is needed. */
    data object UnlockKeyInvalidated : UnsealError("Ключ разблокировки недействителен (отпечатки на телефоне изменились). Выполните сопряжение заново.")
    data object BiometryCancelled : UnsealError("Отпечаток не подтверждён.")

    /** Too many failed attempts: biometrics are locked, possibly until the screen lock is entered. */
    data object BiometryLockedOut : UnsealError("Слишком много попыток. Заблокируйте телефон, разблокируйте его PIN-кодом или паролем и повторите.")
    data object BiometryUnavailable : UnsealError("Сканер отпечатка сейчас недоступен. Попробуйте ещё раз.")
    data object BiometryNotEnrolled : UnsealError("На телефоне нет отпечатков. Добавьте отпечаток в настройках Android и повторите.")

    // The app cannot work on this device.
    data object NoFingerprintSensor : UnsealError("В этом телефоне нет подходящего сканера отпечатка.")
    data object SystemTooOld : UnsealError("Нужен Android 16 QPR2 или новее: в более старых версиях отпечаток не может подтверждать отдельную операцию с ключом.")
    data object SecureHardwareUnavailable : UnsealError("Защищённое хранилище ключей недоступно: приложение не может работать на этом телефоне.")
    data class Storage(val why: String) : UnsealError("Ошибка хранилища ($why).")
    data class Backend(val why: String) : UnsealError("Ошибка протокольного ядра: $why")

    /** Whether to suggest pairing again. */
    val suggestsRepairing: Boolean get() = this is UnlockKeyInvalidated || this is MacForgotPhone
}
