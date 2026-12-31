@file:androidx.annotation.OptIn(UnstableApi::class)

package dev.rustube.music

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicIntegerArray
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.sin
import kotlin.random.Random

// ---------- эквалайзер ----------

/**
 * Эквалайзер: 10 полос, обрабатывает звук прямо в конвейере плеера.
 * Каждая полоса — пиковый фильтр второго порядка («Audio EQ Cookbook», R. Bristow-Johnson).
 */
object Eq : BaseAudioProcessor() {
    val BANDS = doubleArrayOf(32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0)
    val LABELS = arrayOf("32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k")
    const val MAX_DB = 12.0
    private const val Q = 1.41

    /** (название ru, название en, усиление по полосам в дБ) */
    val PRESETS: List<Triple<String, String, DoubleArray>> = listOf(
        Triple("Ровно", "Flat", DoubleArray(10)),
        Triple("Бас", "Bass boost", doubleArrayOf(6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)),
        Triple("Рок", "Rock", doubleArrayOf(5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 1.0, 3.0, 4.0, 5.0)),
        Triple("Поп", "Pop", doubleArrayOf(-1.0, 0.0, 2.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0, -1.0)),
        Triple("Вокал", "Vocal", doubleArrayOf(-3.0, -2.0, 0.0, 2.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0)),
        Triple("Электроника", "Electronic", doubleArrayOf(5.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 2.0, 4.0, 5.0)),
        Triple("Верха", "Treble boost", doubleArrayOf(0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0)),
    )

    // Усиления в десятых долях дБ; version растёт при каждом изменении, чтобы звуковой поток
    // пересчитал коэффициенты.
    private val gains = AtomicIntegerArray(10)
    private val version = AtomicInteger(1)

    fun gain(band: Int) = gains.get(band) / 10.0

    fun setGain(band: Int, db: Double, save: Boolean = true) {
        val tenths = Math.round(db.coerceIn(-MAX_DB, MAX_DB) * 10).toInt()
        gains.set(band, tenths)
        version.incrementAndGet()
        if (save) Prefs.put("eq$band", tenths)
    }

    fun isFlat() = (0 until 10).all { gains.get(it) == 0 }

    fun load() {
        for (band in 0 until 10) gains.set(band, Prefs.int("eq$band", 0))
        version.incrementAndGet()
    }

    // Состояние звукового потока.
    private var seen = 0
    private var active = false
    private var preamp = 1f
    private var rate = 44100
    private var channels = 2
    private val coefs = Array(10) { floatArrayOf(1f, 0f, 0f, 0f, 0f) } // b0 b1 b2 a1 a2
    private var memory = Array(2) { Array(10) { FloatArray(2) } } // состояние фильтров по каналам

