package app.partyplayer.master

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.database.Cursor
import android.net.Uri
import android.provider.DocumentsContract
import android.util.Log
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
    val rootDocumentId: String,
    val queue: ArrayDeque<Pair<String, Int>> = ArrayDeque(),
    val pendingEntries: ArrayDeque<JSObject> = ArrayDeque(),
    val visited: MutableSet<String> = HashSet(),
    var entriesScanned: Int = 0,
    var error: String? = null,
    var errorCode: String? = null
  )

  private val scanSessions = HashMap<String, ScanSession>()
  private val openDescriptors = HashMap<String, android.os.ParcelFileDescriptor>()
  // Tree identity -> tree URI granted by the picker during this app session. This bridges
  // providers whose persisted-permission list lags behind a successful takePersistableUriPermission.
  private val sessionGrantedTrees = HashMap<String, Uri>()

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
        Log.w(TAG, "Folder picker unavailable")
        invoke.reject(
          "System folder picker is unavailable on this device. Try opening a folder from the Files app.",
          "PICKER_UNAVAILABLE"
        )
      } catch (error: Throwable) {
        Log.w(TAG, "Could not open folder picker: ${error.message ?: "unknown error"}")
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
    val data = result.data
    val treeUri = data?.data
    if (data == null || treeUri == null) {
      Log.w(TAG, "Picker result did not include a folder URI")
      invoke.reject("The folder picker did not return a folder.", "PICKER_NO_URI")
      return
    }
    val treeId = treeDocumentId(treeUri)
    if (treeId == null) {
      Log.w(TAG, "Picker returned a non-tree URI authority=${safeAuthority(treeUri)}")
      invoke.reject(
        "The folder picker returned an invalid folder URI.",
        "INVALID_TREE_URI"
      )
      return
    }
    val resultFlags = data.flags and (
      Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
    )
    val takeFlags = resultFlags or Intent.FLAG_GRANT_READ_URI_PERMISSION
    val persistableFlag = (data.flags and Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION) != 0
    Log.d(
      TAG,
      "Picked tree authority=${safeAuthority(treeUri)} treeId=$treeId " +
        "resultFlags=$resultFlags takeFlags=$takeFlags persistableFlag=$persistableFlag"
    )
    try {
      hostActivity.contentResolver.takePersistableUriPermission(treeUri, takeFlags)
    } catch (error: SecurityException) {
      val message = error.message.orEmpty().lowercase()
      val unsupported = !persistableFlag ||
        message.contains("persistable") ||
        message.contains("not supported") ||
        message.contains("unsupported")
      Log.w(
        TAG,
        "takePersistableUriPermission failed stage=take authority=${safeAuthority(treeUri)} " +
          "treeId=$treeId unsupported=$unsupported message=${error.message ?: "unknown error"}"
      )
      if (unsupported) {
        invoke.reject(
          "This storage provider does not support keeping folder access. Pick a folder on this device instead.",
          "PERSISTABLE_UNSUPPORTED"
        )
      } else {
        invoke.reject(
          "Folder access was denied. Choose a local storage folder and allow access.",
          "PERMISSION_DENIED"
        )
      }
      return
    } catch (error: IllegalArgumentException) {
      Log.w(
        TAG,
        "takePersistableUriPermission rejected tree stage=take authority=${safeAuthority(treeUri)} " +
          "treeId=$treeId message=${error.message ?: "unknown error"}"
      )
      invoke.reject(
        "This storage provider does not support keeping folder access. Pick a folder on this device instead.",
        "PERSISTABLE_UNSUPPORTED"
      )
      return
    } catch (error: Throwable) {
      Log.w(
        TAG,
        "takePersistableUriPermission failed stage=take authority=${safeAuthority(treeUri)} " +
          "treeId=$treeId message=${error.message ?: "unknown error"}"
      )
      invoke.reject(
        "Folder access permission could not be saved. Try choosing a local storage folder again.",
        "PERMISSION_FAILED"
      )
      return
    }

    val persistedUri = findPersistedReadPermissionUri(treeUri)
    logPersistedPermissions("after-pick")
    if (persistedUri == null) {
      Log.w(
        TAG,
        "takePersistableUriPermission succeeded but persisted grant is not visible yet; " +
          "using session grant authority=${safeAuthority(treeUri)} treeId=$treeId"
      )
    } else {
      Log.d(
        TAG,
        "Persisted permission verified authority=${safeAuthority(persistedUri)} " +
          "treeId=${treeDocumentId(persistedUri) ?: treeId}"
      )
    }
    val canonicalTreeUri = persistedUri ?: treeUri
    rememberSessionGrant(canonicalTreeUri)
    val response = JSObject()
    response.put("cancelled", false)
    response.put("uri", canonicalTreeUri.toString())
    response.put("name", treeDisplayName(canonicalTreeUri))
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
    response.put("granted", hasReadAccess(treeUri))
    invoke.resolve(response)
  }

  @Command
  fun releaseTree(invoke: Invoke) {
    val args = invoke.parseArgs(TreeArgs::class.java)
    val treeUri = parseUri(args.treeUri)
    if (treeUri != null) {
      val targetIdentity = treeIdentity(treeUri)
      if (targetIdentity == null) {
        Log.w(TAG, "Ignoring release for non-tree URI authority=${safeAuthority(treeUri)}")
      } else {
        val matching = try {
          hostActivity.contentResolver.persistedUriPermissions.filter { permission ->
            treeIdentity(permission.uri) == targetIdentity
          }
        } catch (error: Throwable) {
          Log.w(TAG, "Could not list persisted permissions during release: ${error.message ?: "unknown error"}")
          emptyList<android.content.UriPermission>()
        }
        var released = 0
        for (permission in matching) {
          val flags = (if (permission.isReadPermission) Intent.FLAG_GRANT_READ_URI_PERMISSION else 0) or
            (if (permission.isWritePermission) Intent.FLAG_GRANT_WRITE_URI_PERMISSION else 0)
          if (flags == 0) {
            continue
          }
          try {
            hostActivity.contentResolver.releasePersistableUriPermission(permission.uri, flags)
            released += 1
          } catch (error: SecurityException) {
            Log.w(TAG, "Could not release persisted permission: ${error.message ?: "unknown error"}")
          } catch (error: IllegalArgumentException) {
            Log.w(TAG, "Provider rejected persisted permission release: ${error.message ?: "unknown error"}")
          } catch (error: Throwable) {
            Log.w(TAG, "Persisted permission release failed: ${error.message ?: "unknown error"}")
          }
        }
        Log.d(
          TAG,
          "Released tree authority=${safeAuthority(treeUri)} treeId=${treeDocumentId(treeUri) ?: "unknown"} " +
            "matched=$released"
        )
      }
      forgetSessionGrant(treeUri)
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
        val rootDocumentId = rawTreeDocumentId(treeUri)
        if (rootDocumentId == null) {
          invoke.reject("Invalid document tree URI.")
          return
        }
        val effectiveTreeUri = findPersistedReadPermissionUri(treeUri) ?: sessionGrantUri(treeUri) ?: treeUri
        val hasPersisted = hasPersistedReadPermission(treeUri)
        val hasSession = hasSessionGrant(treeUri)
        Log.d(
          TAG,
          "Scan start authority=${safeAuthority(effectiveTreeUri)} " +
            "treeId=${treeDocumentId(treeUri) ?: "unknown"} persisted=$hasPersisted session=$hasSession"
        )
        val scanId = UUID.randomUUID().toString()
        val created = ScanSession(effectiveTreeUri, rootDocumentId)
        created.visited.add("$TREE_ID_PREFIX$rootDocumentId")
        created.queue.add(rootDocumentId to 0)
        scanSessions[scanId] = created
        scanId to created
      }
    }
    if (session == null) {
      Log.w(TAG, "Folder scan session expired")
      val expired = JSObject()
      expired.put("entries", JSArray())
      expired.put("done", true)
      expired.put("error", "The folder scan session expired. Try again.")
      expired.put("errorCode", ERROR_SCAN_EXPIRED)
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
      val isTreeRoot = depth == 0 || parentId == session.rootDocumentId
      val childrenUri = try {
        DocumentsContract.buildChildDocumentsUriUsingTree(session.treeUri, parentId)
      } catch (error: Throwable) {
        Log.w(
          TAG,
          "Could not build children URI depth=$depth root=$isTreeRoot " +
            "message=${error.message ?: "unknown error"}"
        )
        if (isTreeRoot) {
          setSessionError(session, ERROR_PROVIDER, PROVIDER_SCAN_MESSAGE)
        }
        continue
      }
      var cursor: Cursor? = null
      try {
        val queryCursor = resolver.query(childrenUri, projection, null, null, null)
        if (queryCursor == null) {
          Log.w(TAG, "Provider returned no cursor depth=$depth root=$isTreeRoot")
          if (isTreeRoot) {
            setSessionError(session, ERROR_PROVIDER, PROVIDER_SCAN_MESSAGE)
          }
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
        if (isTreeRoot) {
          Log.w(
            TAG,
            "SecurityException querying tree root authority=${safeAuthority(session.treeUri)} " +
              "treeId=${treeDocumentId(session.treeUri) ?: "unknown"}; access revoked"
          )
          forgetSessionGrant(session.treeUri)
          setSessionError(session, ERROR_PERMISSION_REVOKED, REVOKED_MESSAGE)
        } else {
          Log.w(
            TAG,
            "Skipping unreadable child directory depth=$depth: ${error.message ?: "security exception"}"
          )
        }
      } catch (error: UnsupportedOperationException) {
        if (isTreeRoot) {
          Log.w(
            TAG,
            "Provider does not support document tree queries depth=$depth: " +
              "${error.message ?: "unsupported operation"}"
          )
          setSessionError(session, ERROR_SCAN_UNSUPPORTED, UNSUPPORTED_SCAN_MESSAGE)
        } else {
          Log.w(
            TAG,
            "Skipping child directory unsupported by provider depth=$depth: " +
              "${error.message ?: "unsupported operation"}"
          )
        }
      } catch (error: Throwable) {
        if (isTreeRoot) {
          Log.w(
            TAG,
            "Provider failed to query tree root depth=$depth: ${error.message ?: "unknown error"}"
          )
          setSessionError(session, ERROR_PROVIDER, PROVIDER_SCAN_MESSAGE)
        } else {
          Log.w(
            TAG,
            "Skipping unreadable child directory depth=$depth: ${error.message ?: "unknown error"}"
          )
        }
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
    session.error?.let { message ->
      result.put("error", message)
      session.errorCode?.let { code -> result.put("errorCode", code) }
    }
    return result
  }

  private fun setSessionError(session: ScanSession, code: String, message: String) {
    session.errorCode = code
    session.error = message
    session.queue.clear()
    session.pendingEntries.clear()
  }

  @Command
  fun openDocumentFd(invoke: Invoke) {
    val args = invoke.parseArgs(OpenDocumentArgs::class.java)
    val treeUri = parseUri(args.treeUri)
    if (treeUri == null || rawTreeDocumentId(treeUri) == null) {
      invoke.reject("Invalid document tree URI.")
      return
    }
    val effectiveTreeUri = findPersistedReadPermissionUri(treeUri) ?: sessionGrantUri(treeUri) ?: treeUri
    if (!hasReadAccess(treeUri)) {
      Log.w(
        TAG,
        "openDocumentFd denied authority=${safeAuthority(treeUri)} " +
          "treeId=${treeDocumentId(treeUri) ?: "unknown"} reason=no-read-grant"
      )
      invoke.reject(REVOKED_MESSAGE, ERROR_PERMISSION_REVOKED)
      return
    }
    if (args.documentId.isBlank()) {
      invoke.reject("Invalid document identifier.", "INVALID_DOCUMENT")
      return
    }
    val documentUri = try {
      DocumentsContract.buildDocumentUriUsingTree(effectiveTreeUri, args.documentId)
    } catch (error: Throwable) {
      Log.w(TAG, "Could not build document URI: ${error.message ?: "unknown error"}")
      invoke.reject("Invalid document identifier.", "INVALID_DOCUMENT")
      return
    }
    val isDocument = try {
      DocumentsContract.isDocumentUri(hostActivity, documentUri)
    } catch (error: SecurityException) {
      Log.w(TAG, "SecurityException checking document URI: ${error.message ?: "unknown error"}")
      invoke.reject(REVOKED_MESSAGE, ERROR_PERMISSION_REVOKED)
      return
    } catch (error: UnsupportedOperationException) {
      Log.w(TAG, "Provider does not support document URIs: ${error.message ?: "unsupported operation"}")
      invoke.reject(UNSUPPORTED_OPEN_MESSAGE, "UNSUPPORTED_OPERATION")
      return
    } catch (error: Throwable) {
      Log.w(TAG, "Could not validate document URI: ${error.message ?: "unknown error"}")
      invoke.reject("The storage provider could not open this document.", "PROVIDER_ERROR")
      return
    }
    if (!isDocument) {
      invoke.reject("The document is not part of the selected folder.", "INVALID_DOCUMENT")
      return
    }
    try {
      val descriptor = hostActivity.contentResolver.openFileDescriptor(documentUri, "r")
      if (descriptor == null) {
        Log.w(TAG, "Storage provider returned no descriptor for document")
        invoke.reject("The storage provider could not open this document.", "PROVIDER_ERROR")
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
    } catch (error: SecurityException) {
      Log.w(
        TAG,
        "SecurityException opening document authority=${safeAuthority(effectiveTreeUri)} " +
          "treeId=${treeDocumentId(effectiveTreeUri) ?: "unknown"}: ${error.message ?: "unknown error"}"
      )
      invoke.reject(REVOKED_MESSAGE, ERROR_PERMISSION_REVOKED)
    } catch (error: UnsupportedOperationException) {
      Log.w(TAG, "Provider does not support opening documents: ${error.message ?: "unsupported operation"}")
      invoke.reject(UNSUPPORTED_OPEN_MESSAGE, "UNSUPPORTED_OPERATION")
    } catch (error: java.io.FileNotFoundException) {
      Log.w(TAG, "Document file not found: ${error.message ?: "unknown error"}")
      invoke.reject(
        "This document is no longer available in the selected folder.",
        "DOCUMENT_MISSING"
      )
    } catch (error: Throwable) {
      Log.w(TAG, "Provider failed to open document: ${error.message ?: "unknown error"}")
      invoke.reject("The storage provider could not open this document.", "PROVIDER_ERROR")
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

  private fun rawTreeDocumentId(treeUri: Uri): String? {
    return try {
      DocumentsContract.getTreeDocumentId(treeUri).takeIf { it.isNotBlank() }
    } catch (_: Throwable) {
      null
    }
  }

  private fun treeDocumentId(treeUri: Uri): String? {
    val raw = rawTreeDocumentId(treeUri) ?: return null
    return normalizeTreeDocumentId(raw)
  }

  private fun normalizeTreeDocumentId(documentId: String): String {
    var value = documentId.trim().trimEnd('/')
    value = value.replace(MULTIPLE_SLASHES, "/")
    if (value.contains('%')) {
      val decoded = try {
        Uri.decode(value)
      } catch (_: Throwable) {
        value
      }
      if (decoded.isNotBlank()) {
        value = decoded.trim().trimEnd('/').replace(MULTIPLE_SLASHES, "/")
      }
    }
    return value
  }

  private fun treeIdentity(treeUri: Uri): String? {
    val authority = treeUri.authority?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
    val documentId = treeDocumentId(treeUri) ?: return null
    return "$authority|$documentId"
  }

  private fun findPersistedReadPermissionUri(treeUri: Uri): Uri? {
    val targetIdentity = treeIdentity(treeUri)
    if (targetIdentity == null) {
      Log.w(TAG, "Ignoring non-tree URI for permission lookup authority=${safeAuthority(treeUri)}")
      return null
    }
    return try {
      hostActivity.contentResolver.persistedUriPermissions.firstOrNull { permission ->
        if (!permission.isReadPermission) {
          return@firstOrNull false
        }
        val candidate = permission.uri
        if (candidate == treeUri || candidate.toString() == treeUri.toString()) {
          return@firstOrNull treeIdentity(candidate) != null
        }
        treeIdentity(candidate) == targetIdentity
      }?.uri
    } catch (error: Throwable) {
      Log.w(TAG, "Could not read persisted URI permissions: ${error.message ?: "unknown error"}")
      null
    }
  }

  private fun hasPersistedReadPermission(treeUri: Uri): Boolean {
    return findPersistedReadPermissionUri(treeUri) != null
  }

  private fun hasReadAccess(treeUri: Uri): Boolean {
    return hasPersistedReadPermission(treeUri) || hasSessionGrant(treeUri)
  }

  private fun hasSessionGrant(treeUri: Uri): Boolean {
    return sessionGrantUri(treeUri) != null
  }

  private fun sessionGrantUri(treeUri: Uri): Uri? {
    val identity = treeIdentity(treeUri) ?: return null
    return synchronized(sessionGrantedTrees) { sessionGrantedTrees[identity] }
  }

  private fun rememberSessionGrant(treeUri: Uri) {
    val identity = treeIdentity(treeUri) ?: return
    synchronized(sessionGrantedTrees) {
      sessionGrantedTrees[identity] = treeUri
    }
  }

  private fun forgetSessionGrant(treeUri: Uri) {
    val identity = treeIdentity(treeUri) ?: return
    synchronized(sessionGrantedTrees) {
      sessionGrantedTrees.remove(identity)
    }
  }

  private fun logPersistedPermissions(stage: String) {
    try {
      val permissions = hostActivity.contentResolver.persistedUriPermissions
      val described = permissions.joinToString(separator = ",", limit = 12) { permission ->
        val identity = treeIdentity(permission.uri)
          ?: "${safeAuthority(permission.uri)}:<non-tree>"
        val flags = buildString {
          if (permission.isReadPermission) append('r')
          if (permission.isWritePermission) append('w')
        }.ifEmpty { "-" }
        "$identity($flags)"
      }
      Log.d(
        TAG,
        "Persisted permissions stage=$stage count=${permissions.size} entries=[$described]"
      )
    } catch (error: Throwable) {
      Log.w(
        TAG,
        "Could not inspect persisted permissions stage=$stage: ${error.message ?: "unknown error"}"
      )
    }
  }

  private fun safeAuthority(uri: Uri): String {
    return uri.authority?.takeIf { it.isNotBlank() } ?: "unknown"
  }

  private fun treeDisplayName(treeUri: Uri): String {
    try {
      val rootId = rawTreeDocumentId(treeUri) ?: return fallbackTreeDisplayName(treeUri)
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
    return fallbackTreeDisplayName(treeUri)
  }

  private fun fallbackTreeDisplayName(treeUri: Uri): String {
    val decoded = try {
      if (treeUri.toString().contains("/tree/")) {
        Uri.decode(treeUri.toString().substringAfterLast("/tree/", ""))
      } else {
        ""
      }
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
    private const val TAG = "PartyPlayerSaf"
    private const val TREE_ID_PREFIX = "tree:"
    private const val ERROR_PERMISSION_REVOKED = "PERMISSION_REVOKED"
    private const val ERROR_PROVIDER = "PROVIDER_ERROR"
    private const val ERROR_SCAN_UNSUPPORTED = "SCAN_UNSUPPORTED"
    private const val ERROR_SCAN_EXPIRED = "SCAN_EXPIRED"
    private const val REVOKED_MESSAGE =
      "Folder access was revoked. Pick the folder again to re-authorize it."
    private const val PROVIDER_SCAN_MESSAGE =
      "The storage provider could not read this folder. Try again or choose another folder."
    private const val UNSUPPORTED_SCAN_MESSAGE =
      "This storage provider does not support folder scanning. Pick a local folder instead."
    private const val UNSUPPORTED_OPEN_MESSAGE =
      "This storage provider does not support opening this document. Pick a local folder instead."
    private const val MAX_BATCH_ENTRIES = 256
    private const val MAX_SCAN_ENTRIES = 10_000
    private const val MAX_DEPTH = 32
    private const val MAX_FILE_BYTES = 1L shl 30
    private val MULTIPLE_SLASHES = Regex("/{2,}")
    private val AUDIO_EXTENSIONS = setOf(
      "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "webm", "mkv"
    )
    private val SKIPPED_DIRECTORIES = setOf(
      "node_modules", "@eaDir", "System Volume Information"
    )
  }
}
