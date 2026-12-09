package dev.rune

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.system.Os
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.InvalidKeyException
import java.security.KeyStore
import java.security.SecureRandom
import java.security.UnrecoverableKeyException
import javax.crypto.AEADBadTagException
import javax.crypto.BadPaddingException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The Android Keystore half of the credential store.
 *
 * The 32-byte AES data key lives only wrapped: the Keystore holds a
 * non-exportable AES/GCM key under [KEY_ALIAS] and [install] unwraps the data
 * key once per process, handing it to Rust through the JNI handshake in
 * `crates/muninn-android/src/jni.rs`. The wrapped blob is
 * `version(1) || iv(12) || AES-GCM ciphertext` at
 * `files/muninn-state/credentials/data.key`, owner-only (0600); the directory is
 * 0700. The plaintext data key is never written to disk.
 *
 * [install] is deliberately total: a missing, invalidated or corrupt Keystore
 * key deletes the wrapped blob, the account ciphertext and the alias and
 * returns `false`. The caller treats that as "signed out, sign in again", never
 * as a crash. A transient IO failure (full disk, interrupted write, an EIO
 * read) is *not* a reason to throw the key away: the alias and blob are kept so
 * the next launch can unwrap the same data key, and only the failed call
 * reports `false`. Android Auto Backup is disabled in the manifest, so neither
 * the blob nor the credential files leave the device.
 *
 * Stage 5 calls [install] after the activity has loaded the Rust library; no
 * OAuth or UI code lives here.
 */
object MuninnKeystore {
    /** Keystore alias for the wrapping key. Rotating it signs every account out. */
    const val KEY_ALIAS: String = "muninn.credentials.v1"

    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val BLOB_VERSION: Byte = 1
    private const val IV_LEN = 12
    private const val TAG_LEN = 16
    private const val DATA_KEY_LEN = 32
    private const val KEY_BLOB = "data.key"
    private const val CREDENTIAL_EXT = ".cred"
    private const val CREDENTIALS_PATH = "muninn-state/credentials"
    private const val MODE_DIR = 0x1C0 // 0700
    private const val MODE_FILE = 0x180 // 0600

    /** A blob this build cannot read; the key that wrote it is still valid. */
    private class BlobVersionMismatch(message: String) : GeneralSecurityException(message)

    @Volatile
    private var libraryLoaded = false

    /**
     * Unwrap (or first-time generate) the credential data key and install it
     * in Rust. Returns `false` when the caller should show a signed-out state
     * and offer sign-in again; it does not throw for Keystore failures.
     */
    fun install(context: Context): Boolean {
        val dir = File(context.filesDir, CREDENTIALS_PATH)
        return try {
            val key = loadOrCreate(dir) ?: return false
            try {
                ensureLibrary()
                nativeInstallDataKey(key)
            } finally {
                key.fill(0)
            }
        } catch (error: Exception) {
            // A device reset, lock-screen change, wiped alias, corrupt blob or
            // a version this build does not understand means the Keystore can
            // never unwrap this data key; drop both halves so the next sign-in
            // starts clean. Everything else (IO errors above all) keeps the
            // alias: discarding a valid key on a transient failure would sign
            // the person out and orphan every account's ciphertext.
            if (isPermanentKeyFailure(error)) {
                discard(dir)
            }
            // Never log the key or token material; `false` is the whole report.
            false
        }
    }

    /**
     * Only these failures prove the wrapped key is unrecoverable. A missing
     * alias is not one of them: [keystoreKey] generates a fresh key, and the
     * blob then fails authentication (AEADBadTagException).
     */
    private fun isPermanentKeyFailure(error: Throwable): Boolean = when (error) {
        is KeyPermanentlyInvalidatedException -> true
        is BlobVersionMismatch -> true
        is AEADBadTagException -> true
        is BadPaddingException -> true
        is InvalidKeyException -> true
        is UnrecoverableKeyException -> true
        else -> false
    }