    override fun onConfigure(inputAudioFormat: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat {
        // Плеер отдаёт 16-битный звук; другие форматы проходят мимо эквалайзера без изменений.
        if (inputAudioFormat.encoding != C.ENCODING_PCM_16BIT) return AudioProcessor.AudioFormat.NOT_SET
        rate = inputAudioFormat.sampleRate
        channels = inputAudioFormat.channelCount
        memory = Array(channels) { Array(10) { FloatArray(2) } }
        seen = 0
        return inputAudioFormat
    }

    private fun update() {
        seen = version.get()
        var boost = 0.0
        active = false
        for (i in 0 until 10) {
            val db = gain(i)
            boost = maxOf(boost, db)
            val c = coefs[i]
            if (db == 0.0 || BANDS[i] >= rate / 2.0) {
                c[0] = 1f; c[1] = 0f; c[2] = 0f; c[3] = 0f; c[4] = 0f
                continue
            }
            active = true
            val a = 10.0.pow(db / 40.0)
            val w = 2.0 * PI * BANDS[i] / rate
            val alpha = sin(w) / (2.0 * Q)
            val a0 = 1.0 + alpha / a
            c[0] = ((1.0 + alpha * a) / a0).toFloat()
            c[1] = (-2.0 * cos(w) / a0).toFloat()
            c[2] = ((1.0 - alpha * a) / a0).toFloat()
            c[3] = (-2.0 * cos(w) / a0).toFloat()
            c[4] = ((1.0 - alpha / a) / a0).toFloat()
        }
        // Усиленные полосы поднимают общий уровень — приглушаем, чтобы не было перегруза.
        preamp = 10.0.pow(-boost * 0.7 / 20.0).toFloat()
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        if (!inputBuffer.hasRemaining()) return
        if (seen != version.get()) update()
        val out = replaceOutputBuffer(inputBuffer.remaining())
        if (!active) {
            out.put(inputBuffer)
        } else {
            var channel = 0
            while (inputBuffer.remaining() >= 2) {
                var x = inputBuffer.short / 32768f
                val mem = memory[channel]
                for (i in 0 until 10) {
                    val c = coefs[i]
                    val z = mem[i]
                    val y = c[0] * x + z[0]
                    z[0] = c[1] * x - c[3] * y + z[1]
                    z[1] = c[2] * x - c[4] * y
                    x = y
                }
                out.putShort((x * preamp * 32767f).coerceIn(-32768f, 32767f).toInt().toShort())
                channel = if (channel + 1 == channels) 0 else channel + 1
            }
        }
        out.flip()
    }

    override fun onFlush() {
        for (ch in memory) for (band in ch) band.fill(0f)
    }
}

// ---------- источник звука ----------

/**
 * Отдаёт плееру звук трека по адресу `rustube://t/<id>`: с диска, если трек сохранён,
 * иначе с YouTube — кусками по мегабайту (целиком файл отдаётся со скоростью воспроизведения).
 */
class TrackSource : BaseDataSource(true) {
    private var uri: Uri? = null
    private var id = ""
    private var file: RandomAccessFile? = null
    private var stream: Stream? = null
    private var response: okhttp3.Response? = null
    private var body: InputStream? = null
    private var chunkBytes = 0L
    private var pos = 0L
    private var end = -1L // -1 — длина неизвестна
    private var opened = false

    override fun open(dataSpec: DataSpec): Long {
        uri = dataSpec.uri
        id = dataSpec.uri.lastPathSegment ?: throw IOException("bad uri")
        transferInitializing(dataSpec)
        pos = dataSpec.position
        val local = Offline.file(id)
        val total = if (local != null) {
            file = RandomAccessFile(local, "r").also { it.seek(pos) }
            local.length()
        } else {
            val s = Api.stream(id) ?: throw IOException("no stream for $id")
            stream = s
            if (s.length > 0) s.length else -1L
        }
        end = when {
            dataSpec.length != C.LENGTH_UNSET.toLong() -> pos + dataSpec.length
            else -> total
        }
        opened = true
        transferStarted(dataSpec)
        return if (end >= 0) end - pos else C.LENGTH_UNSET.toLong()
    }

    private fun closeChunk() {
        try {
            response?.close()
        } catch (_: Exception) {
        }
        response = null
        body = null
    }

    private fun openChunk(retry: Boolean = true): InputStream? {
        val s = stream ?: return null
        val r = Api.openRange(s, pos)
        if (r.code == 416) {
            r.close()
            return null
        }
        if (!r.isSuccessful) {
            r.close()
            // Адрес устарел: берём свежий и пробуем ещё раз.
            if (retry && (r.code == 403 || r.code == 410)) {
                Api.distrust(id)
                stream = Api.stream(id) ?: throw IOException("no stream for $id")
                return openChunk(false)
            }
            throw IOException("HTTP ${r.code}")
        }
        response = r
        chunkBytes = 0
        return r.body.byteStream().also { body = it }
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (end >= 0 && pos >= end) return C.RESULT_END_OF_INPUT
        val want = if (end >= 0) minOf(length.toLong(), end - pos).toInt() else length
        file?.let { f ->
            val n = f.read(buffer, offset, want)
            if (n < 0) return C.RESULT_END_OF_INPUT
            pos += n
            bytesTransferred(n)
            return n
        }
        while (true) {
            val input = body ?: openChunk() ?: return C.RESULT_END_OF_INPUT
            val n = input.read(buffer, offset, want)
            if (n > 0) {
                pos += n
                chunkBytes += n
                bytesTransferred(n)
                return n
            }
            closeChunk()
            if (chunkBytes == 0L) return C.RESULT_END_OF_INPUT // пустой кусок — данных больше нет
        }
    }

