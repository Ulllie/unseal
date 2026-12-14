import Foundation

/// Every UnsealKit error. The texts are shown to the user (Russian).
public enum UnsealError: Error, Equatable, LocalizedError {
    case qrMalformed
    case qrExpired
    case connectFailed(String)
    case timeout(String)
    case connectionClosed
    /// The handshake failed: usually the key of the Mac has changed, or the Mac has forgotten this phone.
    case handshakeFailed
    /// Nobody has proved that our Mac is on the other end. Any device on the network can answer like this,
    /// so nothing follows from this error: no deletion and no advice to pair again.
    case macUnconfirmed
    /// Said by the Mac itself inside the encrypted channel.
    case macForgotPhone
    case pairRejected(String)
    case protocolViolation(String)
    case desktopError(String)
    /// P_unlock is no longer valid (biometrics were enrolled again). Pairing again is needed.
    case unlockKeyInvalidated
    case biometryCancelled
    /// Too many failed attempts: biometrics are locked until the passcode is entered.
    case biometryLockedOut
    /// Biometrics cannot be used right now (for example, they are turned off for Unseal).
    case biometryUnavailable
    case secureEnclaveUnavailable
    case keychain(Int32)
    case notFound
    case backend(String)

    /// Whether to suggest pairing again.
    public var suggestsRepairing: Bool {
        switch self {
        case .unlockKeyInvalidated, .macForgotPhone: return true
        default: return false
        }
    }

    public var errorDescription: String? {
        switch self {
        case .qrMalformed: return "Это не QR-код Unseal."
        case .qrExpired: return "QR-код устарел (живёт 120 с). Покажите новый на Mac."
        case .connectFailed(let s): return "Не удалось подключиться к Mac: \(s)"
        case .timeout(let s): return "Время ожидания истекло: \(s)"
        case .connectionClosed: return "Соединение закрыто."
        case .handshakeFailed: return "Не удалось установить защищённое соединение. Покажите на Mac новый QR-код."
        case .macUnconfirmed: return "Не удалось убедиться, что это ваш Mac. Если так каждый раз, откройте меню Unseal на Mac и проверьте, подключён ли этот iPhone."
        case .macForgotPhone: return "Mac больше не знает этот телефон. Выполните сопряжение заново."
        case .pairRejected(let r):
            switch r {
            case "expired": return "QR-код устарел."
            case "used": return "QR-код уже использован."
            case "user_rejected": return "Сопряжение отклонено на Mac."
            case "replaced": return "Сопряжение заменено другим телефоном."
            default: return "Сопряжение отклонено (\(r))."
            }
        case .protocolViolation(let s): return "Нарушение протокола: \(s)"
        case .desktopError(let c): return "Mac вернул ошибку: \(c)"
        case .unlockKeyInvalidated: return "Ключ разблокировки недействителен (биометрия была изменена). Выполните сопряжение заново."
        case .biometryCancelled: return "Биометрия отменена."
        case .biometryLockedOut: return "Слишком много попыток. Заблокируйте iPhone, разблокируйте его код-паролем и повторите."
        case .biometryUnavailable: return "Биометрия сейчас недоступна. Проверьте, что она разрешена для Unseal в Настройках."
        case .secureEnclaveUnavailable: return "Secure Enclave недоступен: приложение не может работать на этом устройстве."
        case .keychain(let s): return "Ошибка Keychain (\(s))."
        case .notFound: return "Запись не найдена."
        case .backend(let s): return "Ошибка протокольного ядра: \(s)"
        }
    }
}
