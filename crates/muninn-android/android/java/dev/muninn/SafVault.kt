package dev.muninn

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.ContentResolver
import android.content.pm.PackageManager
import android.database.Cursor
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.Process
import android.provider.DocumentsContract
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.ByteArrayOutputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream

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
 * Rust bridge; [attachTreePicker] gives it the activity's launcher, and
 * [pickTree]/[onTreePickResult] are the `ACTION_OPEN_DOCUMENT_TREE` round trip.
 * [openTree] takes a persistable read/write grant when the person picked the
 * tree; the grant survives a relaunch, and [grantStatus] reports it so Settings
 * can offer **Reconnect** when Android has dropped it (a moved or deleted
 * folder is the common cause). [release] gives the grant back and never deletes
 * a file, and [viewDocument] hands one note or image to another app with a
 * temporary read grant.
 *
 * ## Threads and process death
 *
 * Every operation opens its own descriptor or cursor and closes it again, so no
 * descriptor outlives a call: after process death the tree URI and the
 * provider's document ids are the durable handles, and the next call simply
 * reopens the document. Calls arrive from Rust worker threads; `ContentResolver`
 * is safe to use there.
 */
/**
 * Largest document this bridge materialises, in bytes. A vault note or board is
 * far smaller; the cap stops a hostile or broken provider from handing the app
 * an unbounded `readBytes`, which would OOM the process. Mirrored in
 * `muninn-android-saf`, which checks again before copying into Rust.
 */
private const val MAX_DOCUMENT_BYTES = 64 * 1024 * 1024

/** Most rows one folder listing may return. Mirrored in Rust. */
private const val MAX_LIST_ROWS = 65_536

/** Longest one encoded listing row, in UTF-8 bytes. Mirrored in Rust. */
private const val MAX_ROW_BYTES = 64 * 1024

object SafVault {
    /** The persisted grant allows reading the tree. Mirrored in Rust. */
    private const val GRANT_READ = 1

    /** The persisted grant allows writing the tree. Mirrored in Rust. */
    private const val GRANT_WRITE = 2

    private val PROJECTION = arrayOf(
        DocumentsContract.Document.COLUMN_DOCUMENT_ID,
        DocumentsContract.Document.COLUMN_DISPLAY_NAME,
        DocumentsContract.Document.COLUMN_MIME_TYPE,
        DocumentsContract.Document.COLUMN_FLAGS,
        DocumentsContract.Document.COLUMN_SIZE,
        DocumentsContract.Document.COLUMN_LAST_MODIFIED,
    )

    // Written by install() on the main thread and read by every SAF operation,
    // including Rust worker threads. Without @Volatile a worker has no
    // happens-before edge to the assignment and can see null after install.
    @Volatile
    private var installedContext: Context? = null

    /** JNI: register this singleton with the Rust bridge. */
    private external fun nativeInstall(bridge: Any): Boolean

    /**
     * JNI: deliver one folder-picker outcome.
     *
     * [state] is [PICK_PICKED], [PICK_CANCELLED], [PICK_LOADING] or
     * [PICK_ERROR]. Rust keeps the strings (it owns the caps) and the poll loop
     * answers the waiting Settings surface. Null strings are fields the outcome
     * does not carry.
     */
    private external fun nativeTreePickResult(
        state: Int,
        uri: String?,
        label: String?,
        provider: String?,
        grant: Int,
        error: String?,
    )

    /**
     * Launches `ACTION_OPEN_DOCUMENT_TREE` for this process. The activity
     * installs it before the first frame; a process without an activity (a
     * worker) reports "picker unavailable" instead of crashing.
     */
    @Volatile
    private var treePicker: ((Intent) -> Boolean)? = null

    private val mainHandler = Handler(Looper.getMainLooper())

    /** Picker outcome codes; mirrored in `muninn-android-saf`'s `decode_pick`. */
    private const val PICK_PICKED = 0
    private const val PICK_CANCELLED = 1
    private const val PICK_LOADING = 2
    private const val PICK_ERROR = 3

    /**
     * Called once per process by the activity. Safe to repeat: Rust keeps the
     * first bridge and reports success.
     */
    fun install(context: Context) {
        installedContext = context.applicationContext
        if (!nativeInstall(this)) {
            // A false return means the Rust half is missing or its JNI install
            // failed; every later folder operation would fail at the boundary.
            // Log the failure instead of leaving an unexplained empty UI.
            Log.e("Muninn", "the SAF bridge install failed; folder vaults are unavailable")
        }
    }