    override fun getUri(): Uri? = uri

    override fun close() {
        closeChunk()
        try {
            file?.close()
        } catch (_: Exception) {
        }
        file = null
        stream = null
        if (opened) {
            opened = false
            transferEnded()
        }
    }
}

// ---------- плеер и очередь ----------

object Playback : Player.Listener {
    private var exo: ExoPlayer? = null
    private var syncing = false
    private var errors = 0

    fun player(): ExoPlayer = exo ?: build(app).also { exo = it }

    private fun build(context: Context): ExoPlayer {
        val renderers = object : DefaultRenderersFactory(context) {
            override fun buildAudioSink(context: Context, enableFloatOutput: Boolean, enableAudioTrackPlaybackParams: Boolean): AudioSink =
                DefaultAudioSink.Builder(context).setAudioProcessors(arrayOf<AudioProcessor>(Eq)).build()
        }
        // Буфер с большим запасом: трек целиком скачивается за секунду-другую и дальше играет из памяти,
        // так что провалы сети и «засыпание» Wi-Fi на звук не влияют.
        val load = DefaultLoadControl.Builder()
            .setBufferDurationsMs(60_000, 900_000, 1_000, 2_000)
            .setPrioritizeTimeOverSizeThresholds(true)
            .build()
        val attributes = AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build()
        return ExoPlayer.Builder(context, renderers)
            .setMediaSourceFactory(DefaultMediaSourceFactory(DataSource.Factory { TrackSource() }))
            .setLoadControl(load)
            .setAudioAttributes(attributes, true) // пауза на время звонка и других звуков
            .setHandleAudioBecomingNoisy(true) // пауза, когда вынули наушники
            .setWakeMode(C.WAKE_MODE_NETWORK) // не давать процессору и Wi-Fi уснуть, пока играет
            .build()
            .also {
                it.addListener(this)
                it.volume = gain(S.volume)
                it.repeatMode = if (S.repeat == 2) Player.REPEAT_MODE_ONE else Player.REPEAT_MODE_OFF
            }
    }

    fun release() {
        exo?.release()
        exo = null
        S.playing = false
    }

    private fun item(t: Track): MediaItem {
        val meta = MediaMetadata.Builder().setTitle(t.title).setArtist(t.artist)
        if (t.thumb.isNotEmpty()) {
            val cover = Offline.cover(t.thumb)
            meta.setArtworkUri(if (cover.startsWith("/")) Uri.fromFile(java.io.File(cover)) else Uri.parse(bigThumb(cover)))
        }
        return MediaItem.Builder().setMediaId(t.id).setUri("rustube://t/${t.id}").setMediaMetadata(meta.build()).build()
    }

    /** Привести список плеера к очереди, не трогая трек, который сейчас играет. */
    private fun sync() {
        val p = player()
        val ids = S.queue.map { it.id }
        val have = (0 until p.mediaItemCount).map { p.getMediaItemAt(it).mediaId }
        if (have == ids) return
        syncing = true
        try {
            val index = p.currentMediaItemIndex
            if (S.started && have.getOrNull(index) != null && have[index] == ids.getOrNull(S.pos)) {
                if (index + 1 < p.mediaItemCount) p.removeMediaItems(index + 1, p.mediaItemCount)
                if (index > 0) p.removeMediaItems(0, index)
                if (S.pos > 0) p.addMediaItems(0, S.queue.subList(0, S.pos).map(::item))
                if (S.pos + 1 < S.queue.size) p.addMediaItems(S.queue.subList(S.pos + 1, S.queue.size).map(::item))
            } else {
                p.setMediaItems(S.queue.map(::item), S.pos.coerceIn(0, maxOf(0, S.queue.size - 1)), 0L)
            }
        } finally {
            syncing = false
        }
    }

