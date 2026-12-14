package app.unseal.unseal_native

import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricManager.Authenticators.BIOMETRIC_STRONG
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import app.unseal.kit.KeyLevel
import app.unseal.kit.P256
import app.unseal.kit.UnlockKey
import app.unseal.kit.UnlockKeyProvider
import app.unseal.kit.UnsealError
import app.unseal.kit.hex
import app.unseal.kit.wipe
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.ProviderException
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import javax.crypto.KeyAgreement
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

/**
 * P_unlock in the Android Keystore: StrongBox if the phone has it, otherwise the TEE. Every operation needs a fingerprint
 * of its own ([BiometricPrompt.CryptoObject]): the secure hardware refuses the key without it, whatever the app does.
 * No PIN or password instead, and a new fingerprint kills the key.
 *
 * Android has one class for all strong biometrics. A phone with a face scanner of that class may offer the face too;
 * there is no way to ask for the fingerprint alone.
 */
internal class KeystoreUnlockKeys(private val context: Context, private val activity: () -> Activity?) : UnlockKeyProvider {
    private val keystore = KeyStore.getInstance(PROVIDER).apply { load(null) }
    private val biometrics = context.getSystemService(BiometricManager::class.java)

    init {
        // The fingerprint confirms a key agreement itself only since this version.
        if (Build.VERSION.SDK_INT_FULL < Build.VERSION_CODES_FULL.BAKLAVA_1) throw UnsealError.SystemTooOld
        if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_FINGERPRINT) ||
            biometrics.canAuthenticate(BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE
        ) {
            throw UnsealError.NoFingerprintSensor
        }
    }

    override suspend fun createKey(): UnlockKey = withContext(Dispatchers.IO) {
        when (biometrics.canAuthenticate(BIOMETRIC_STRONG)) {
            BiometricManager.BIOMETRIC_SUCCESS -> Unit
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> throw UnsealError.BiometryNotEnrolled
            else -> throw UnsealError.BiometryUnavailable
        }
        val name = PREFIX + ByteArray(16).also { SecureRandom().nextBytes(it) }.hex
        try {
            val strongBox = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)
            val public = (if (strongBox) generate(name, true) else null) ?: generate(name, false) ?: throw UnsealError.SecureHardwareUnavailable
            UnlockKey(name, P256.encode(public), check(name))
        } catch (e: UnsealError) {
            deleteKey(name)
            throw e
        } catch (e: GeneralSecurityException) {
            deleteKey(name)
            throw UnsealError.Storage(e.javaClass.simpleName)
        } catch (e: ProviderException) {
            deleteKey(name)
            throw UnsealError.Storage(e.javaClass.simpleName)
        }
    }

    /** Null if StrongBox cannot make such a key. */
    private fun generate(name: String, strongBox: Boolean): ECPublicKey? = try {
        val spec = KeyGenParameterSpec.Builder(name, KeyProperties.PURPOSE_AGREE_KEY)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setUserAuthenticationRequired(true)
            // 0: a fingerprint for every operation, not for a period of time
            .setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
            .setInvalidatedByBiometricEnrollment(true)
            .setUnlockedDeviceRequired(true)
            .setIsStrongBoxBacked(strongBox)
            .build()
        KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, PROVIDER).run {
            initialize(spec)
            generateKeyPair().public as ECPublicKey
        }
    } catch (_: StrongBoxUnavailableException) {
        null
    }

    /** Believes what the Keystore says about the key, not what was asked for. */
    private fun check(name: String): KeyLevel {
        val key = privateKey(name)
        val info = KeyFactory.getInstance(key.algorithm, PROVIDER).getKeySpec(key, KeyInfo::class.java)
        val level = when (info.securityLevel) {
            KeyProperties.SECURITY_LEVEL_STRONGBOX -> KeyLevel.STRONGBOX
            KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> KeyLevel.TEE
            else -> KeyLevel.SOFTWARE
        }
        val guarded = info.isUserAuthenticationRequired && info.isInvalidatedByBiometricEnrollment &&
            info.userAuthenticationType == KeyProperties.AUTH_BIOMETRIC_STRONG && info.userAuthenticationValidityDurationSeconds <= 0
        val inHardware = level != KeyLevel.SOFTWARE && info.isUserAuthenticationRequirementEnforcedBySecureHardware
        // Only the emulator may go without secure hardware, and only in a debug build.
        if (!guarded || (!inHardware && !BuildConfig.DEBUG)) throw UnsealError.SecureHardwareUnavailable
        return if (inHardware) level else KeyLevel.SOFTWARE
    }

    private fun privateKey(name: String): PrivateKey = keystore.getKey(name, null) as? PrivateKey ?: throw UnsealError.UnlockKeyInvalidated

    override suspend fun sharedSecret(name: String, peerPublicKey: ByteArray, reason: String): ByteArray {
        val peer = P256.decode(peerPublicKey)
        when (biometrics.canAuthenticate(BIOMETRIC_STRONG)) {
            BiometricManager.BIOMETRIC_SUCCESS -> Unit
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> throw UnsealError.UnlockKeyInvalidated
            else -> throw UnsealError.BiometryUnavailable
        }
        val locked = withContext(Dispatchers.IO) {
            mapErrors { KeyAgreement.getInstance("ECDH", PROVIDER).apply { init(privateKey(name)) } }
        }
        val unlocked = ask(locked, reason)
        var secret: ByteArray? = null
        try {
            // Not cancellable, so that a secret nobody is waiting for any more can still be wiped.
            withContext(NonCancellable + Dispatchers.IO) {
                mapErrors {
                    unlocked.doPhase(peer, true)
                    secret = unlocked.generateSecret()
                }
            }
            currentCoroutineContext().ensureActive()
            return secret?.takeIf { it.size == 32 } ?: throw UnsealError.Backend("ecdh")
        } catch (e: Throwable) {
            secret?.wipe()
            throw e
        }
    }

    private inline fun <T> mapErrors(f: () -> T): T = try {
        f()
    } catch (_: KeyPermanentlyInvalidatedException) {
        throw UnsealError.UnlockKeyInvalidated
    } catch (_: GeneralSecurityException) {
        throw UnsealError.UnlockKeyInvalidated
    } catch (_: ProviderException) {
        throw UnsealError.UnlockKeyInvalidated
    }

    /** The panel of the system. It knows where the sensor of this phone is and shows it. */
    private suspend fun ask(key: KeyAgreement, reason: String): KeyAgreement {
        val host = activity() ?: throw UnsealError.BiometryUnavailable
        return suspendCancellableCoroutine { c ->
            val signal = CancellationSignal()
            c.invokeOnCancellation { signal.cancel() }
            val callback = object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    if (!c.isActive) return
                    val unlocked = result.cryptoObject?.keyAgreement
                    if (unlocked != null) c.resume(unlocked) else c.resumeWithException(UnsealError.BiometryUnavailable)
                }

                override fun onAuthenticationError(code: Int, text: CharSequence?) {
                    if (c.isActive) c.resumeWithException(error(code))
                }
            }
            BiometricPrompt.Builder(host)
                .setTitle("Разблокировать Bitwarden")
                .setDescription(reason)
                .setAllowedAuthenticators(BIOMETRIC_STRONG)
                .setConfirmationRequired(true)
                .setNegativeButton("Отмена", host.mainExecutor) { _, _ -> if (c.isActive) c.resumeWithException(UnsealError.BiometryCancelled) }
                .build()
                .authenticate(BiometricPrompt.CryptoObject(key), signal, host.mainExecutor, callback)
        }
    }

    override fun deleteKey(name: String) {
        try { keystore.deleteEntry(name) } catch (_: GeneralSecurityException) { }
    }

    override fun deleteKeysExcept(used: Set<String>) {
        val names = try { keystore.aliases().toList() } catch (_: GeneralSecurityException) { return }
        names.filter { it.startsWith(PREFIX) && it !in used }.forEach(::deleteKey)
    }

    companion object {
        const val PROVIDER = "AndroidKeyStore"
        private const val PREFIX = "unlock-"

        internal fun error(code: Int): UnsealError = when (code) {
            BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT, BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT_PERMANENT -> UnsealError.BiometryLockedOut
            BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED, BiometricPrompt.BIOMETRIC_ERROR_CANCELED, BiometricPrompt.BIOMETRIC_ERROR_TIMEOUT -> UnsealError.BiometryCancelled
            BiometricPrompt.BIOMETRIC_ERROR_NO_BIOMETRICS -> UnsealError.UnlockKeyInvalidated
            else -> UnsealError.BiometryUnavailable
        }
    }
}
