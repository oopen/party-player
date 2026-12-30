package app.partyplayer.master

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.database.Cursor
import android.net.Uri
import android.provider.DocumentsContract
import androidx.activity.result.ActivityResult
import androidx.annotation.Keep
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.UUID

@Keep
@TauriPlugin
class SafPlugin(private val hostActivity: Activity) : Plugin(hostActivity) {
  private data class ScanSession(
    val treeUri: Uri,
    val queue: ArrayDeque<Pair<String, Int>> = ArrayDeque(),
    val pendingEntries: ArrayDeque<JSObject> = ArrayDeque(),
    val visited: MutableSet<String> = HashSet(),
    var entriesScanned: Int = 0,
    var error: String? = null
  )

  private val scanSessions = HashMap<String, ScanSession>()
  private val openDescriptors = HashMap<String, android.os.ParcelFileDescriptor>()

  @Keep
  @InvokeArg
  class TreeArgs {
    lateinit var treeUri: String
  }

  @Keep
  @InvokeArg
  class ScanTreeArgs {
    lateinit var treeUri: String
    var cursor: String? = null
  }

  @Keep
  @InvokeArg
  class OpenDocumentArgs {
    lateinit var treeUri: String
    lateinit var documentId: String
  }

  @Keep
  @InvokeArg
  class ReleaseDocumentFdArgs {
    lateinit var token: String
  }

