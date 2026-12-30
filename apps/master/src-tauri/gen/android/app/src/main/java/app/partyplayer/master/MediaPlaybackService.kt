package app.partyplayer.master

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.annotation.OptIn
import androidx.core.app.NotificationCompat
import androidx.core.graphics.drawable.IconCompat
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaStyleNotificationHelper
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

@OptIn(UnstableApi::class)
class MediaPlaybackService : Service() {
  private lateinit var audioManager: AudioManager
  private lateinit var notificationManager: NotificationManager
  private var audioFocusRequest: AudioFocusRequest? = null
  private var hasAudioFocus = false
  private var wakeLock: PowerManager.WakeLock? = null
  private var mediaSession: MediaSession? = null
  private var playbackPlayer: PlaybackPlayer? = null
  private var isForeground = false
  private var noisyReceiverRegistered = false

  private var isPlaying = false
  private var isPaused = false
  private var title: String = ""
  private var artist: String = ""
  private var canNext = false
  private var skipVoteOpen = false
  private var hostVoted = false
  private var positionMs: Long = 0
  private var durationMs: Long? = null
  private var artworkPath: String? = null
  private var artworkBitmap: Bitmap? = null
  private var artworkBytes: ByteArray? = null
  private var artworkDecodeGeneration = 0
  private val artworkExecutor: ExecutorService = Executors.newSingleThreadExecutor()

  private var transientFocusLoss = false
  private var resumeAfterTransientFocus = false
  private var duckedByFocus = false
  private var pendingPositionUpdate: Runnable? = null
  private var lastPositionUpdateElapsed = 0L
  private var lastRenderedPositionMs = -1L

