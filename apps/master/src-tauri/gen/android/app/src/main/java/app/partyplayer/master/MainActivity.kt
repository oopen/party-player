package app.partyplayer.master

import android.os.Bundle
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    CookieManager.getInstance().setAcceptCookie(true)
    super.onCreate(savedInstanceState)
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    CookieManager.getInstance().setAcceptCookie(true)
    CookieManager.getInstance().setAcceptThirdPartyCookies(webView, true)
    flushCookies()
    webView.settings.apply {
      setSupportZoom(false)
      setBuiltInZoomControls(false)
      setDisplayZoomControls(false)
    }
  }

  override fun onPause() {
    super.onPause()
    flushCookies()
  }

  override fun onStop() {
    super.onStop()
    flushCookies()
  }

  private fun flushCookies() {
    try {
      CookieManager.getInstance().flush()
    } catch (_: Throwable) {
    }
  }
}
