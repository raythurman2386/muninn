package dev.muninn

import android.content.Context
import android.content.Intent
import android.content.ContentResolver
import android.content.pm.PackageManager
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.Process
import android.provider.DocumentsContract
import android.webkit.MimeTypeMap
import java.io.FileNotFoundException
import java.io.IOException

/**
 * Muninn's Storage Access Framework wrapper: one user-chosen tree, addressed
 * by document id.
 *
 * Android never gives an app a POSIX path for a folder the person picked; it
 * gives a `content://` **tree** URI and
 * [DocumentsContract] answers about the tree's **documents**. This object is
 * the byte-level adapter the Rust `SafStore` talks to through JNI
 * (`crates/muninn-android-saf`). It deliberately uses one minimal-projection
 * query per directory instead of [androidx.documentfile.provider.DocumentFile],
 * whose per-child queries turn a listing into N+1 provider round trips.
 *
 * ## Grants
 *
 * [install] remembers the `applicationContext` and hands this singleton to the
 * Rust bridge. [openTree] takes a persistable read/write grant when the person
 * picked the tree; the grant survives a relaunch, and [grantStatus] reports it
 * so Settings can offer **Reconnect** when Android has dropped it (a moved or
 * deleted folder is the common cause). [release] gives the grant back and never
 * deletes a file.
 *
 * ## Threads and process death
 *
 * Every operation opens its own descriptor or cursor and closes it again, so no
 * descriptor outlives a call: after process death the tree URI and the
 * provider's document ids are the durable handles, and the next call simply
 * reopens the document. Calls arrive from Rust worker threads; `ContentResolver`
 * is safe to use there.
 */
object SafVault {
    /** The persisted grant allows reading the tree. Mirrored in Rust. */
    private const val GRANT_READ = 1

    /** The persisted grant allows writing the tree. Mirrored in Rust. */
    private const val GRANT_WRITE = 2

    private const val COLUMN_ID = 0
    private const val COLUMN_NAME = 1
    private const val COLUMN_MIME = 2
    private const val COLUMN_FLAGS = 3
    private const val COLUMN_SIZE = 4
    private const val COLUMN_MODIFIED = 5

    private val PROJECTION = arrayOf(
        DocumentsContract.Document.COLUMN_DOCUMENT_ID,
        DocumentsContract.Document.COLUMN_DISPLAY_NAME,
        DocumentsContract.Document.COLUMN_MIME_TYPE,
        DocumentsContract.Document.COLUMN_FLAGS,
        DocumentsContract.Document.COLUMN_SIZE,
        DocumentsContract.Document.COLUMN_LAST_MODIFIED,
    )

    private var installedContext: Context? = null

    /** JNI: register this singleton with the Rust bridge. */
    private external fun nativeInstall(bridge: Any): Boolean

    /**
     * Called once per process by the activity. Safe to repeat: Rust keeps the
     * first bridge and reports success.
     */
    fun install(context: Context) {
        installedContext = context.applicationContext
        nativeInstall(this)
    }

    /**
     * Open and validate one tree URI.
     *
     * [persist] asks Android to keep the read/write grant for the next launch.
     * A read-only tree is accepted; the store refuses writes by the provider's
     * own flags. A missing grant is a [SecurityException] so the UI can offer
     * **Reconnect** instead of showing an empty vault.
     */
    fun openTree(treeUri: String, persist: Boolean): Tree {
        val context = installedContext
            ?: throw IllegalStateException("SafVault.install was not called before openTree")
        val uri = Uri.parse(treeUri)
        if (!DocumentsContract.isTreeUri(uri)) {
            throw IllegalArgumentException("not a Storage Access Framework tree URI")
        }
        if (persist) {
            takePersistable(context, uri)
        }
        if (!granted(context, uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)) {
            throw SecurityException("the folder grant was lost; choose the folder again")
        }
        return Tree(
            context.contentResolver,
            uri,
            DocumentsContract.getTreeDocumentId(uri),
        )
    }

