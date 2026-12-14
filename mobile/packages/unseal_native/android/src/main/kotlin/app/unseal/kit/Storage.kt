package app.unseal.kit

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.GeneralSecurityException

/** Encrypts records. [name] is bound to the contents: files cannot be swapped. */
interface Vault {
    fun seal(name: String, plain: ByteArray): ByteArray
    fun open(name: String, sealed: ByteArray): ByteArray
}

/** [complete]: every record could be read, so whatever they do not mention is really unused. */
class Loaded(val records: List<PairingRecord>, val complete: Boolean)

/** One encrypted file per Mac. */
class PairingStore(private val dir: File, private val vault: Vault) {
    fun load(): Loaded {
        val files = dir.listFiles { f -> f.name.endsWith(SUFFIX) } ?: return Loaded(emptyList(), !dir.exists())
        val records = files.mapNotNull { f ->
            val name = f.name.removeSuffix(SUFFIX)
            try {
                val plain = vault.open(name, f.readBytes())
                try { decode(plain).takeIf { it.id == name } } finally { plain.wipe() }
            } catch (_: IOException) { null } catch (_: GeneralSecurityException) { null } catch (_: IllegalArgumentException) { null }
        }
        return Loaded(records.sortedBy { it.pairedAt }, records.size == files.size)
    }

    /** The previous record of this Mac stays until the new one is safely on disk. */
    fun save(r: PairingRecord) {
        val plain = encode(r)
        try {
            val sealed = vault.seal(r.id, plain)
            dir.mkdirs()
            val tmp = File(dir, r.id + ".tmp")
            FileOutputStream(tmp).use { it.write(sealed); it.fd.sync() }
            if (!tmp.renameTo(file(r.id))) throw IOException("rename")
        } catch (e: IOException) {
            throw UnsealError.Storage(e.message ?: "io")
        } catch (e: GeneralSecurityException) {
            throw UnsealError.Storage(e.javaClass.simpleName)
        } finally {
            plain.wipe()
        }
    }

    fun delete(id: String) {
        val f = file(id)
        if (f.exists() && !f.delete()) throw UnsealError.Storage("delete")
    }

    private fun file(id: String) = File(dir, id + SUFFIX)

    companion object {
        private const val SUFFIX = ".mac"
        private const val VERSION = 1

        internal fun encode(r: PairingRecord): ByteArray {
            // large enough, so the buffer does not move and leave a copy of the secrets behind
            val buffer = object : ByteArrayOutputStream(4096) { fun wipe() = buf.wipe() }
            DataOutputStream(buffer).run {
                writeByte(VERSION)
                for (b in listOf(r.desktopId, r.desktopStaticPub, r.phoneId, r.pStaticPriv, r.pStaticPub, r.unlockPub, r.pskLT, r.kDisc)) {
                    writeShort(b.size)
                    write(b)
                }
                writeUTF(r.desktopName)
                writeUTF(r.unlockKey)
                writeLong(r.pairedAt)
                writeUTF(r.keyLevel.name)
            }
            return buffer.toByteArray().also { buffer.wipe() }
        }

        internal fun decode(bytes: ByteArray): PairingRecord = DataInputStream(ByteArrayInputStream(bytes)).run {
            if (readByte().toInt() != VERSION) throw IOException("version")
            val b = List(8) { ByteArray(readUnsignedShort()).also(::readFully) }
            PairingRecord(
                desktopId = b[0], desktopStaticPub = b[1], phoneId = b[2], pStaticPriv = b[3], pStaticPub = b[4], unlockPub = b[5], pskLT = b[6], kDisc = b[7],
                desktopName = readUTF(), unlockKey = readUTF(), pairedAt = readLong(), keyLevel = KeyLevel.valueOf(readUTF()),
            )
        }
    }
}
