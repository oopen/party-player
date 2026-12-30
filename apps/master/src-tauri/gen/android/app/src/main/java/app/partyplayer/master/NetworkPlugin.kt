package app.partyplayer.master

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Handler
import android.os.Looper
import android.webkit.WebView
import androidx.annotation.Keep
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@Keep
@TauriPlugin
class NetworkPlugin(private val hostActivity: android.app.Activity) : Plugin(hostActivity) {
  @Volatile
  private var channel: Channel? = null
  private var registered = false
  private var lastSignature: String? = null
  private val handler = Handler(Looper.getMainLooper())
  private var pendingEmit: Runnable? = null

  private val connectivityManager: ConnectivityManager?
    get() = try {
      hostActivity.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE)
        as ConnectivityManager
    } catch (_: Throwable) {
      null
    }

  private val networkCallback = object : ConnectivityManager.NetworkCallback() {
    override fun onAvailable(network: Network) {
      scheduleEmit()
    }

    override fun onLost(network: Network) {
      scheduleEmit()
    }

    override fun onUnavailable() {
      scheduleEmit()
    }

    override fun onCapabilitiesChanged(
      network: Network,
      networkCapabilities: NetworkCapabilities
    ) {
      scheduleEmit()
    }
  }

  @Keep
  @InvokeArg
  class SetEventListenerArgs {
    lateinit var handler: Channel
  }

  @Command
  fun setEventListener(invoke: Invoke) {
    val args = invoke.parseArgs(SetEventListenerArgs::class.java)
    channel = args.handler
    registerCallback()
    emitNow("initial")
    invoke.resolve()
  }

  override fun load(webView: WebView) {
    super.load(webView)
    registerCallback()
  }

  override fun onResume(activity: AppCompatActivity) {
    super.onResume(activity)
    registerCallback()
    if (channel != null) {
      scheduleEmit()
    }
  }

  override fun onDestroy(activity: AppCompatActivity) {
    super.onDestroy(activity)
    unregisterCallback()
  }

  private fun registerCallback() {
    if (registered) {
      return
    }
    val manager = connectivityManager ?: return
    try {
      manager.registerDefaultNetworkCallback(networkCallback)
      registered = true
    } catch (_: Throwable) {
    }
  }

  private fun unregisterCallback() {
    if (!registered) {
      return
    }
    registered = false
    val manager = connectivityManager ?: return
    try {
      manager.unregisterNetworkCallback(networkCallback)
    } catch (_: Throwable) {
    }
  }

  private fun scheduleEmit() {
    val previous = pendingEmit
    if (previous != null) {
      handler.removeCallbacks(previous)
    }
    val runnable = Runnable {
      pendingEmit = null
      emitNow("change")
    }
    pendingEmit = runnable
    handler.postDelayed(runnable, DEBOUNCE_MS)
  }

  private fun emitNow(reason: String) {
    val target = channel ?: return
    val state = currentState(reason) ?: return
    val signature = "${state.optBoolean("available")}|" +
      state.optJSONArray("transports")?.toString().orEmpty() + "|" +
      state.optBoolean("metered") + "|" + state.optBoolean("validated")
    if (reason != "initial" && signature == lastSignature) {
      return
    }
    lastSignature = signature
    try {
      target.sendObject(state)
    } catch (_: Throwable) {
    }
  }

  private fun currentState(reason: String): JSObject? {
    val manager = connectivityManager ?: return null
    val transports = ArrayList<String>()
    var available = false
    var metered = false
    var validated = false
    try {
      val network = manager.activeNetwork
      val capabilities = if (network != null) {
        manager.getNetworkCapabilities(network)
      } else {
        null
      }
      if (network != null && capabilities != null) {
        available = true
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
          transports.add("wifi")
        }
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
          transports.add("cellular")
        }
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
          transports.add("ethernet")
        }
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
          transports.add("vpn")
        }
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_BLUETOOTH)) {
          transports.add("bluetooth")
        }
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_USB)) {
          transports.add("usb")
        }
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI_AWARE)) {
          transports.add("wifi_aware")
        }
        if (transports.isEmpty()) {
          transports.add("other")
        }
        metered = !capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        validated = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
      }
    } catch (_: Throwable) {
      available = false
    }
    val payload = JSObject()
    payload.put("event", "network")
    payload.put("available", available)
    payload.put("transports", JSArray.from(transports) ?: JSArray())
    payload.put("metered", metered)
    payload.put("validated", validated)
    payload.put("reason", reason)
    return payload
  }

  companion object {
    private const val DEBOUNCE_MS = 1500L
  }
}