    private fun noteHeard(id: String) {
        S.heard.remove(id)
        S.heard.addLast(id)
        if (S.heard.size > 300) S.heard.removeFirst()
    }

    fun playIndex(i: Int) {
        if (i !in S.queue.indices) return
        S.pos = i
        S.started = true
        S.status = ""
        errors = 0
        noteHeard(S.queue[i].id)
        sync()
        val p = player()
        p.seekTo(i, 0L)
        p.prepare()
        p.play()
    }

    /** Один трек + автоочередь из похожей музыки. */
    fun startRadio(t: Track) {
        val generation = ++S.radioGen
        S.queue = listOf(t)
        S.queuePage = null
        S.unshuffled = null
        S.started = false
        playIndex(0)
        bg {
            val tracks = Api.radio(t.id) ?: emptyList()
            ui {
                if (S.radioGen != generation) return@ui
                S.liked = S.liked + tracks.filter { it.liked }.map { it.id }
                val known = S.queue.map { it.id }.toHashSet()
                S.queue = S.queue + tracks.filter { known.add(it.id) }
                sync()
            }
        }
    }

    /** Плейлист или альбом: в очередь идут все треки страницы, играем с выбранного. */
    fun playCollection(page: Page, row: Int) {
        var pos = page.rows.take(row).count { it is Row.Song }
        var tracks = page.rows.mapNotNull { (it as? Row.Song)?.track }
        if (pos >= tracks.size) return
        S.unshuffled = null
        // Плейлист может ещё догружаться: остальные треки попадут в очередь по мере загрузки.
        S.queuePage = page.id
        if (S.shuffle) {
            // Выбранный трек играет первым, остальные — в случайном порядке.
            S.unshuffled = tracks
            val chosen = tracks[pos]
            tracks = listOf(chosen) + shuffled(tracks.filterIndexed { i, _ -> i != pos }, S.heard)
            pos = 0
        }
        S.queue = tracks
        S.radioGen++ // отменяем дозагрузку радио от прошлого трека
        S.started = false
        playIndex(pos)
    }

    /** Догруженные треки плейлиста попадают в очередь. */
    fun append(tracks: List<Track>) {
        val queue = S.queue.toMutableList()
        val known = queue.map { it.id }.toHashSet()
        for (t in tracks) {
            if (!known.add(t.id)) continue
            S.unshuffled = S.unshuffled?.plus(t)
            if (S.shuffle) {
                // Новые треки вмешиваются в ещё не сыгранную часть очереди.
                val from = (S.pos + 1).coerceAtMost(queue.size)
                queue.add(from + Random.nextInt(queue.size - from + 1), t)
            } else {
                queue.add(t)
            }
        }
        S.queue = queue
        sync()
    }

    /** Поставить трек сразу после текущего. */
    fun playNext(t: Track) {
        if (S.queue.isEmpty()) {
            startRadio(t)
            return
        }
        val current = S.current?.id
        if (t.id == current) return
        val queue = S.queue.filter { it.id != t.id }.toMutableList()
        val at = if (S.started) queue.indexOfFirst { it.id == current } + 1 else 0
        queue.add(at.coerceIn(0, queue.size), t)
        S.queue = queue
        if (S.started) S.pos = queue.indexOfFirst { it.id == current }.coerceAtLeast(0)
        sync()
        S.status = tr("Сыграет следующим: ${t.title}", "Plays next: ${t.title}")
    }

    fun toggleShuffle() {
        S.shuffle = !S.shuffle
        Prefs.put("shuffle", if (S.shuffle) 1 else 0)
        if (S.shuffle) {
            // Перемешиваем только то, что ещё впереди.
            val from = if (S.started) S.pos + 1 else 0
            if (from < S.queue.size) {
                S.unshuffled = S.queue
                S.queue = S.queue.take(from) + shuffled(S.queue.drop(from), S.heard)
            }
        } else {
            S.unshuffled?.let { original ->
                val current = S.current?.id
                S.pos = original.indexOfFirst { it.id == current }.coerceAtLeast(0)
                S.queue = original
            }
            S.unshuffled = null
        }
        sync()
    }