    /**
     * The `ACTION_OPEN_DOCUMENT_TREE` result, validated.
     *
     * `EXTRA_LOADING` means DocumentsUI is still materialising the folder; the
     * provider cannot list it yet, so the picker slice reports "try again"
     * rather than opening a half-visible tree. A cancelled picker returns
     * `null`.
     */
    @Suppress("unused") // Used by the tree picker in the settings slice.
    fun openFromResult(result: Intent, persist: Boolean): Tree? {
        if (result.getBooleanExtra(DocumentsContract.EXTRA_LOADING, false)) {
            throw IllegalStateException("Android is still loading the chosen folder; try again")
        }
        val uri = result.data ?: return null
        return openTree(uri.toString(), persist)
    }

    /** [GRANT_READ] / [GRANT_WRITE] bits for a persisted tree, or zero. */
    @Suppress("unused") // Read by Settings through the Rust bridge.
    fun grantStatus(treeUri: String): Int {
        val context = installedContext ?: return 0
        val uri = Uri.parse(treeUri)
        var bits = 0
        for (permission in context.contentResolver.persistedUriPermissions) {
            if (permission.uri != uri) {
                continue
            }
            if (permission.isReadPermission) {
                bits = bits or GRANT_READ
            }
            if (permission.isWritePermission) {
                bits = bits or GRANT_WRITE
            }
        }
        return bits
    }

    /**
     * Release the persisted grant. This only forgets Android's permission; it
     * never deletes a document, so the person's folder is untouched.
     */
    @Suppress("unused") // Called by the Settings "Remove" row.
    fun release(treeUri: String): Boolean {
        val context = installedContext ?: return false
        val uri = Uri.parse(treeUri)
        val both = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        for (mode in intArrayOf(both, Intent.FLAG_GRANT_READ_URI_PERMISSION, Intent.FLAG_GRANT_WRITE_URI_PERMISSION)) {
            try {
                context.contentResolver.releasePersistableUriPermission(uri, mode)
                return true
            } catch (_: SecurityException) {
                // Try the narrower mode; a read-only tree has no write grant.
            }
        }
        return false
    }

    private fun takePersistable(context: Context, uri: Uri) {
        val both = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        try {
            context.contentResolver.takePersistableUriPermission(uri, both)
            return
        } catch (_: SecurityException) {
            // Not a write grant (or already persisted); try read-only below.
        }
        try {
            context.contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        } catch (_: SecurityException) {
            // The provider does not offer a persistable grant; the transient
            // grant still serves this run and Reconnect is the honest fallback.
        }
    }

    private fun granted(context: Context, uri: Uri, flag: Int): Boolean =
        context.checkUriPermission(uri, Process.myPid(), Process.myUid(), flag) ==
            PackageManager.PERMISSION_GRANTED

    /**
     * One opened tree. Every function takes a document id, never a path or a
     * URI: [documentUri] builds the proper `document` URI **under the tree**
     * with [DocumentsContract.buildDocumentUriUsingTree], which is what a
     * provider requires for tree-scoped access. Passing a tree URI where a
     * document URI belongs (or the reverse) is the classic SAF mistake and
     * usually answers an empty cursor.
     */
    class Tree internal constructor(
        private val resolver: ContentResolver,
        private val treeUri: Uri,
        private val rootId: String,
    ) {
        /** The selected folder's document id. */
        fun rootDocumentId(): String = rootId

        /**
         * Direct children, one query. Rows are
         * `id\0name\0mime\0flags\0size\0lastModified`; the separator is NUL,
         * which a POSIX file name cannot contain, so no display name can
         * forge a field boundary.
         *
         * A child marked [DocumentsContract.Document.FLAG_PARTIAL] is still
         * being fetched by the provider; its bytes are incomplete, so it is
         * omitted until a later listing has the whole document. The store's
         * explicit **Refresh** is the trigger for that later listing.
         */
        fun list(parentDocId: String): Array<String> {
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocId)
            val rows = ArrayList<String>()
            resolver.query(children, PROJECTION, null, null, null)?.use { cursor ->
                while (cursor.moveToNext()) {
                    val id = cursor.getString(COLUMN_ID) ?: continue
                    val name = cursor.getString(COLUMN_NAME) ?: continue
                    val mime = cursor.getString(COLUMN_MIME) ?: ""
                    val flags = if (cursor.isNull(COLUMN_FLAGS)) 0 else cursor.getInt(COLUMN_FLAGS)
                    if (flags and DocumentsContract.Document.FLAG_PARTIAL != 0) {
                        continue
                    }
                    val size = if (cursor.isNull(COLUMN_SIZE)) 0L else cursor.getLong(COLUMN_SIZE).coerceAtLeast(0L)
                    val modified = if (cursor.isNull(COLUMN_MODIFIED)) 0L else cursor.getLong(COLUMN_MODIFIED)
                    rows.add(encode(id, name, mime, flags.toLong(), size, modified))
                }
            } ?: throw IOException("the folder provider returned no listing")
            return rows.toTypedArray()
        }

