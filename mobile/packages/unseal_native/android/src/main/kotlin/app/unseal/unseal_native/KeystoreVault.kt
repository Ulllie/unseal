package app.unseal.unseal_native

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import app.unseal.kit.Vault
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * AES-256-GCM with a key that never leaves the Keystore and works only while the phone is unlocked. The counterpart of
 * `WhenUnlockedThisDeviceOnly`: a copy of the files is useless anywhere else.
 */
internal class KeystoreVault : Vault {
    private val keystore = KeyStore.getInstance(KeystoreUnlockKeys.PROVIDER).apply { load(null) }

    override fun seal(name: String, plain: ByteArray): ByteArray = strict {
        val cipher = Cipher.getInstance(MODE).apply { init(Cipher.ENCRYPT_MODE, existing() ?: create()) }
        cipher.updateAAD(name.encodeToByteArray())
        cipher.iv + cipher.doFinal(plain)
    }

    override fun open(name: String, sealed: ByteArray): ByteArray = strict {
        if (sealed.size <= IV) throw GeneralSecurityException("short")
        val key = existing() ?: throw GeneralSecurityException("no key")
        val cipher = Cipher.getInstance(MODE).apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed, 0, IV)) }
        cipher.updateAAD(name.encodeToByteArray())
        cipher.doFinal(sealed, IV, sealed.size - IV)
    }

    private fun existing(): SecretKey? = keystore.getKey(ALIAS, null) as? SecretKey

    private fun create(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KeystoreUnlockKeys.PROVIDER).run {
        init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setKeySize(256)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setUnlockedDeviceRequired(true)
                .build(),
        )
        generateKey()
    }

    /** The Keystore also reports its troubles with an unchecked exception. */
    private inline fun <T> strict(f: () -> T): T = try { f() } catch (e: ProviderException) { throw GeneralSecurityException(e) }

    private companion object {
        const val ALIAS = "records"
        const val MODE = "AES/GCM/NoPadding"
        const val IV = 12
    }
}