  @Command
  fun pickTree(invoke: Invoke) {
    hostActivity.runOnUiThread {
      try {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
          addFlags(
            Intent.FLAG_GRANT_READ_URI_PERMISSION or
              Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or
              Intent.FLAG_GRANT_PREFIX_URI_PERMISSION
          )
        }
        startActivityForResult(invoke, intent, "onPickTreeResult")
      } catch (_: ActivityNotFoundException) {
        invoke.reject(
          "System folder picker is unavailable on this device. Try opening a folder from the Files app.",
          "PICKER_UNAVAILABLE"
        )
      } catch (error: Throwable) {
        invoke.reject(
          "Could not open the system folder picker: ${error.message ?: "unknown error"}",
          "PICKER_FAILED"
        )
      }
    }
  }

  @ActivityCallback
  fun onPickTreeResult(invoke: Invoke, result: ActivityResult) {
    if (result.resultCode != Activity.RESULT_OK) {
      val cancelled = JSObject()
      cancelled.put("cancelled", true)
      invoke.resolve(cancelled)
      return
    }
    val treeUri = result.data?.data
    if (treeUri == null) {
      invoke.reject("The folder picker did not return a folder.")
      return
    }
    try {
      hostActivity.contentResolver.takePersistableUriPermission(
        treeUri,
        Intent.FLAG_GRANT_READ_URI_PERMISSION
      )
    } catch (error: SecurityException) {
      invoke.reject(
        "Folder access permission could not be saved. Choose a local storage folder and allow access.",
        "PERMISSION_DENIED"
      )
      return
    } catch (error: Throwable) {
      invoke.reject(
        "Folder access permission could not be saved: ${error.message ?: "unknown error"}",
        "PERMISSION_FAILED"
      )
      return
    }
    val response = JSObject()
    response.put("cancelled", false)
    response.put("uri", treeUri.toString())
    response.put("name", treeDisplayName(treeUri))
    invoke.resolve(response)
  }

  @Command
  fun hasTreePermission(invoke: Invoke) {
    val args = invoke.parseArgs(TreeArgs::class.java)
    val treeUri = parseUri(args.treeUri)
    if (treeUri == null) {
      invoke.reject("Invalid document tree URI.")
      return
    }
    val response = JSObject()
    response.put("granted", hasPersistedReadPermission(treeUri))
    invoke.resolve(response)
  }

  @Command
  fun releaseTree(invoke: Invoke) {
    val args = invoke.parseArgs(TreeArgs::class.java)
    val treeUri = parseUri(args.treeUri)
    if (treeUri != null) {
      try {
        hostActivity.contentResolver.releasePersistableUriPermission(
          treeUri,
          Intent.FLAG_GRANT_READ_URI_PERMISSION
        )
      } catch (_: SecurityException) {
      } catch (_: IllegalArgumentException) {
      } catch (_: Throwable) {
      }
    }
    invoke.resolve()
  }

  @Command
  fun scanTree(invoke: Invoke) {
    val args = invoke.parseArgs(ScanTreeArgs::class.java)
    val treeUri = parseUri(args.treeUri)
    if (treeUri == null) {
      invoke.reject("Invalid document tree URI.")
      return
    }
    val providedCursor = args.cursor?.takeIf { it.isNotBlank() }
    val session: Pair<String, ScanSession>? = synchronized(scanSessions) {
      if (providedCursor != null) {
        scanSessions[providedCursor]?.let { existing -> providedCursor to existing }
      } else {
        if (!hasPersistedReadPermission(treeUri)) {
          val revoked = JSObject()
          revoked.put("entries", JSArray())
          revoked.put("done", true)
          revoked.put(
            "error",
            "Folder access was revoked. Pick the folder again to re-authorize it."
          )
          invoke.resolve(revoked)
          return
        }
        val rootDocumentId = try {
          DocumentsContract.getTreeDocumentId(treeUri)
        } catch (error: Throwable) {
          invoke.reject("Invalid document tree URI.")
          return
        }
        val scanId = UUID.randomUUID().toString()
        val created = ScanSession(treeUri)
        created.visited.add("$TREE_ID_PREFIX$rootDocumentId")
        created.queue.add(rootDocumentId to 0)
        scanSessions[scanId] = created
        scanId to created
      }
    }
    if (session == null) {
      val expired = JSObject()
      expired.put("entries", JSArray())
      expired.put("done", true)
      expired.put("error", "The folder scan session expired. Try again.")
      invoke.resolve(expired)
      return
    }
    val (scanId, active) = session
    val result = buildScanBatch(scanId, active)
    invoke.resolve(result)
  }

  private fun buildScanBatch(scanId: String, session: ScanSession): JSObject {
    val entries = JSArray()
    val resolver = hostActivity.contentResolver
    val projection = arrayOf(
      DocumentsContract.Document.COLUMN_DOCUMENT_ID,
      DocumentsContract.Document.COLUMN_DISPLAY_NAME,
      DocumentsContract.Document.COLUMN_MIME_TYPE,
      DocumentsContract.Document.COLUMN_SIZE,
      DocumentsContract.Document.COLUMN_LAST_MODIFIED,
      DocumentsContract.Document.COLUMN_FLAGS
    )
    while (entries.length() < MAX_BATCH_ENTRIES) {
      while (entries.length() < MAX_BATCH_ENTRIES && session.pendingEntries.isNotEmpty()) {
        entries.put(session.pendingEntries.removeFirst())
      }
      if (entries.length() >= MAX_BATCH_ENTRIES || session.error != null) {
        break
      }
      if (session.queue.isEmpty()) {
        break
      }
      val (parentId, depth) = session.queue.removeFirst()
      if (depth > MAX_DEPTH) {
        continue
      }
      val childrenUri = try {
        DocumentsContract.buildChildDocumentsUriUsingTree(session.treeUri, parentId)
      } catch (_: Throwable) {
        continue
      }
      var cursor: Cursor? = null
      try {
        val queryCursor = resolver.query(childrenUri, projection, null, null, null)
        if (queryCursor == null) {
          continue
        }
        cursor = queryCursor
        val idIndex = queryCursor.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
        val nameIndex = queryCursor.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
        val mimeIndex = queryCursor.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
        val sizeIndex = queryCursor.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)
        val modifiedIndex = queryCursor.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
        val flagsIndex = queryCursor.getColumnIndex(DocumentsContract.Document.COLUMN_FLAGS)
        while (queryCursor.moveToNext()) {
          if (session.entriesScanned >= MAX_SCAN_ENTRIES) {
            session.queue.clear()
            break
          }
          val documentId = if (idIndex >= 0) queryCursor.getString(idIndex) else null
          if (documentId.isNullOrBlank()) {
            continue
          }
          val visitKey = "$TREE_ID_PREFIX$documentId"
          if (!session.visited.add(visitKey)) {
            continue
          }
          val displayName = if (nameIndex >= 0) queryCursor.getString(nameIndex) ?: "" else ""
          val mimeType = if (mimeIndex >= 0) queryCursor.getString(mimeIndex) ?: "" else ""
          val flags = if (flagsIndex >= 0) queryCursor.getLong(flagsIndex) else 0L
          if ((flags and DocumentsContract.Document.FLAG_VIRTUAL_DOCUMENT.toLong()) != 0L) {
            continue
          }
          if (displayName.startsWith(".")) {
            continue
          }
          if (mimeType == DocumentsContract.Document.MIME_TYPE_DIR) {
            if (depth < MAX_DEPTH && !SKIPPED_DIRECTORIES.contains(displayName)) {
              session.queue.add(documentId to depth + 1)
            }
            continue
          }
          if (!isAudioDocument(displayName, mimeType)) {
            continue
          }
          val size = if (sizeIndex >= 0 && !queryCursor.isNull(sizeIndex)) {
            queryCursor.getLong(sizeIndex).coerceAtLeast(0L)
          } else {
            0L
          }
          if (size > MAX_FILE_BYTES) {
            continue
          }
          val modifiedMs = if (modifiedIndex >= 0 && !queryCursor.isNull(modifiedIndex)) {
            queryCursor.getLong(modifiedIndex).coerceAtLeast(0L)
          } else {
            0L
          }
          session.entriesScanned += 1
          val entry = JSObject()
          entry.put("documentId", documentId)
          entry.put("displayName", displayName)
          entry.put("mimeType", mimeType)
          entry.put("size", size)
          entry.put("lastModifiedSecs", modifiedMs / 1000L)
          session.pendingEntries.addLast(entry)
        }
      } catch (error: SecurityException) {
        session.error =
          "Folder access was revoked. Pick the folder again to re-authorize it."
        session.queue.clear()
        session.pendingEntries.clear()
      } catch (_: Throwable) {
        // Skip unreadable child directories and keep scanning bounded.
      } finally {
        try {
          cursor?.close()
        } catch (_: Throwable) {
        }
      }
    }
    while (entries.length() < MAX_BATCH_ENTRIES && session.pendingEntries.isNotEmpty()) {
      entries.put(session.pendingEntries.removeFirst())
    }
    val done = session.error != null ||
      (session.queue.isEmpty() && session.pendingEntries.isEmpty())
    val result = JSObject()
    result.put("entries", entries)
    result.put("done", done)
    if (!done) {
      result.put("cursor", scanId)
    } else {
      synchronized(scanSessions) {
        scanSessions.remove(scanId)
      }
    }
    session.error?.let { message -> result.put("error", message) }
    return result
  }

  @Command
  fun openDocumentFd(invoke: Invoke) {
    val args = invoke.parseArgs(OpenDocumentArgs::class.java)
    val treeUri = parseUri(args.treeUri)
    if (treeUri == null) {
      invoke.reject("Invalid document tree URI.")
      return
    }
    if (!hasPersistedReadPermission(treeUri)) {
      invoke.reject(
        "Folder access was revoked. Pick the folder again to re-authorize it.",
        "PERMISSION_REVOKED"
      )
      return
    }
    val documentUri = try {
      DocumentsContract.buildDocumentUriUsingTree(treeUri, args.documentId)
    } catch (_: Throwable) {
      invoke.reject("Invalid document identifier.")
      return
    }
    if (!DocumentsContract.isDocumentUri(hostActivity, documentUri)) {
      invoke.reject("The document is not part of the selected folder.")
      return
    }
    try {
      val descriptor = hostActivity.contentResolver.openFileDescriptor(documentUri, "r")
      if (descriptor == null) {
        invoke.reject("The storage provider could not open this document.")
        return
      }
      val token = UUID.randomUUID().toString()
      synchronized(openDescriptors) {
        openDescriptors[token] = descriptor
      }
      val result = JSObject()
      result.put("token", token)
      result.put("path", "/proc/self/fd/${descriptor.fd}")
      result.put("size", descriptor.statSize)
      invoke.resolve(result)
    } catch (_: SecurityException) {
      invoke.reject(
        "Folder access was revoked. Pick the folder again to re-authorize it.",
        "PERMISSION_REVOKED"
      )
    } catch (_: java.io.FileNotFoundException) {
      invoke.reject(
        "This document is no longer available in the selected folder.",
        "DOCUMENT_MISSING"
      )
    } catch (error: Throwable) {
      invoke.reject(
        "The storage provider could not open this document: ${error.message ?: "unknown error"}",
        "PROVIDER_ERROR"
      )
    }
  }

  @Command
  fun releaseDocumentFd(invoke: Invoke) {
    val args = invoke.parseArgs(ReleaseDocumentFdArgs::class.java)
    val descriptor = synchronized(openDescriptors) {
      openDescriptors.remove(args.token)
    }
    if (descriptor != null) {
      try {
        descriptor.close()
      } catch (_: Throwable) {
      }
    }
    invoke.resolve()
  }

  private fun parseUri(raw: String): Uri? {
    return try {
      Uri.parse(raw.trim()).takeIf { !it.toString().isBlank() }
    } catch (_: Throwable) {
      null
    }
  }

  private fun hasPersistedReadPermission(treeUri: Uri): Boolean {
    return try {
      hostActivity.contentResolver.persistedUriPermissions.any { permission ->
        permission.isReadPermission && permission.uri.toString() == treeUri.toString()
      }
    } catch (_: Throwable) {
      false
    }
  }

  private fun treeDisplayName(treeUri: Uri): String {
    try {
      val rootId = DocumentsContract.getTreeDocumentId(treeUri)
      val documentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootId)
      hostActivity.contentResolver.query(
        documentUri,
        arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME),
        null,
        null,
        null
      )?.use { cursor ->
        if (cursor.moveToFirst()) {
          val name = cursor.getString(0)
          if (!name.isNullOrBlank()) {
            return name
          }
        }
      }
    } catch (_: Throwable) {
    }
    val decoded = try {
      Uri.decode(treeUri.toString().substringAfterLast("/tree/", ""))
    } catch (_: Throwable) {
      ""
    }
    val candidate = decoded.substringAfterLast(':').substringAfterLast('/').trim()
    return candidate.ifBlank { "Music folder" }
  }

  private fun isAudioDocument(displayName: String, mimeType: String): Boolean {
    val lowerName = displayName.lowercase()
    val extension = lowerName.substringAfterLast('.', "")
    if (AUDIO_EXTENSIONS.contains(extension)) {
      return true
    }
    val lowerMime = mimeType.lowercase()
    return lowerMime.startsWith("audio/") &&
      !lowerMime.contains("playlist") &&
      !lowerName.endsWith(".txt") &&
      !lowerName.endsWith(".json")
  }

  companion object {
    private const val TREE_ID_PREFIX = "tree:"
    private const val MAX_BATCH_ENTRIES = 256
    private const val MAX_SCAN_ENTRIES = 10_000
    private const val MAX_DEPTH = 32
    private const val MAX_FILE_BYTES = 1L shl 30
    private val AUDIO_EXTENSIONS = setOf(
      "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "webm", "mkv"
    )
    private val SKIPPED_DIRECTORIES = setOf(
      "node_modules", "@eaDir", "System Volume Information"
    )
  }
}