    fun cycleRepeat() {
        S.repeat = (S.repeat + 1) % 3
        Prefs.put("repeat", S.repeat)
        player().repeatMode = if (S.repeat == 2) Player.REPEAT_MODE_ONE else Player.REPEAT_MODE_OFF
    }

    /** Очередь доиграла до конца (или нажали «дальше» на последнем треке). */
    private fun wrap() {
        if (S.repeat == 1 && S.queue.isNotEmpty()) {
            if (S.shuffle && S.queue.size > 2) {
                // Новый круг — новый порядок, и не с только что игравшего трека.
                val last = S.queue.getOrNull(S.pos)?.id
                val fresh = shuffled(S.queue, ArrayDeque()).toMutableList()
                if (fresh[0].id == last) java.util.Collections.swap(fresh, 0, 1 + Random.nextInt(fresh.size - 1))
                S.queue = fresh
            }
            S.started = false
            playIndex(0)
        } else {
            player().pause()
        }
    }

    fun next() {
        val p = player()
        if (S.pos + 1 < S.queue.size) {
            p.seekToNextMediaItem()
            if (p.playbackState == Player.STATE_IDLE) p.prepare()
            p.play()
        } else {
            wrap()
        }
    }

    fun previous() {
        val p = player()
        if (p.currentPosition > 3000 || S.pos == 0) p.seekTo(0L) else p.seekToPreviousMediaItem()
    }

    /** Предыдущий трек без оговорок (для свайпа): `previous` сначала возвращает к началу текущего. */
    fun stepBack() {
        val p = player()
        if (S.pos == 0) {
            p.seekTo(0L)
            return
        }
        p.seekToPreviousMediaItem()
        if (p.playbackState == Player.STATE_IDLE) p.prepare()
        p.play()
    }

    /** Ползунок громкости идёт по квадрату: так его ход на слух равномерный. */
    private fun gain(volume: Float) = volume * volume

    /** Громкость самого плеера (0–1); громкость телефона не меняется. `save` — запомнить на будущее. */
    fun setVolume(volume: Float, save: Boolean) {
        S.volume = volume.coerceIn(0f, 1f)
        exo?.volume = gain(S.volume)
        if (save) Prefs.put("volume", Math.round(S.volume * 100))
    }

    fun toggle() {
        val p = player()
        when {
            p.mediaItemCount == 0 -> if (S.queue.isNotEmpty()) {
                playIndex(S.pos)
            }
            p.playbackState == Player.STATE_IDLE -> {
                p.prepare()
                p.play()
            }
            p.playbackState == Player.STATE_ENDED -> {
                p.seekTo(0L)
                p.play()
            }
            else -> p.playWhenReady = !p.playWhenReady
        }
    }

    fun seekTo(ms: Long) = player().seekTo(ms)

    /** Позиция и длительность текущего трека в миллисекундах (длительность 0 — пока неизвестна). */
    fun progress(): Pair<Long, Long> {
        val p = exo ?: return 0L to 0L
        val known = p.duration.takeIf { it != C.TIME_UNSET && it > 0 } ?: ((S.current?.dur ?: 0) * 1000L)
        return p.currentPosition.coerceAtLeast(0) to known
    }

    // ---------- события плеера ----------

    override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
        if (syncing || mediaItem == null) return
        val i = player().currentMediaItemIndex
        if (S.queue.getOrNull(i)?.id != mediaItem.mediaId) return
        S.pos = i
        S.started = true
        errors = 0
        noteHeard(mediaItem.mediaId)
        if (S.lyricsOpen) Nav.loadLyrics()
    }

