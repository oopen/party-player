package app.partyplayer.master

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.annotation.Keep
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@Keep
@TauriPlugin
class UpdatePlugin(private val hostActivity: Activity) : Plugin(hostActivity) {
  private var pendingInstallPath: String? = null

  @Keep
  @InvokeArg
  class InstallApkArgs {
    lateinit var path: String
  }

  @Command
  fun installApk(invoke: Invoke) {
    val args = invoke.parseArgs(InstallApkArgs::class.java)
    val file = File(args.path)
    val updatesDir = File(hostActivity.cacheDir, "updates").canonicalFile
    val canonical = try {
      file.canonicalFile
    } catch (_: Throwable) {
      invoke.reject("Invalid update file path.")
      return
    }
    if (!canonical.path.startsWith(updatesDir.path + File.separator) || !canonical.isFile) {
      invoke.reject("Update file is missing or outside the update cache.")
      return
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
      !hostActivity.packageManager.canRequestPackageInstalls()
    ) {
      pendingInstallPath = canonical.absolutePath
      try {
        val intent = Intent(
          Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
          Uri.parse("package:${hostActivity.packageName}")
        )
        hostActivity.startActivity(intent)
      } catch (_: Throwable) {
        pendingInstallPath = null
        invoke.reject("Could not open the install permission settings.")
        return
      }
      val result = JSObject()
      result.put("status", "permission_required")
      invoke.resolve(result)
      return
    }
    try {
      launchInstaller(canonical)
    } catch (_: Throwable) {
      invoke.reject("Could not open the Android package installer.")
      return
    }
    val result = JSObject()
    result.put("status", "installing")
    invoke.resolve(result)
  }

  override fun onResume(activity: AppCompatActivity) {
    super.onResume(activity)
    val path = pendingInstallPath ?: return
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O ||
      !hostActivity.packageManager.canRequestPackageInstalls()
    ) {
      return
    }
    pendingInstallPath = null
    try {
      launchInstaller(File(path).canonicalFile)
    } catch (_: Throwable) {
      // User can tap Install again after the permission screen returns.
    }
  }

  private fun launchInstaller(file: File) {
    val uri = FileProvider.getUriForFile(
      hostActivity,
      "${hostActivity.packageName}.fileprovider",
      file
    )
    val intent = Intent(Intent.ACTION_VIEW).apply {
      setDataAndType(uri, "application/vnd.android.package-archive")
      addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      clipData = ClipData.newRawUri("apk", uri)
    }
    try {
      hostActivity.startActivity(intent)
    } catch (error: ActivityNotFoundException) {
      throw error
    }
  }
}
