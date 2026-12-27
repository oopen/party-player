package app.partyplayer.master

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import android.view.KeyEvent
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

class MediaPlaybackService : Service() {
  private lateinit var audioManager: AudioManager
  private lateinit var notificationManager: NotificationManager
  private var audioFocusRequest: AudioFocusRequest? = null
  private var hasAudioFocus = false
  private var wakeLock: PowerManager.WakeLock? = null
  private var mediaSession: MediaSession? = null
  private var isForeground = false

  private var isPlaying = false
  private var isPaused = false
  private var title: String = ""
  private var artist: String = ""
  private var hasNext = false
  private var artworkPath: String? = null
  private var artworkBitmap: Bitmap? = null
  private var artworkDecodeGeneration = 0
  private val artworkExecutor: ExecutorService = Executors.newSingleThreadExecutor()

  private val focusChangeListener = AudioManager.OnAudioFocusChangeListener { focusChange ->
    when (focusChange) {
      AudioManager.AUDIOFOCUS_LOSS,
      AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> handleAudioFocusLoss()
      AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
        // Ducking is applied by the Rust audio engine; keep the session active.
      }
      AudioManager.AUDIOFOCUS_GAIN -> {
        // Only an explicit user/media action resumes playback.
      }
    }
  }

  override fun onCreate() {
    super.onCreate()
    instance = this
    audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
    notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    createNotificationChannel()
    createMediaSession()
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    when (intent?.action) {
      ACTION_UPDATE -> {
        val requestedPlaying = intent.getBooleanExtra(EXTRA_PLAYING, false)
        applyState(
          playing = requestedPlaying,
          paused = intent.getBooleanExtra(EXTRA_PAUSED, false),
          title = intent.getStringExtra(EXTRA_TITLE) ?: "",
          artist = intent.getStringExtra(EXTRA_ARTIST) ?: "",
          hasNext = intent.getBooleanExtra(EXTRA_HAS_NEXT, false),
          artworkPath = intent.getStringExtra(EXTRA_ARTWORK),
          startedForeground = requestedPlaying
        )
      }
      ACTION_PLAY -> MediaEventBridge.emitAction("play")
      ACTION_PAUSE -> MediaEventBridge.emitAction("pause")
      ACTION_NEXT -> MediaEventBridge.emitAction("next")
      ACTION_STOP -> handleStopFromUser()
      null -> {
        if (!isPlaying && !isPaused) {
          stopPlaybackAndService()
        }
      }
    }
    return Service.START_NOT_STICKY
  }

  override fun onDestroy() {
    isPlaying = false
    isPaused = false
    artworkDecodeGeneration += 1
    artworkPath = null
    artworkBitmap = null
    artworkExecutor.shutdownNow()
    releaseWakeLock()
    abandonAudioFocus()
    if (isForeground) {
      stopForeground(Service.STOP_FOREGROUND_REMOVE)
      isForeground = false
    }
    cancelNotification()
    mediaSession?.let { session ->
      session.isActive = false
      session.release()
    }
    mediaSession = null
    if (instance === this) {
      instance = null
    }
    super.onDestroy()
  }

  private fun applyState(
    playing: Boolean,
    paused: Boolean,
    title: String,
    artist: String,
    hasNext: Boolean,
    artworkPath: String?,
    startedForeground: Boolean
  ) {
    this.title = title
    this.artist = artist
    this.hasNext = hasNext
    updateArtwork(artworkPath)

    if (playing) {
      if (requestAudioFocus()) {
        isPlaying = true
        isPaused = false
        acquireWakeLock()
      } else {
        isPlaying = false
        isPaused = true
        releaseWakeLock()
        abandonAudioFocus()
        MediaEventBridge.emitAction("pause", "audioFocusDenied")
      }
    } else {
      isPlaying = false
      isPaused = paused
      releaseWakeLock()
      abandonAudioFocus()
    }

    updateMediaSession()

    if (isPlaying) {
      if (!startForegroundWithNotification()) {
        isPlaying = false
        isPaused = true
        releaseWakeLock()
        abandonAudioFocus()
        updateMediaSession()
        postNotification()
        MediaEventBridge.emitAction("pause", "foregroundStartFailed")
      }
    } else {
      if (startedForeground) {
        // Context.startForegroundService() requires startForeground() to be called
        // before the service can leave the foreground or stop itself.
        startForegroundWithNotification()
      }
      if (isPaused) {
        stopForegroundDetach()
        postNotification()
      } else {
        stopPlaybackAndService()
      }
    }
  }

  private fun handleAudioFocusLoss() {
    abandonAudioFocus()
    releaseWakeLock()
    if (!isPlaying) {
      return
    }
    isPlaying = false
    isPaused = true
    updateMediaSession()
    stopForegroundDetach()
    postNotification()
    MediaEventBridge.emitAction("pause", "audioFocusLost")
  }

  private fun handleStopFromUser() {
    MediaEventBridge.emitAction("stop")
    stopPlaybackAndService()
  }

  private fun stopPlaybackAndService() {
    isPlaying = false
    isPaused = false
    artworkPath = null
    artworkDecodeGeneration += 1
    artworkBitmap = null
    releaseWakeLock()
    abandonAudioFocus()
    if (isForeground) {
      stopForeground(Service.STOP_FOREGROUND_REMOVE)
      isForeground = false
    }
    cancelNotification()
    mediaSession?.let { session ->
      session.isActive = false
      session.setPlaybackState(
        PlaybackState.Builder()
          .setState(PlaybackState.STATE_STOPPED, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 0f)
          .build()
      )
    }
    stopSelf()
  }

  private fun startForegroundWithNotification(): Boolean {
    val notification = buildNotification()
    return try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        startForeground(
          NOTIFICATION_ID,
          notification,
          ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
        )
      } else {
        startForeground(NOTIFICATION_ID, notification)
      }
      isForeground = true
      true
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to start media playback foreground service", error)
      false
    }
  }

  private fun stopForegroundDetach() {
    if (isForeground) {
      stopForeground(Service.STOP_FOREGROUND_DETACH)
      isForeground = false
    }
  }

  private fun postNotification() {
    try {
      notificationManager.notify(NOTIFICATION_ID, buildNotification())
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to update media playback notification", error)
    }
  }

  private fun cancelNotification() {
    try {
      notificationManager.cancel(NOTIFICATION_ID)
    } catch (_: Throwable) {
    }
  }

  private fun createNotificationChannel() {
    val channel = NotificationChannel(
      CHANNEL_ID,
      getString(R.string.media_notification_channel_name),
      NotificationManager.IMPORTANCE_LOW
    ).apply {
      description = getString(R.string.media_notification_channel_description)
      setShowBadge(false)
      lockscreenVisibility = Notification.VISIBILITY_PUBLIC
      setSound(null, null)
      enableVibration(false)
    }
    notificationManager.createNotificationChannel(channel)
  }

  private fun createMediaSession() {
    val session = MediaSession(this, MEDIA_SESSION_TAG)
    session.setCallback(object : MediaSession.Callback() {
      override fun onPlay() {
        MediaEventBridge.emitAction("play")
      }

      override fun onPause() {
        MediaEventBridge.emitAction("pause")
      }

      override fun onSkipToNext() {
        MediaEventBridge.emitAction("next")
      }

      override fun onStop() {
        handleStopFromUser()
      }

      override fun onMediaButtonEvent(mediaButtonIntent: Intent): Boolean {
        val event = mediaButtonKeyEvent(mediaButtonIntent)
          ?: return super.onMediaButtonEvent(mediaButtonIntent)
        if (event.action != KeyEvent.ACTION_DOWN) {
          return true
        }
        when (event.keyCode) {
          KeyEvent.KEYCODE_MEDIA_PLAY -> MediaEventBridge.emitAction("play")
          KeyEvent.KEYCODE_MEDIA_PAUSE -> MediaEventBridge.emitAction("pause")
          KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE,
          KeyEvent.KEYCODE_HEADSETHOOK ->
            MediaEventBridge.emitAction(if (isPlaying) "pause" else "play")
          KeyEvent.KEYCODE_MEDIA_NEXT -> MediaEventBridge.emitAction("next")
          KeyEvent.KEYCODE_MEDIA_STOP -> handleStopFromUser()
          else -> return super.onMediaButtonEvent(mediaButtonIntent)
        }
        return true
      }
    })
    session.isActive = true
    mediaSession = session
  }

  @Suppress("DEPRECATION")
  private fun mediaButtonKeyEvent(intent: Intent): KeyEvent? =
    intent.getParcelableExtra(Intent.EXTRA_KEY_EVENT)

  private fun updateArtwork(path: String?) {
    val normalized = path?.takeIf { it.isNotBlank() }
    if (normalized == artworkPath) {
      return
    }
    artworkPath = normalized
    artworkDecodeGeneration += 1
    artworkBitmap = null
    val generation = artworkDecodeGeneration
    if (normalized == null) {
      return
    }
    try {
      artworkExecutor.execute {
        val bitmap = decodeArtwork(normalized)
        mainHandler.post {
          if (generation != artworkDecodeGeneration || normalized != artworkPath) {
            return@post
          }
          artworkBitmap = bitmap
          updateMediaSession()
          if (isPlaying || isPaused) {
            postNotification()
          }
        }
      }
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to schedule media artwork decode", error)
    }
  }

  private fun decodeArtwork(path: String): Bitmap? {
    try {
      val file = File(path)
      if (!file.isFile || !file.canRead()) {
        return null
      }
      val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
      BitmapFactory.decodeFile(path, bounds)
      val width = bounds.outWidth
      val height = bounds.outHeight
      if (width <= 0 || height <= 0) {
        return null
      }
      var sampleSize = 1
      while (width / sampleSize > ARTWORK_MAX_SIZE || height / sampleSize > ARTWORK_MAX_SIZE) {
        sampleSize *= 2
      }
      val options = BitmapFactory.Options().apply {
        inSampleSize = sampleSize
        inPreferredConfig = Bitmap.Config.ARGB_8888
      }
      return BitmapFactory.decodeFile(path, options)
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to decode media artwork: $path", error)
      return null
    }
  }

  private fun updateMediaSession() {
    val session = mediaSession ?: return
    val actions = PlaybackState.ACTION_PLAY or
      PlaybackState.ACTION_PAUSE or
      PlaybackState.ACTION_PLAY_PAUSE or
      PlaybackState.ACTION_STOP or
      (if (hasNext) PlaybackState.ACTION_SKIP_TO_NEXT else 0L)
    val stateBuilder = PlaybackState.Builder().setActions(actions)
    when {
      isPlaying -> stateBuilder.setState(
        PlaybackState.STATE_PLAYING,
        PlaybackState.PLAYBACK_POSITION_UNKNOWN,
        1.0f
      )
      isPaused -> stateBuilder.setState(
        PlaybackState.STATE_PAUSED,
        PlaybackState.PLAYBACK_POSITION_UNKNOWN,
        0.0f
      )
      else -> stateBuilder.setState(
        PlaybackState.STATE_STOPPED,
        PlaybackState.PLAYBACK_POSITION_UNKNOWN,
        0.0f
      )
    }
    session.setPlaybackState(stateBuilder.build())

    val metadata = MediaMetadata.Builder()
      .putString(
        MediaMetadata.METADATA_KEY_TITLE,
        title.ifBlank { getString(R.string.media_notification_unknown_title) }
      )
      .putString(MediaMetadata.METADATA_KEY_ALBUM, getString(R.string.app_name))
    if (artist.isNotBlank()) {
      metadata.putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
    }
    val artwork = artworkBitmap
    if (artwork != null && !artwork.isRecycled) {
      metadata.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, artwork)
      metadata.putBitmap(MediaMetadata.METADATA_KEY_ART, artwork)
      artworkPath?.let { path ->
        metadata.putString(
          MediaMetadata.METADATA_KEY_ALBUM_ART_URI,
          Uri.fromFile(File(path)).toString()
        )
      }
    }
    session.setMetadata(metadata.build())
    session.isActive = isPlaying || isPaused
  }

  private fun buildNotification(): Notification {
    val contentIntent = PendingIntent.getActivity(
      this,
      REQUEST_CONTENT,
      Intent(this, MainActivity::class.java).apply {
        flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
      },
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )

    val builder = Notification.Builder(this, CHANNEL_ID)
      .setSmallIcon(R.drawable.ic_stat_media)
      .setContentTitle(title.ifBlank { getString(R.string.media_notification_unknown_title) })
      .setContentText(artist.ifBlank { getString(R.string.media_notification_unknown_artist) })
      .setContentIntent(contentIntent)
      .setOnlyAlertOnce(true)
      .setShowWhen(false)
      .setOngoing(isPlaying)
      .setVisibility(Notification.VISIBILITY_PUBLIC)
      .setCategory(Notification.CATEGORY_TRANSPORT)

    val artwork = artworkBitmap
    if (artwork != null && !artwork.isRecycled) {
      builder.setLargeIcon(artwork)
    }

    val actions = ArrayList<Notification.Action>(3)
    if (isPlaying) {
      actions.add(
        Notification.Action.Builder(
          Icon.createWithResource(this, R.drawable.ic_media_pause),
          getString(R.string.media_action_pause),
          servicePendingIntent(ACTION_PAUSE, REQUEST_PAUSE)
        ).build()
      )
    } else {
      actions.add(
        Notification.Action.Builder(
          Icon.createWithResource(this, R.drawable.ic_media_play),
          getString(R.string.media_action_play),
          servicePendingIntent(ACTION_PLAY, REQUEST_PLAY)
        ).build()
      )
    }
    if (hasNext) {
      actions.add(
        Notification.Action.Builder(
          Icon.createWithResource(this, R.drawable.ic_media_next),
          getString(R.string.media_action_next),
          servicePendingIntent(ACTION_NEXT, REQUEST_NEXT)
        ).build()
      )
    }
    actions.add(
      Notification.Action.Builder(
        Icon.createWithResource(this, R.drawable.ic_media_stop),
        getString(R.string.media_action_stop),
        servicePendingIntent(ACTION_STOP, REQUEST_STOP)
      ).build()
    )
    for (action in actions) {
      builder.addAction(action)
    }

    mediaSession?.let { session ->
      val style = Notification.MediaStyle()
        .setMediaSession(session.sessionToken)
        .setShowActionsInCompactView(*IntArray(actions.size) { it })
      builder.setStyle(style)
    }
    return builder.build()
  }

  private fun servicePendingIntent(action: String, requestCode: Int): PendingIntent {
    val intent = Intent(this, MediaPlaybackService::class.java).setAction(action)
    return PendingIntent.getService(
      this,
      requestCode,
      intent,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )
  }

  private fun requestAudioFocus(): Boolean {
    if (hasAudioFocus) {
      return true
    }
    val attributes = AudioAttributes.Builder()
      .setUsage(AudioAttributes.USAGE_MEDIA)
      .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
      .build()
    val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
      .setAudioAttributes(attributes)
      .setWillPauseWhenDucked(true)
      .setAcceptsDelayedFocusGain(false)
      .setOnAudioFocusChangeListener(focusChangeListener, Handler(Looper.getMainLooper()))
      .build()
    val result = audioManager.requestAudioFocus(request)
    if (result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
      audioFocusRequest = request
      hasAudioFocus = true
      return true
    }
    audioFocusRequest = null
    hasAudioFocus = false
    return false
  }

  private fun abandonAudioFocus() {
    val request = audioFocusRequest
    if (request != null) {
      try {
        audioManager.abandonAudioFocusRequest(request)
      } catch (error: Throwable) {
        Log.w(TAG, "Unable to abandon audio focus", error)
      }
    }
    audioFocusRequest = null
    hasAudioFocus = false
  }

  @SuppressLint("WakelockTimeout")
  private fun acquireWakeLock() {
    val existing = wakeLock
    if (existing != null && existing.isHeld) {
      return
    }
    val powerManager = getSystemService(Context.POWER_SERVICE) as PowerManager
    val lock = powerManager.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKE_LOCK_TAG)
    lock.setReferenceCounted(false)
    try {
      lock.acquire()
      wakeLock = lock
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to acquire playback wake lock", error)
    }
  }

  private fun releaseWakeLock() {
    val lock = wakeLock ?: return
    wakeLock = null
    try {
      if (lock.isHeld) {
        lock.release()
      }
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to release playback wake lock", error)
    }
  }

  companion object {
    private const val TAG = "MediaPlaybackService"
    private const val CHANNEL_ID = "party_player_playback"
    private const val NOTIFICATION_ID = 0x504C4159
    private const val MEDIA_SESSION_TAG = "PartyPlayer"
    private const val WAKE_LOCK_TAG = "PartyPlayer::MediaPlayback"

    private const val ACTION_UPDATE = "app.partyplayer.master.action.UPDATE_PLAYBACK"
    private const val ACTION_PLAY = "app.partyplayer.master.action.PLAY"
    private const val ACTION_PAUSE = "app.partyplayer.master.action.PAUSE"
    private const val ACTION_NEXT = "app.partyplayer.master.action.NEXT"
    private const val ACTION_STOP = "app.partyplayer.master.action.STOP"

    private const val EXTRA_PLAYING = "playing"
    private const val EXTRA_PAUSED = "paused"
    private const val EXTRA_TITLE = "title"
    private const val EXTRA_ARTIST = "artist"
    private const val EXTRA_HAS_NEXT = "hasNext"
    private const val EXTRA_ARTWORK = "artworkPath"

    private const val ARTWORK_MAX_SIZE = 512

    private const val REQUEST_CONTENT = 100
    private const val REQUEST_PLAY = 101
    private const val REQUEST_PAUSE = 102
    private const val REQUEST_NEXT = 103
    private const val REQUEST_STOP = 104

    @Volatile
    private var instance: MediaPlaybackService? = null

    private val mainHandler = Handler(Looper.getMainLooper())

    val isRunning: Boolean
      get() = instance != null

    private fun runOnMain(block: () -> Unit) {
      if (Looper.myLooper() == Looper.getMainLooper()) {
        block()
      } else {
        mainHandler.post { block() }
      }
    }

    fun applyFromPlugin(
      context: Context,
      playing: Boolean,
      paused: Boolean,
      title: String,
      artist: String,
      hasNext: Boolean,
      artworkPath: String? = null
    ) {
      val existing = instance
      if (existing != null) {
        runOnMain {
          if (instance === existing) {
            existing.applyState(
              playing = playing,
              paused = paused,
              title = title,
              artist = artist,
              hasNext = hasNext,
              artworkPath = artworkPath,
              startedForeground = false
            )
          }
        }
        return
      }
      if (!playing) {
        return
      }
      val appContext = context.applicationContext
      val intent = Intent(appContext, MediaPlaybackService::class.java).apply {
        action = ACTION_UPDATE
        putExtra(EXTRA_PLAYING, true)
        putExtra(EXTRA_PAUSED, false)
        putExtra(EXTRA_TITLE, title)
        putExtra(EXTRA_ARTIST, artist)
        putExtra(EXTRA_HAS_NEXT, hasNext)
        putExtra(EXTRA_ARTWORK, artworkPath ?: "")
      }
      try {
        appContext.startForegroundService(intent)
      } catch (error: Throwable) {
        Log.w(TAG, "Unable to start media playback service", error)
      }
    }
  }
}