    override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
        S.playing = playWhenReady
    }

    override fun onPlaybackStateChanged(state: Int) {
        S.loading = state == Player.STATE_BUFFERING
        if (state == Player.STATE_READY) S.status = S.status.takeIf { it != tr("Не удалось получить трек", "Could not get the track") } ?: ""
        if (state == Player.STATE_ENDED) {
            if (S.repeat == 1) wrap() else S.playing = false
        }
    }

    override fun onPlayerError(error: PlaybackException) {
        android.util.Log.w("RusTube", "playback error", error)
        S.status = tr("Не удалось получить трек", "Could not get the track")
        S.current?.let { Api.forget(it.id) }
        val p = player()
        // Сбойный трек пропускаем, но не бесконечно: без сети остановимся.
        if (++errors <= 3 && S.pos + 1 < S.queue.size) {
            p.seekToNextMediaItem()
            p.prepare()
        } else {
            p.pause()
        }
    }
}

/**
 * Собственное перемешивание.
 * 1. Честная случайная перестановка (Фишер — Йетс).
 * 2. Треки каждого исполнителя расставляются по очереди равномерно, со случайным сдвигом
 *    и небольшим разбросом: один исполнитель не идёт пачкой, но и узора не слышно.
 * 3. То, что играло недавно, уходит во вторую половину очереди.
 * 4. Оставшихся соседей одного исполнителя разводим.
 */
fun shuffled(source: List<Track>, heard: Collection<String>): List<Track> {
    val n = source.size
    if (n < 2) return source
    val tracks = source.shuffled()
    val groups = HashMap<String, MutableList<Int>>()
    tracks.forEachIndexed { i, t ->
        val artist = t.artist.trim().lowercase()
        groups.getOrPut(artist.ifEmpty { t.id }) { ArrayList() }.add(i)
    }
    val key = DoubleArray(n)
    for (members in groups.values) {
        val count = members.size.toDouble()
        val phase = Random.nextDouble() / count
        members.forEachIndexed { j, i -> key[i] = phase + (j + (Random.nextDouble() - 0.5) * 0.4) / count }
    }
    val recent = heard.toList().takeLast(n / 2).toHashSet()
    tracks.forEachIndexed { i, t -> if (t.id in recent) key[i] += 10.0 } // заведомо дальше любого свежего трека
    val sorted = tracks.indices.sortedBy { key[it] }.map { tracks[it] }.toMutableList()
    val fresh = sorted.count { it.id !in recent }
    separateArtists(sorted, 0, fresh)
    separateArtists(sorted, fresh, n)
    return sorted
}

private fun sameArtist(a: Track, b: Track): Boolean {
    val x = a.artist.trim()
    return x.isNotEmpty() && x.equals(b.artist.trim(), ignoreCase = true)
}

/**
 * Если два трека одного исполнителя оказались рядом, второй меняется местами с ближайшим
 * чужим треком дальше по списку, а если таких уже нет — переставляется назад, между чужими.
 */
private fun separateArtists(tracks: MutableList<Track>, from: Int, to: Int) {
    for (i in from + 1 until to) {
        if (!sameArtist(tracks[i], tracks[i - 1])) continue
        val j = (i + 1 until to).firstOrNull { !sameArtist(tracks[it], tracks[i - 1]) }
        if (j != null) {
            tracks.add(i, tracks.removeAt(j))
            continue
        }
        val p = (from until i).firstOrNull { !sameArtist(tracks[it], tracks[i]) && (it == from || !sameArtist(tracks[it - 1], tracks[i])) }
        if (p != null) tracks.add(p, tracks.removeAt(i))
    }
}

// ---------- сервис ----------

/**
 * Воспроизведение идёт в сервисе переднего плана: система не выгружает и не усыпляет приложение,
 * пока играет музыка, а управление доступно из шторки, с экрана блокировки и с гарнитуры.
 */
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null

    override fun onCreate() {
        super.onCreate()
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaSession.Builder(this, Playback.player()).setSessionActivity(open).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    /** Приложение смахнули из списка недавних: если музыка не играет — завершаемся. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        val p = Playback.player()
        if (!p.playWhenReady || p.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        session?.release()
        session = null
        Playback.release()
        super.onDestroy()
    }
}