    /**
     * Give the singleton a way to start the folder dialog from the activity.
     *
     * [launch] must start `ACTION_OPEN_DOCUMENT_TREE` for its activity result
     * and return false when no picker activity accepted it. It is called on the
     * main thread. The activity calls [onTreePickResult] from `onActivityResult`.
     */
    fun attachTreePicker(launch: (Intent) -> Boolean) {
        treePicker = launch
    }

    /** Drop the activity launcher when the activity goes away. */
    fun detachTreePicker() {
        treePicker = null
    }

    /**
     * JNI (`pickTree`): start the folder dialog.
     *
     * Returns whether a launch was posted. The answer is asynchronous: the
     * activity result reaches [onTreePickResult] and then Rust's queue, which
     * the app's poll drains. A missing launcher is reported through that queue
     * so the Settings surface says why nothing happened.
     */
    fun pickTree(): Boolean {
        val launch = treePicker ?: return false
        // The intent is built here, on the Rust UI thread, which is the Android
        // UI thread; the launch itself is posted so an activity transition can
        // never run inside a frame callback.
        mainHandler.post {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                addFlags(Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
                addFlags(Intent.FLAG_GRANT_PREFIX_URI_PERMISSION)
            }
            val started = try {
                launch(intent)
            } catch (_: ActivityNotFoundException) {
                false
            } catch (_: SecurityException) {
                false
            } catch (_: RuntimeException) {
                false
            }
            if (!started) {
                deliver(PICK_ERROR, error = "no Android folder picker activity is available")
            }
        }
        return true
    }

    /**
     * The activity's `ACTION_OPEN_DOCUMENT_TREE` result.
     *
     * [resultCode] is the activity result; [data] is null on cancellation.
     * A cancelled dialog reports [PICK_CANCELLED], `EXTRA_LOADING` reports
     * [PICK_LOADING], and a provider that kept no persistable read grant is
     * [PICK_ERROR]: a descriptor that dies at the next relaunch is worse than
     * "choose the folder again".
     */
    fun onTreePickResult(resultCode: Int, data: Intent?) {
        if (resultCode != Activity.RESULT_OK || data == null) {
            deliver(PICK_CANCELLED)
            return
        }
        if (data.getBooleanExtra(DocumentsContract.EXTRA_LOADING, false)) {
            deliver(PICK_LOADING)
            return
        }
        val uri = data.data
        if (uri == null) {
            deliver(PICK_CANCELLED)
            return
        }
        if (!DocumentsContract.isTreeUri(uri)) {
            deliver(PICK_ERROR, error = "Android returned a document, not a folder")
            return
        }
        val context = installedContext
        if (context == null) {
            deliver(PICK_ERROR, error = "SafVault.install was not called before the picker")
            return
        }
        try {
            val bits = takePersistable(context, uri)
            if ((bits and GRANT_READ) == 0) {
                deliver(
                    PICK_ERROR,
                    error = "Android did not persist the folder grant; choose the folder again",
                )
                return
            }
            deliver(
                PICK_PICKED,
                uri = uri.toString(),
                label = labelFor(context, uri),
                provider = uri.authority ?: "",
                grant = bits,
            )
        } catch (e: SecurityException) {
            deliver(PICK_ERROR, error = e.message ?: "the folder grant was refused")
        } catch (e: RuntimeException) {
            deliver(PICK_ERROR, error = e.message ?: e.javaClass.simpleName)
        }
    }

