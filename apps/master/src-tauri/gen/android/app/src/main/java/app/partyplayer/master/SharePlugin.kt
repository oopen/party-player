package app.partyplayer.master

import android.app.Activity
import android.content.Intent
import android.util.Log
import androidx.annotation.Keep
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.json.JSONObject

@Keep
@TauriPlugin
class SharePlugin(private val hostActivity: Activity) : Plugin(hostActivity) {
  @Command
  fun takeSharedUrl(invoke: Invoke) {
    val payload = JSObject()
    val pending = takePendingSharedText()
    if (pending != null) {
      payload.put("url", pending)
    } else {
      payload.put("url", JSONObject.NULL as Any)
    }
    invoke.resolve(payload)
  }

  companion object {
    private const val TAG = "PartyPlayerShare"
    private val pendingLock = Any()
    private var pendingSharedText: String? = null

    fun handleIncomingIntent(intent: Intent?) {
      if (intent == null || intent.action != Intent.ACTION_SEND) {
        return
      }
      val mimeType = intent.type?.lowercase() ?: return
      if (!mimeType.startsWith("text/")) {
        return
      }
      val text = extractSharedText(intent) ?: return
      val trimmed = text.trim()
      if (trimmed.isEmpty()) {
        return
      }
      synchronized(pendingLock) {
        pendingSharedText = trimmed
      }
      Log.d(TAG, "Captured shared text intent")
    }

    private fun extractSharedText(intent: Intent): String? {
      val extraText = try {
        intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
      } catch (_: Throwable) {
        try {
          intent.getStringExtra(Intent.EXTRA_TEXT)
        } catch (_: Throwable) {
          null
        }
      }
      if (!extraText.isNullOrBlank()) {
        return extraText
      }
      val clipData = intent.clipData ?: return null
      for (index in 0 until clipData.itemCount) {
        val item = clipData.getItemAt(index)
        val text = try {
          item.text?.toString() ?: item.htmlText?.toString()
        } catch (_: Throwable) {
          null
        }
        if (!text.isNullOrBlank()) {
          return text
        }
      }
      return null
    }

    private fun takePendingSharedText(): String? {
      return synchronized(pendingLock) {
        val value = pendingSharedText
        pendingSharedText = null
        value
      }
    }
  }
}
