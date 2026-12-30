package app.partyplayer.master

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.os.Build
import androidx.annotation.Keep
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

internal object MediaEventBridge {
  @Volatile
  private var channel: Channel? = null

  fun setChannel(channel: Channel?) {
    this.channel = channel
  }

  fun emitAction(action: String, reason: String? = null) {
    val payload = HashMap<String, Any?>()
    payload["event"] = "action"
    payload["action"] = action
    if (reason != null) {
      payload["reason"] = reason
    }
    try {
      channel?.sendObject(payload)
    } catch (_: Throwable) {
      // Rust may be gone while the service is tearing down; drop the event safely.
    }
  }
}

@Keep
@TauriPlugin
class MediaPlugin(private val hostActivity: Activity) : Plugin(hostActivity) {
  private var notificationPermissionRequested = false

  @Keep
  @InvokeArg
  class SetEventListenerArgs {
    lateinit var handler: Channel
  }

  @Keep
  @InvokeArg
  class UpdateStateArgs {
    var playing: Boolean = false
    var paused: Boolean = false
    var title: String? = null
    var artist: String? = null
    var artworkPath: String? = null
    var hasNext: Boolean = false
    var canNext: Boolean = false
    var positionMs: Long = 0L
    var durationMs: Long? = null
    var skipVoteOpen: Boolean = false
    var hostVoted: Boolean = false
  }

  @Command
  fun setEventListener(invoke: Invoke) {
    val args = invoke.parseArgs(SetEventListenerArgs::class.java)
    MediaEventBridge.setChannel(args.handler)
    invoke.resolve()
  }

  @Command
  fun updateState(invoke: Invoke) {
    val args = invoke.parseArgs(UpdateStateArgs::class.java)
    val playing = args.playing && !args.paused
    val paused = !playing && args.paused
    if (playing) {
      requestNotificationPermissionIfNeeded()
    }
    MediaPlaybackService.applyFromPlugin(
      context = hostActivity.applicationContext,
      playing = playing,
      paused = paused,
      title = args.title ?: "",
      artist = args.artist ?: "",
      canNext = args.canNext || args.hasNext,
      positionMs = args.positionMs,
      durationMs = args.durationMs,
      skipVoteOpen = args.skipVoteOpen,
      hostVoted = args.hostVoted,
      artworkPath = args.artworkPath?.takeIf { it.isNotBlank() }
    )
    invoke.resolve()
  }

  @Command
  fun requestNotificationPermission(invoke: Invoke) {
    requestNotificationPermissionIfNeeded()
    invoke.resolve()
  }

  override fun onResume(activity: AppCompatActivity) {
    super.onResume(activity)
    if (MediaPlaybackService.isRunning) {
      requestNotificationPermissionIfNeeded()
    }
  }

  private fun requestNotificationPermissionIfNeeded() {
    hostActivity.runOnUiThread {
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
        return@runOnUiThread
      }
      if (hostActivity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
        PackageManager.PERMISSION_GRANTED
      ) {
        return@runOnUiThread
      }
      if (notificationPermissionRequested) {
        return@runOnUiThread
      }
      val activity = hostActivity as? WryActivity ?: return@runOnUiThread
      if (activity.isFinishing || activity.isDestroyed) {
        return@runOnUiThread
      }
      if (!activity.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
        return@runOnUiThread
      }
      notificationPermissionRequested = true
      try {
        activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS)) { _ -> }
      } catch (_: Throwable) {
        notificationPermissionRequested = false
      }
    }
  }
}