        /** Read one document's bytes. */
        fun read(docId: String): ByteArray {
            val descriptor = resolver.openFileDescriptor(documentUri(docId), "r")
                ?: throw FileNotFoundException("document $docId cannot be opened")
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { stream ->
                return stream.readBytes()
            }
        }

        /**
         * Replace one document's bytes in place.
         *
         * `"wt"` truncates; there is no temp document or atomic replace in
         * SAF, which is why the store reports `atomic_write == false`.
         */
        fun write(docId: String, bytes: ByteArray): Boolean {
            val descriptor = resolver.openFileDescriptor(documentUri(docId), "wt")
                ?: throw FileNotFoundException("document $docId cannot be written")
            ParcelFileDescriptor.AutoCloseOutputStream(descriptor).use { stream ->
                stream.write(bytes)
            }
            return true
        }

        /** Create a file or folder and return its listing row. */
        fun create(parentDocId: String, name: String, isDir: Boolean): String {
            val mime = if (isDir) {
                DocumentsContract.Document.MIME_TYPE_DIR
            } else {
                mimeFor(name)
            }
            val created = DocumentsContract.createDocument(
                resolver,
                documentUri(parentDocId),
                mime,
                name,
            ) ?: throw IOException("the folder provider refused to create $name")
            val id = DocumentsContract.getDocumentId(created)
            val stat = statFields(id)
            return encode(id, name, mime, stat.flags, stat.size, stat.modified)
        }

        /** Rename in place and return the (possibly new) document id. */
        fun rename(docId: String, name: String): String {
            val renamed = DocumentsContract.renameDocument(resolver, documentUri(docId), name)
                ?: throw IOException("the folder provider refused to rename $docId")
            return DocumentsContract.getDocumentId(renamed)
        }

        /** Delete one document or empty folder. */
        fun delete(docId: String): Boolean =
            DocumentsContract.deleteDocument(resolver, documentUri(docId))

        /** Metadata row: `isDir(0|1)\0flags\0size\0lastModified`. */
        fun stat(docId: String): String {
            val stat = statFields(docId)
            return "${if (stat.isDir) "1" else "0"}\u0000${stat.flags}\u0000${stat.size}\u0000${stat.modified}"
        }

        private class StatFields(
            val isDir: Boolean,
            val flags: Long,
            val size: Long,
            val modified: Long,
        )

        private fun statFields(docId: String): StatFields {
            val uri = documentUri(docId)
            resolver.query(uri, PROJECTION, null, null, null)?.use { cursor ->
                if (!cursor.moveToFirst()) {
                    throw FileNotFoundException("document $docId is gone")
                }
                val mime = cursor.getString(COLUMN_MIME) ?: ""
                val flags = if (cursor.isNull(COLUMN_FLAGS)) 0 else cursor.getInt(COLUMN_FLAGS)
                val size = if (cursor.isNull(COLUMN_SIZE)) 0L else cursor.getLong(COLUMN_SIZE).coerceAtLeast(0L)
                val modified = if (cursor.isNull(COLUMN_MODIFIED)) 0L else cursor.getLong(COLUMN_MODIFIED)
                return StatFields(
                    mime == DocumentsContract.Document.MIME_TYPE_DIR,
                    flags.toLong(),
                    size,
                    modified,
                )
            }
            throw IOException("the folder provider returned no metadata for $docId")
        }

        private fun documentUri(docId: String): Uri =
            DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)

        private fun encode(
            id: String,
            name: String,
            mime: String,
            flags: Long,
            size: Long,
            modified: Long,
        ): String = "$id\u0000$name\u0000$mime\u0000$flags\u0000$size\u0000$modified"

        private fun mimeFor(name: String): String {
            val extension = name.substringAfterLast('.', "").lowercase()
            return when (extension) {
                "md", "markdown" -> "text/markdown"
                "excalidraw" -> "application/json"
                else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                    ?: "application/octet-stream"
            }
        }
    }
}