    /**
     * Hand one document to another app with `ACTION_VIEW`.
     *
     * A SAF tree has no local path, so this is the attachment path: the
     * provider's document URI with a temporary read grant. Returns false when
     * no app accepted it.
     */
    fun viewDocument(treeUri: String, docId: String): Boolean {
        val context = installedContext ?: return false
        val tree = Uri.parse(treeUri)
        if (!DocumentsContract.isTreeUri(tree)) {
            return false
        }
        val document = DocumentsContract.buildDocumentUriUsingTree(tree, docId)
        val mime = mimeOf(context, document) ?: "*/*"
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(document, mime)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            context.startActivity(intent)
            true
        } catch (_: ActivityNotFoundException) {
            false
        } catch (_: RuntimeException) {
            false
        }
    }

    /** The folder's display name, or its last URI segment when the provider has none. */
    private fun labelFor(context: Context, uri: Uri): String = try {
        val document = DocumentsContract.buildDocumentUriUsingTree(
            uri,
            DocumentsContract.getTreeDocumentId(uri),
        )
        context.contentResolver.query(
            document,
            arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME),
            null,
            null,
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst() && !cursor.isNull(0)) cursor.getString(0) else null
        } ?: uri.lastPathSegment ?: ""
    } catch (_: RuntimeException) {
        uri.lastPathSegment ?: ""
    }

    /** One document's provider MIME type, if it reports one. */
    private fun mimeOf(context: Context, document: Uri): String? = try {
        context.contentResolver.query(
            document,
            arrayOf(DocumentsContract.Document.COLUMN_MIME_TYPE),
            null,
            null,
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst() && !cursor.isNull(0)) cursor.getString(0) else null
        }
    } catch (_: RuntimeException) {
        null
    }

    /** Queue one outcome for Rust; the app's poll drains it. */
    private fun deliver(
        state: Int,
        uri: String? = null,
        label: String? = null,
        provider: String? = null,
        grant: Int = 0,
        error: String? = null,
    ) {
        nativeTreePickResult(state, uri, label, provider, grant, error)
    }

    /**
     * Open and validate one tree URI.
     *
     * [persist] asks Android to keep the read/write grant for the next launch.
     * A read-only tree is accepted; the store refuses writes by the provider's
     * own flags. When [persist] is true the call reads the grant back from
     * [ContentResolver.getPersistedUriPermissions] and refuses to report
     * success when Android kept no persistable read grant: a descriptor that
     * dies at the next relaunch is worse than "choose the folder again". A
     * missing runtime grant is a [SecurityException] so the UI can offer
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
            val persisted = takePersistable(context, uri)
            if ((persisted and GRANT_READ) == 0) {
                throw SecurityException(
                    "Android did not persist the folder grant; choose the folder again",
                )
            }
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

    /** [GRANT_READ] / [GRANT_WRITE] bits for a persisted tree, or zero. */
    @Suppress("unused") // Read by Settings through the Rust bridge.
    fun grantStatus(treeUri: String): Int {
        val context = installedContext ?: return 0
        return persistedGrant(context, Uri.parse(treeUri))
    }

    /**
     * The bits Android actually persisted for [uri], read back from
     * [ContentResolver.getPersistedUriPermissions]. This is the authority:
     * `takePersistableUriPermission` returning without throwing does not prove
     * the provider kept a grant, and a descriptor without one cannot be reopened
     * after a relaunch.
     */
    private fun persistedGrant(context: Context, uri: Uri): Int {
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

    /**
     * Take the widest persistable grant the provider offers and report the bits
     * Android actually kept. A provider that only offers a transient grant
     * returns zero; [openTree] refuses that when persistence was requested.
     */
    private fun takePersistable(context: Context, uri: Uri): Int {
        val both = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        if (!takePersistableMode(context, uri, both)) {
            // Not a write grant (or already persisted read-only); try the
            // narrower mode. The readback below is the authority either way.
            takePersistableMode(context, uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        return persistedGrant(context, uri)
    }

    /** One `takePersistableUriPermission` attempt; a refusal is not fatal. */
    private fun takePersistableMode(context: Context, uri: Uri, mode: Int): Boolean =
        try {
            context.contentResolver.takePersistableUriPermission(uri, mode)
            true
        } catch (_: SecurityException) {
            false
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
         * Columns are looked up by name, never by position: a provider may
         * return the projection in another order or omit an optional column,
         * and a positional read would put a name into size or flags.
         *
         * A child marked [DocumentsContract.Document.FLAG_PARTIAL] is still
         * being fetched. Its flag travels with the row and the Rust store owns
         * the decision: it hides the document from listings, answers
         * `WouldBlock` on a read, and clears the flag on a later listing that
         * reports it complete. Filtering here as well would hide the only row
         * that can refresh the cached flag.
         *
         * The row count and encoded row length are capped so a hostile or
         * broken provider cannot exhaust the app's memory.
         */
        fun list(parentDocId: String): Array<String> {
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocId)
            val rows = ArrayList<String>()
            resolver.query(children, PROJECTION, null, null, null)?.use { cursor ->
                val idIndex = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
                val nameIndex =
                    cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                if (idIndex < 0 || nameIndex < 0) {
                    throw IOException("the folder provider omitted the document id or name column")
                }
                val mimeIndex =
                    cursor.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
                while (cursor.moveToNext()) {
                    if (rows.size >= MAX_LIST_ROWS) {
                        throw IOException(
                            "the folder provider returned more than $MAX_LIST_ROWS rows",
                        )
                    }
                    val id = cursor.getString(idIndex) ?: continue
                    val name = cursor.getString(nameIndex) ?: continue
                    val mime = optionalString(cursor, mimeIndex, "")
                    val flags = optionalLong(cursor, DocumentsContract.Document.COLUMN_FLAGS)
                    val size = optionalLong(cursor, DocumentsContract.Document.COLUMN_SIZE)
                        .coerceAtLeast(0L)
                    val modified =
                        optionalLong(cursor, DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                    val row = encode(id, name, mime, flags, size, modified)
                    if (row.toByteArray(Charsets.UTF_8).size > MAX_ROW_BYTES) {
                        throw IOException("a folder row exceeds the $MAX_ROW_BYTES byte limit")
                    }
                    rows.add(row)
                }
            } ?: throw IOException("the folder provider returned no listing")
            return rows.toTypedArray()
        }

        /** Read one document's bytes, bounded by [MAX_DOCUMENT_BYTES]. */
        fun read(docId: String): ByteArray {
            val descriptor = resolver.openFileDescriptor(documentUri(docId), "r")
                ?: throw FileNotFoundException("document $docId cannot be opened")
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { stream ->
                return readBounded(stream, docId)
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
            var cleanupUri = created
            try {
                var id = DocumentsContract.getDocumentId(created)
                var stat = statFields(id)
                // Providers append an extension for a known MIME type. The
                // vault addresses files by exact name, so insist on the
                // requested name and verify what the provider actually stored.
                if (stat.name != name) {
                    val renamed = DocumentsContract.renameDocument(
                        resolver,
                        documentUri(id),
                        name,
                    ) ?: throw IOException("the folder provider refused to name $name")
                    cleanupUri = renamed
                    id = DocumentsContract.getDocumentId(renamed)
                    stat = statFields(id)
                    if (stat.name != name) {
                        throw IOException(
                            "the folder provider named $name as ${stat.name}",
                        )
                    }
                }
                // Some providers omit the optional MIME column on stat. A
                // just-created folder must still carry the requested folder
                // MIME so Rust classifies it as a folder, not a file.
                val storedMime = if (stat.mime.isBlank()) mime else stat.mime
                return encode(id, stat.name, storedMime, stat.flags, stat.size, stat.modified)
            } catch (e: Exception) {
                try {
                    DocumentsContract.deleteDocument(resolver, cleanupUri)
                } catch (_: Exception) {
                    // Best effort: the original failure is what the caller must see.
                }
                throw e
            }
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
            val name: String,
            val mime: String,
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
                val nameIndex =
                    cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                val name = optionalString(cursor, nameIndex, "")
                val mimeIndex =
                    cursor.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
                val mime = optionalString(cursor, mimeIndex, "")
                val flags = optionalLong(cursor, DocumentsContract.Document.COLUMN_FLAGS)
                val size = optionalLong(cursor, DocumentsContract.Document.COLUMN_SIZE)
                    .coerceAtLeast(0L)
                val modified =
                    optionalLong(cursor, DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                return StatFields(
                    name,
                    mime,
                    mime == DocumentsContract.Document.MIME_TYPE_DIR,
                    flags,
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
                // A JSON MIME makes Android providers append ".json" to a
                // board created as "<name>.excalidraw". The opaque stream type
                // keeps the requested extension; the exact-name check above
                // still verifies and renames when a provider appends one anyway.
                "excalidraw" -> "application/octet-stream"
                else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                    ?: "application/octet-stream"
            }
        }
    }
}

/**
 * Read [stream] to the end, refusing more than [MAX_DOCUMENT_BYTES].
 * `readBytes()` would trust the provider's size and can allocate until the
 * process is killed.
 */
private fun readBounded(stream: InputStream, docId: String): ByteArray {
    val out = ByteArrayOutputStream()
    val buffer = ByteArray(16 * 1024)
    var total = 0
    while (true) {
        val read = stream.read(buffer)
        if (read < 0) {
            break
        }
        total += read
        if (total > MAX_DOCUMENT_BYTES) {
            throw IOException("document $docId exceeds the $MAX_DOCUMENT_BYTES byte limit")
        }
        out.write(buffer, 0, read)
    }
    return out.toByteArray()
}

/** One optional column as a long; an absent or null column is zero. */
private fun optionalLong(cursor: Cursor, column: String): Long {
    val index = cursor.getColumnIndex(column)
    return if (index < 0 || cursor.isNull(index)) 0L else cursor.getLong(index)
}

/** One optional column as a string; an absent column is [fallback]. */
private fun optionalString(cursor: Cursor, index: Int, fallback: String): String {
    if (index < 0 || cursor.isNull(index)) {
        return fallback
    }
    return cursor.getString(index) ?: fallback
}