    private fun ensureLibrary() {
        if (libraryLoaded) return
        System.loadLibrary("muninn_android")
        libraryLoaded = true
    }

    /**
     * `dev.rune.MuninnKeystore.nativeInstallDataKey([B)Z`
     *
     * The Rust side keeps the first key it receives for the life of the
     * process. A `false` here is a handshake failure; [install] reports it as a
     * sign-out instead of retrying with different bytes.
     */
    @JvmStatic
    private external fun nativeInstallDataKey(key: ByteArray): Boolean

    private fun loadOrCreate(dir: File): ByteArray? {
        val blobFile = File(dir, KEY_BLOB)
        if (blobFile.exists()) {
            // IO and crypto failures both propagate to install(), which decides
            // whether the key is recoverable; silently resetting here would
            // erase a valid key on a transient read error.
            return unwrap(blobFile.readBytes())
        }

        val key = ByteArray(DATA_KEY_LEN)
        SecureRandom().nextBytes(key)
        try {
            writePrivate(blobFile, wrap(key))
        } catch (error: Exception) {
            key.fill(0)
            throw error
        }
        return key
    }

    private fun keystoreKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        (keyStore.getEntry(KEY_ALIAS, null) as? KeyStore.SecretKeyEntry)?.let {
            return it.secretKey
        }

        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build(),
        )
        return generator.generateKey()
    }

    private fun wrap(dataKey: ByteArray): ByteArray {
        require(dataKey.size == DATA_KEY_LEN) { "the credential data key must be 32 bytes" }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, keystoreKey())
        val wrapped = cipher.doFinal(dataKey)
        val iv = cipher.iv
        if (iv.size != IV_LEN) throw GeneralSecurityException("unexpected GCM IV length")
        return byteArrayOf(BLOB_VERSION) + iv + wrapped
    }

    private fun unwrap(blob: ByteArray): ByteArray {
        if (blob.size < 1 + IV_LEN + TAG_LEN || blob[0] != BLOB_VERSION) {
            throw BlobVersionMismatch("credential key blob is not version 1")
        }
        val iv = blob.copyOfRange(1, 1 + IV_LEN)
        val wrapped = blob.copyOfRange(1 + IV_LEN, blob.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, keystoreKey(), GCMParameterSpec(128, iv))
        val key = cipher.doFinal(wrapped)
        if (key.size != DATA_KEY_LEN) {
            key.fill(0)
            throw BlobVersionMismatch("unwrapped credential key has the wrong length")
        }
        return key
    }

    private fun writePrivate(file: File, bytes: ByteArray) {
        val parent = file.parentFile ?: throw IOException("credential path has no parent")
        if (!parent.exists() && !parent.mkdirs()) {
            throw IOException("could not create the credential directory")
        }
        Os.chmod(parent.absolutePath, MODE_DIR)

        val temporary = File(parent, file.name + ".tmp")
        try {
            FileOutputStream(temporary).use { out ->
                out.write(bytes)
                out.fd.sync()
            }
            Os.chmod(temporary.absolutePath, MODE_FILE)
            if (!temporary.renameTo(file)) {
                throw IOException("could not install the credential key blob")
            }
            Os.chmod(file.absolutePath, MODE_FILE)
        } finally {
            if (temporary.exists()) temporary.delete()
            bytes.fill(0)
        }
    }

    private fun discard(dir: File) {
        // Ciphertext whose key is gone can never be decrypted; delete it with
        // the blob instead of leaving .cred files behind to accumulate.
        runCatching {
            dir.listFiles { file -> file.name.endsWith(CREDENTIAL_EXT) }?.forEach { file ->
                runCatching { file.delete() }
            }
        }
        runCatching { File(dir, KEY_BLOB).delete() }
        runCatching {
            KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }.deleteEntry(KEY_ALIAS)
        }
    }
}