  private val noisyReceiver = object : BroadcastReceiver() {
    override fun onReceive(context: Context?, intent: Intent?) {
      if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
        handleBecomingNoisy()
      }
    }
  }

  private val focusChangeListener = AudioManager.OnAudioFocusChangeListener { focusChange ->
    when (focusChange) {
      AudioManager.AUDIOFOCUS_LOSS -> handleAudioFocusPermanentLoss("audioFocusLost")
      AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> handleAudioFocusTransientLoss()
      AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> handleAudioFocusDuck()
      AudioManager.AUDIOFOCUS_GAIN -> handleAudioFocusGain()
    }
  }

  private inner class PlaybackPlayer : SimpleBasePlayer(Looper.getMainLooper()) {
    override fun getState(): SimpleBasePlayer.State = buildPlayerState()

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
      MediaEventBridge.emitAction(if (playWhenReady) "play" else "pause", "mediaSession")
      return Futures.immediateFuture(null)
    }

    override fun handleStop(): ListenableFuture<*> {
      mainHandler.post { handleStopFromUser() }
      return Futures.immediateFuture(null)
    }

    override fun handleSeek(
      mediaItemIndex: Int,
      positionMs: Long,
      seekCommand: Int
    ): ListenableFuture<*> {
      when (seekCommand) {
        Player.COMMAND_SEEK_TO_NEXT,
        Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> MediaEventBridge.emitAction("next", "mediaSession")
        else -> {}
      }
      return Futures.immediateFuture(null)
    }

    override fun handleRelease(): ListenableFuture<*> = Futures.immediateFuture(null)

    fun refresh() {
      invalidateState()
    }
  }

  override fun onCreate() {
    super.onCreate()
    instance = this
    audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
    notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    createNotificationChannel()
    createMediaSession()
    registerNoisyReceiver()
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    when (intent?.action) {
      ACTION_UPDATE -> {
        val requestedPlaying = intent.getBooleanExtra(EXTRA_PLAYING, false)
        val durationExtra = intent.getLongExtra(EXTRA_DURATION_MS, -1L)
        applyState(
          playing = requestedPlaying,
          paused = intent.getBooleanExtra(EXTRA_PAUSED, false),
          title = intent.getStringExtra(EXTRA_TITLE) ?: "",
          artist = intent.getStringExtra(EXTRA_ARTIST) ?: "",
          canNext = intent.getBooleanExtra(EXTRA_CAN_NEXT, false),
          skipVoteOpen = intent.getBooleanExtra(EXTRA_SKIP_VOTE_OPEN, false),
          hostVoted = intent.getBooleanExtra(EXTRA_HOST_VOTED, false),
          positionMs = intent.getLongExtra(EXTRA_POSITION_MS, 0L).coerceAtLeast(0L),
          durationMs = durationExtra.takeIf { it > 0L },
          artworkPath = intent.getStringExtra(EXTRA_ARTWORK),
          startedForeground = requestedPlaying
        )
      }
      ACTION_PLAY -> MediaEventBridge.emitAction("play", "notification")
      ACTION_PAUSE -> MediaEventBridge.emitAction("pause", "notification")
      ACTION_NEXT -> MediaEventBridge.emitAction("next", "notification")
      ACTION_SKIP_VOTE -> MediaEventBridge.emitAction("skipVote", "notification")
      ACTION_SKIP_VOTE_KEEP -> MediaEventBridge.emitAction("skipVoteKeep", "notification")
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
    cancelPendingPositionUpdate()
    unregisterNoisyReceiver()
    if (duckedByFocus) {
      duckedByFocus = false
      MediaEventBridge.emitAction("unduck", "serviceDestroyed")
    }
    transientFocusLoss = false
    resumeAfterTransientFocus = false
    isPlaying = false
    isPaused = false
    artworkDecodeGeneration += 1
    artworkPath = null
    artworkBitmap = null
    artworkBytes = null
    artworkExecutor.shutdownNow()
    releaseWakeLock()
    abandonAudioFocus()
    if (isForeground) {
      stopForeground(Service.STOP_FOREGROUND_REMOVE)
      isForeground = false
    }
    cancelNotification()
    releaseMediaSession()
    if (instance === this) {
      instance = null
    }
    super.onDestroy()
  }

  private fun createMediaSession() {
    if (mediaSession != null) {
      return
    }
    val player = PlaybackPlayer()
    playbackPlayer = player
    val callback = object : MediaSession.Callback {
      override fun onConnectAsync(
        session: MediaSession,
        controller: MediaSession.ControllerInfo
      ): ListenableFuture<MediaSession.ConnectionResult> {
        val commands = MediaSession.ConnectionResult.DEFAULT_SESSION_COMMANDS.buildUpon()
          .add(SessionCommand(CUSTOM_ACTION_SKIP_VOTE, Bundle.EMPTY))
          .add(SessionCommand(CUSTOM_ACTION_SKIP_KEEP, Bundle.EMPTY))
          .build()
        val result = MediaSession.ConnectionResult.AcceptedResultBuilder(session, controller)
          .setAvailableSessionCommands(commands)
          .build()
        return Futures.immediateFuture(result)
      }

      override fun onCustomCommand(
        session: MediaSession,
        controller: MediaSession.ControllerInfo,
        customCommand: SessionCommand,
        args: Bundle
      ): ListenableFuture<SessionResult> {
        val action = customCommand.customAction
        if ((action != CUSTOM_ACTION_SKIP_VOTE && action != CUSTOM_ACTION_SKIP_KEEP) ||
          !skipVoteOpen || hostVoted
        ) {
          return Futures.immediateFuture(
            SessionResult(SessionResult.RESULT_ERROR_INVALID_STATE)
          )
        }
        when (action) {
          CUSTOM_ACTION_SKIP_VOTE -> MediaEventBridge.emitAction("skipVote", "mediaSession")
          CUSTOM_ACTION_SKIP_KEEP -> MediaEventBridge.emitAction("skipVoteKeep", "mediaSession")
        }
        return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
      }
    }
    mediaSession = MediaSession.Builder(this, player)
      .setId(MEDIA_SESSION_TAG)
      .setCallback(callback)
      .setSessionActivity(contentPendingIntent())
      .build()
  }

  private fun releaseMediaSession() {
    mediaSession?.let { session ->
      try {
        session.release()
      } catch (error: Throwable) {
        Log.w(TAG, "Unable to release media session", error)
      }
    }
    mediaSession = null
    playbackPlayer?.let { player ->
      try {
        player.release()
      } catch (error: Throwable) {
        Log.w(TAG, "Unable to release media player", error)
      }
    }
    playbackPlayer = null
  }

  private fun registerNoisyReceiver() {
    if (noisyReceiverRegistered) {
      return
    }
    val filter = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        registerReceiver(noisyReceiver, filter, Context.RECEIVER_NOT_EXPORTED)
      } else {
        @Suppress("DEPRECATION")
        registerReceiver(noisyReceiver, filter)
      }
      noisyReceiverRegistered = true
    } catch (error: Throwable) {
      Log.w(TAG, "Unable to register becoming-noisy receiver", error)
    }
  }

  private fun unregisterNoisyReceiver() {
    if (!noisyReceiverRegistered) {
      return
    }
    noisyReceiverRegistered = false
    try {
      unregisterReceiver(noisyReceiver)
    } catch (_: Throwable) {
    }
  }

  private fun buildPlayerState(): SimpleBasePlayer.State {
    val hasTrack = title.isNotBlank() || isPlaying || isPaused
    val commands = Player.Commands.Builder()
      .addAllReadOnlyCommands()
      .addIf(Player.COMMAND_PLAY_PAUSE, hasTrack)
      .add(Player.COMMAND_STOP)
      .addIf(Player.COMMAND_SEEK_TO_NEXT, hasTrack && canNext)
      .addIf(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, hasTrack && canNext)
      .build()
    val stateBuilder = SimpleBasePlayer.State.Builder()
      .setAvailableCommands(commands)
      .setIsLoading(false)
    if (!hasTrack) {
      return stateBuilder
        .setPlaylist(emptyList<SimpleBasePlayer.MediaItemData>())
        .setPlaybackState(Player.STATE_IDLE)
        .build()
    }
    val metadataBuilder = MediaMetadata.Builder()
      .setTitle(title.ifBlank { getString(R.string.media_notification_unknown_title) })
      .setArtist(artist.ifBlank { getString(R.string.media_notification_unknown_artist) })
      .setAlbumTitle(getString(R.string.app_name))
    val duration = durationMs
    if (duration != null && duration > 0L) {
      metadataBuilder.setDurationMs(duration)
    }
    val bytes = artworkBytes
    if (bytes != null && bytes.isNotEmpty()) {
      metadataBuilder.setArtworkData(bytes, MediaMetadata.PICTURE_TYPE_FRONT_COVER)
    }
    artworkPath?.let { path ->
      metadataBuilder.setArtworkUri(Uri.fromFile(File(path)))
    }
    val metadata = metadataBuilder.build()
    val mediaItem = MediaItem.Builder()
      .setMediaId("party-player-current")
      .setMediaMetadata(metadata)
      .build()
    val itemData = SimpleBasePlayer.MediaItemData.Builder("party-player-current")
      .setMediaItem(mediaItem)
      .setMediaMetadata(metadata)
      .setDurationUs(if (duration != null && duration > 0L) duration * 1000L else C.TIME_UNSET)
      .setIsSeekable(false)
      .build()
    val position = if (duration != null && duration > 0L) {
      positionMs.coerceIn(0L, duration)
    } else {
      positionMs.coerceAtLeast(0L)
    }
    return stateBuilder
      .setPlaylist(listOf(itemData))
      .setCurrentMediaItemIndex(0)
      .setContentPositionMs(position)
      .setPlayWhenReady(isPlaying, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
      .setPlaybackState(Player.STATE_READY)
      .build()
  }

  private fun applyState(
    playing: Boolean,
    paused: Boolean,
    title: String,
    artist: String,
    canNext: Boolean,
    skipVoteOpen: Boolean,
    hostVoted: Boolean,
    positionMs: Long,
    durationMs: Long?,
    artworkPath: String?,
    startedForeground: Boolean
  ) {
    val previousSemantic = semanticSignature()
    val previousPosition = this.positionMs
    val nextDuration = durationMs?.takeIf { it > 0L }
    this.title = title
    this.artist = artist
    this.canNext = canNext
    this.skipVoteOpen = skipVoteOpen
    this.hostVoted = hostVoted
    this.positionMs = positionMs.coerceAtLeast(0L)
    this.durationMs = nextDuration
    updateArtwork(artworkPath)

    if (playing) {
      if (requestAudioFocus()) {
        isPlaying = true
        isPaused = false
        if (transientFocusLoss) {
          transientFocusLoss = false
          resumeAfterTransientFocus = false
        }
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
      if (!transientFocusLoss) {
        if (duckedByFocus) {
          duckedByFocus = false
          MediaEventBridge.emitAction("unduck", "statePaused")
        }
        abandonAudioFocus()
      }
    }

    val semanticChanged = previousSemantic != semanticSignature()
    val positionChanged = previousPosition != this.positionMs

    var startedForegroundNow = false
    if (isPlaying) {
      if (semanticChanged) {
        refreshMediaImmediately()
      }
      if (!isForeground) {
        if (!startForegroundWithNotification()) {
          isPlaying = false
          isPaused = true
          releaseWakeLock()
          abandonAudioFocus()
          refreshMediaImmediately()
          postNotification()
          MediaEventBridge.emitAction("pause", "foregroundStartFailed")
          return
        }
        startedForegroundNow = true
      }
    } else if (startedForeground) {
      // Context.startForegroundService() requires startForeground() before leaving foreground.
      startForegroundWithNotification()
      startedForegroundNow = true
    }

    if (isPlaying) {
      if (semanticChanged) {
        if (!startedForegroundNow) {
          postNotification()
        }
      } else if (positionChanged) {
        schedulePositionUpdate()
      }
    } else if (isPaused) {
      if (isForeground) {
        stopForegroundDetach()
      }
      cancelPendingPositionUpdate()
      if (semanticChanged || positionChanged) {
        refreshMediaImmediately()
        if (!startedForegroundNow) {
          postNotification()
        }
      }
    } else {
      stopPlaybackAndService()
    }
  }

  private fun semanticSignature(): String =
    listOf(
      isPlaying,
      isPaused,
      title,
      artist,
      canNext,
      skipVoteOpen,
      hostVoted,
      durationMs,
      artworkPath
    ).joinToString("\u0000")

  private fun refreshMediaImmediately() {
    cancelPendingPositionUpdate()
    lastPositionUpdateElapsed = SystemClock.elapsedRealtime()
    lastRenderedPositionMs = positionMs
    if (playbackPlayer == null && (isPlaying || isPaused)) {
      createMediaSession()
    }
    playbackPlayer?.refresh()
  }

  private fun schedulePositionUpdate() {
    if (!isPlaying || positionMs == lastRenderedPositionMs) {
      return
    }
    if (pendingPositionUpdate != null) {
      return
    }
    val elapsed = SystemClock.elapsedRealtime() - lastPositionUpdateElapsed
    val delay = (POSITION_UPDATE_INTERVAL_MS - elapsed).coerceIn(50L, POSITION_UPDATE_INTERVAL_MS)
    val runnable = Runnable {
      pendingPositionUpdate = null
      if (!isPlaying) {
        return@Runnable
      }
      val now = SystemClock.elapsedRealtime()
      val sinceLast = now - lastPositionUpdateElapsed
      if (sinceLast < POSITION_UPDATE_INTERVAL_MS) {
        schedulePositionUpdate()
        return@Runnable
      }
      lastPositionUpdateElapsed = now
      lastRenderedPositionMs = positionMs
      playbackPlayer?.refresh()
      if (isPlaying || isPaused) {
        postNotification()
      }
    }
    pendingPositionUpdate = runnable
    mainHandler.postDelayed(runnable, delay)
  }

  private fun cancelPendingPositionUpdate() {
    pendingPositionUpdate?.let { mainHandler.removeCallbacks(it) }
    pendingPositionUpdate = null
  }

  private fun handleAudioFocusPermanentLoss(reason: String) {
    if (duckedByFocus) {
      duckedByFocus = false
      MediaEventBridge.emitAction("unduck", reason)
    }
    transientFocusLoss = false
    resumeAfterTransientFocus = false
    abandonAudioFocus()
    releaseWakeLock()
    if (!isPlaying) {
      return
    }
    isPlaying = false
    isPaused = true
    cancelPendingPositionUpdate()
    refreshMediaImmediately()
    if (isForeground) {
      stopForegroundDetach()
    }
    postNotification()
    MediaEventBridge.emitAction("pause", reason)
  }

  private fun handleAudioFocusTransientLoss() {
    if (!isPlaying) {
      return
    }
    transientFocusLoss = true
    resumeAfterTransientFocus = true
    isPlaying = false
    isPaused = true
    releaseWakeLock()
    cancelPendingPositionUpdate()
    refreshMediaImmediately()
    if (isForeground) {
      stopForegroundDetach()
    }
    postNotification()
    MediaEventBridge.emitAction("pause", "audioFocusTransient")
  }

  private fun handleAudioFocusDuck() {
    if (!isPlaying || duckedByFocus) {
      return
    }
    duckedByFocus = true
    MediaEventBridge.emitAction("duck", "audioFocusDuck")
  }

  private fun handleAudioFocusGain() {
    if (duckedByFocus) {
      duckedByFocus = false
      MediaEventBridge.emitAction("unduck", "audioFocusGain")
    }
    if (transientFocusLoss && resumeAfterTransientFocus && isPaused && !isPlaying) {
      transientFocusLoss = false
      resumeAfterTransientFocus = false
      isPlaying = true
      isPaused = false
      if (requestAudioFocus()) {
        acquireWakeLock()
        if (startForegroundWithNotification()) {
          refreshMediaImmediately()
          MediaEventBridge.emitAction("play", "audioFocusGain")
        } else {
          isPlaying = false
          isPaused = true
          releaseWakeLock()
          refreshMediaImmediately()
          postNotification()
          MediaEventBridge.emitAction("pause", "foregroundStartFailed")
        }
      } else {
        isPlaying = false
        isPaused = true
        MediaEventBridge.emitAction("pause", "audioFocusDenied")
      }
    } else if (!isPlaying) {
      transientFocusLoss = false
      resumeAfterTransientFocus = false
    }
  }

  private fun handleBecomingNoisy() {
    if (duckedByFocus) {
      duckedByFocus = false
      MediaEventBridge.emitAction("unduck", "becomingNoisy")
    }
    transientFocusLoss = false
    resumeAfterTransientFocus = false
    abandonAudioFocus()
    releaseWakeLock()
    if (!isPlaying) {
      return
    }
    isPlaying = false
    isPaused = true
    cancelPendingPositionUpdate()
    refreshMediaImmediately()
    if (isForeground) {
      stopForegroundDetach()
    }
    postNotification()
    MediaEventBridge.emitAction("pause", "becomingNoisy")
  }

  private fun handleStopFromUser() {
    if (duckedByFocus) {
      duckedByFocus = false
      MediaEventBridge.emitAction("unduck", "userStop")
    }
    transientFocusLoss = false
    resumeAfterTransientFocus = false
    MediaEventBridge.emitAction("stop", "userStop")
    stopPlaybackAndService()
  }

  private fun stopPlaybackAndService() {
    cancelPendingPositionUpdate()
    isPlaying = false
    isPaused = false
    title = ""
    artist = ""
    canNext = false
    skipVoteOpen = false
    hostVoted = false
    positionMs = 0L
    durationMs = null
    artworkPath = null
    artworkDecodeGeneration += 1
    artworkBitmap = null
    artworkBytes = null
    releaseWakeLock()
    abandonAudioFocus()
    if (isForeground) {
      stopForeground(Service.STOP_FOREGROUND_REMOVE)
      isForeground = false
    }
    cancelNotification()
    playbackPlayer?.refresh()
    releaseMediaSession()
    stopSelf()
  }

  private fun startForegroundWithNotification(): Boolean {
    if (mediaSession == null) {
      createMediaSession()
    }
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
    if (!isPlaying && !isPaused) {
      return
    }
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

  private fun updateArtwork(path: String?) {
    val normalized = path?.takeIf { it.isNotBlank() }
    if (normalized == artworkPath) {
      return
    }
    artworkPath = normalized
    artworkDecodeGeneration += 1
    artworkBitmap = null
    artworkBytes = null
    val generation = artworkDecodeGeneration
    if (normalized == null) {
      return
    }
    try {
      artworkExecutor.execute {
        val bitmap = decodeArtwork(normalized)
        val bytes = bitmap?.let { encodeArtwork(it) }
        mainHandler.post {
          if (generation != artworkDecodeGeneration || normalized != artworkPath) {
            return@post
          }
          artworkBitmap = bitmap
          artworkBytes = bytes
          if (isPlaying || isPaused) {
            refreshMediaImmediately()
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

  private fun encodeArtwork(bitmap: Bitmap): ByteArray? {
    return try {
      val output = ByteArrayOutputStream()
      if (bitmap.compress(Bitmap.CompressFormat.JPEG, 85, output)) {
        output.toByteArray()
      } else {
        null
      }
    } catch (_: Throwable) {
      null
    }
  }

  private fun contentPendingIntent(): PendingIntent {
    return PendingIntent.getActivity(
      this,
      REQUEST_CONTENT,
      Intent(this, MainActivity::class.java).apply {
        flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
      },
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )
  }

  private fun buildNotification(): Notification {
    val builder = NotificationCompat.Builder(this, CHANNEL_ID)
      .setSmallIcon(R.drawable.ic_stat_media)
      .setContentTitle(title.ifBlank { getString(R.string.media_notification_unknown_title) })
      .setContentText(artist.ifBlank { getString(R.string.media_notification_unknown_artist) })
      .setContentIntent(contentPendingIntent())
      .setOnlyAlertOnce(true)
      .setSilent(true)
      .setShowWhen(false)
      .setOngoing(isPlaying)
      .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
      .setCategory(NotificationCompat.CATEGORY_TRANSPORT)

    val artwork = artworkBitmap
    if (artwork != null && !artwork.isRecycled) {
      builder.setLargeIcon(artwork)
    }
    val duration = durationMs
    if (duration != null && duration > 0L) {
      val max = duration.coerceAtMost(Int.MAX_VALUE.toLong()).toInt().coerceAtLeast(1)
      val progress = positionMs.coerceIn(0L, duration).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
      builder.setProgress(max, progress, false)
    }

    val actions = ArrayList<NotificationCompat.Action>(5)
    val compact = ArrayList<Int>(3)
    if (isPlaying) {
      actions.add(
        NotificationCompat.Action.Builder(
          IconCompat.createWithResource(this, R.drawable.ic_media_pause),
          getString(R.string.media_action_pause),
          servicePendingIntent(ACTION_PAUSE, REQUEST_PAUSE)
        ).build()
      )
    } else {
      actions.add(
        NotificationCompat.Action.Builder(
          IconCompat.createWithResource(this, R.drawable.ic_media_play),
          getString(R.string.media_action_play),
          servicePendingIntent(ACTION_PLAY, REQUEST_PLAY)
        ).build()
      )
    }
    compact.add(actions.size - 1)
    if (canNext) {
      actions.add(
        NotificationCompat.Action.Builder(
          IconCompat.createWithResource(this, R.drawable.ic_media_next),
          getString(R.string.media_action_next),
          servicePendingIntent(ACTION_NEXT, REQUEST_NEXT)
        ).build()
      )
      compact.add(actions.size - 1)
    }
    if (skipVoteOpen && !hostVoted) {
      actions.add(
        NotificationCompat.Action.Builder(
          IconCompat.createWithResource(this, R.drawable.ic_media_skip_vote),
          getString(R.string.media_action_skip_vote),
          servicePendingIntent(ACTION_SKIP_VOTE, REQUEST_SKIP_VOTE)
        ).build()
      )
      if (compact.size < 3) {
        compact.add(actions.size - 1)
      }
      actions.add(
        NotificationCompat.Action.Builder(
          IconCompat.createWithResource(this, R.drawable.ic_media_keep),
          getString(R.string.media_action_keep),
          servicePendingIntent(ACTION_SKIP_VOTE_KEEP, REQUEST_SKIP_VOTE_KEEP)
        ).build()
      )
    }
    actions.add(
      NotificationCompat.Action.Builder(
        IconCompat.createWithResource(this, R.drawable.ic_media_stop),
        getString(R.string.media_action_stop),
        servicePendingIntent(ACTION_STOP, REQUEST_STOP)
      ).build()
    )
    for (action in actions) {
      builder.addAction(action)
    }

    mediaSession?.let { session ->
      val style = MediaStyleNotificationHelper.MediaStyle(session)
      if (compact.isNotEmpty()) {
        style.setShowActionsInCompactView(*compact.toIntArray())
      }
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
      .setWillPauseWhenDucked(false)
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
    private const val CUSTOM_ACTION_SKIP_VOTE = "skipVote"
    private const val CUSTOM_ACTION_SKIP_KEEP = "skipVoteKeep"
    private const val POSITION_UPDATE_INTERVAL_MS = 1000L

    private const val ACTION_UPDATE = "app.partyplayer.master.action.UPDATE_PLAYBACK"
    private const val ACTION_PLAY = "app.partyplayer.master.action.PLAY"
    private const val ACTION_PAUSE = "app.partyplayer.master.action.PAUSE"
    private const val ACTION_NEXT = "app.partyplayer.master.action.NEXT"
    private const val ACTION_SKIP_VOTE = "app.partyplayer.master.action.SKIP_VOTE"
    private const val ACTION_SKIP_VOTE_KEEP = "app.partyplayer.master.action.SKIP_VOTE_KEEP"
    private const val ACTION_STOP = "app.partyplayer.master.action.STOP"

    private const val EXTRA_PLAYING = "playing"
    private const val EXTRA_PAUSED = "paused"
    private const val EXTRA_TITLE = "title"
    private const val EXTRA_ARTIST = "artist"
    private const val EXTRA_CAN_NEXT = "canNext"
    private const val EXTRA_SKIP_VOTE_OPEN = "skipVoteOpen"
    private const val EXTRA_HOST_VOTED = "hostVoted"
    private const val EXTRA_POSITION_MS = "positionMs"
    private const val EXTRA_DURATION_MS = "durationMs"
    private const val EXTRA_ARTWORK = "artworkPath"

    private const val ARTWORK_MAX_SIZE = 512

    private const val REQUEST_CONTENT = 100
    private const val REQUEST_PLAY = 101
    private const val REQUEST_PAUSE = 102
    private const val REQUEST_NEXT = 103
    private const val REQUEST_STOP = 104
    private const val REQUEST_SKIP_VOTE = 105
    private const val REQUEST_SKIP_VOTE_KEEP = 106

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
      canNext: Boolean,
      positionMs: Long,
      durationMs: Long?,
      skipVoteOpen: Boolean,
      hostVoted: Boolean,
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
              canNext = canNext,
              skipVoteOpen = skipVoteOpen,
              hostVoted = hostVoted,
              positionMs = positionMs,
              durationMs = durationMs,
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
        putExtra(EXTRA_CAN_NEXT, canNext)
        putExtra(EXTRA_SKIP_VOTE_OPEN, skipVoteOpen)
        putExtra(EXTRA_HOST_VOTED, hostVoted)
        putExtra(EXTRA_POSITION_MS, positionMs)
        putExtra(EXTRA_DURATION_MS, durationMs ?: -1L)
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
