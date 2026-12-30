package app.partyplayer.master

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.PowerManager
import android.webkit.WebView
import androidx.annotation.Keep
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@Keep
@TauriPlugin
class PowerPlugin(private val hostActivity: android.app.Activity) : Plugin(hostActivity) {
  @Command
  fun getState(invoke: Invoke) {
    val payload = JSObject()
    try {
      val powerManager = hostActivity.applicationContext
        .getSystemService(Context.POWER_SERVICE) as? PowerManager
      val batteryManager = hostActivity.applicationContext
        .getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
      val batteryIntent = hostActivity.registerReceiver(
        null,
        IntentFilter(Intent.ACTION_BATTERY_CHANGED)
      )
      val status = batteryIntent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
      val plugged = batteryIntent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0
      val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
        status == BatteryManager.BATTERY_STATUS_FULL ||
        plugged != 0
      val onBattery = !charging && (plugged == 0)
      val level = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
      val scale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, -1) ?: -1
      var percent = -1
      if (level >= 0 && scale > 0) {
        percent = (level * 100) / scale
      } else if (batteryManager != null) {
        percent = batteryManager.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
      }
      val batteryPercent = if (percent in 0..100) percent else -1
      val lowBattery = onBattery && batteryPercent in 1..20
      val powerSaver = try {
        powerManager?.isPowerSaveMode ?: false
      } catch (_: Throwable) {
        false
      }
      payload.put("available", true)
      payload.put("onBattery", onBattery)
      payload.put("charging", charging)
      payload.put("lowBattery", lowBattery)
      payload.put("powerSaver", powerSaver)
      if (batteryPercent in 0..100) {
        payload.put("batteryPercent", batteryPercent)
      }
    } catch (_: Throwable) {
      payload.put("available", false)
    }
    invoke.resolve(payload)
  }

  override fun load(webView: WebView) {
    super.load(webView)
  }
}
