package dev.rustube.music

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

/**
 * Офлайн: плейлисты, альбомы и отдельные треки, сохранённые на телефон.
 * Файлы лежат в личной папке приложения `files/offline`:
 * `<id трека>.m4a` (или `.webm`), `covers/<sha1 адреса>.jpg` и `index.json` со списком сохранённого.
 */
object Offline {
    private const val WORKERS = 3

    /** Служебный список для треков, сохранённых поодиночке. */
    const val SINGLES = "singles"

    class Saved(val id: String, val title: String, val tracks: List<Track>)

    private val indexLock = Any()
    private val cancelled = HashSet<String>() // списки, скачивание которых надо остановить (их удалили)
    private val jobs = AtomicInteger(0)

    val dir: File get() = File(app.filesDir, "offline")

    /** Файл трека на диске или null. */
    fun file(id: String): File? {
        for (ext in arrayOf("m4a", "webm")) File(dir, "$id.$ext").let { if (it.isFile) return it }
        return null
    }

    fun has(id: String) = file(id) != null

    private fun coverFile(url: String) = File(File(dir, "covers"), sha1Hex(url) + ".jpg")

    /** Обложка: сохранённая на диск, если она есть, иначе сетевой адрес. */
    fun cover(url: String): String = coverFile(url).let { if (it.isFile) it.path else url }

    private fun read(): List<Saved> {
        val text = try {
            File(dir, "index.json").readText()
        } catch (_: Exception) {
            return emptyList()
        }
        val lists = try {
            JSONObject(text).optJSONArray("playlists")
        } catch (_: Exception) {
            null
        } ?: return emptyList()
        return (0 until lists.length()).mapNotNull { i ->
            val p = lists.optJSONObject(i) ?: return@mapNotNull null
            val tracks = p.optJSONArray("tracks") ?: JSONArray()
            Saved(
                p.optString("id"), p.optString("title"),
                (0 until tracks.length()).mapNotNull { j ->
                    val t = tracks.optJSONObject(j) ?: return@mapNotNull null
                    Track(t.optString("id"), t.optString("title"), t.optString("artist"), t.optInt("dur"), t.optString("thumb"))
                },
            )
        }
    }

    private fun write(lists: List<Saved>) {
        val array = JSONArray()
        for (p in lists) {
            val tracks = JSONArray()
            for (t in p.tracks) {
                tracks.put(JSONObject().put("id", t.id).put("title", t.title).put("artist", t.artist).put("dur", t.dur).put("thumb", t.thumb))
            }
            array.put(JSONObject().put("id", p.id).put("title", p.title).put("tracks", tracks))
        }
        dir.mkdirs()
        val tmp = File(dir, "index.json.tmp")
        tmp.writeText(JSONObject().put("playlists", array).toString())
        tmp.renameTo(File(dir, "index.json"))
    }

    fun isSaved(id: String) = read().any { it.id == id }

    /** Точная длительность сохранённого трека, 0 — неизвестна. */
    fun duration(track: String) = read().firstNotNullOfOrNull { p -> p.tracks.firstOrNull { it.id == track && it.dur > 0 }?.dur } ?: 0

    /** Сохранённые списки — строками для медиатеки. */
    fun links(): List<Row> = read().mapNotNull { p ->
        val ready = p.tracks.count { has(it.id) }
        if (ready == 0) return@mapNotNull null
        val sub = if (ready == p.tracks.size) tr("Треков: $ready", if (ready == 1) "1 song" else "$ready songs") else tr("Треков: $ready из ${p.tracks.size}", "$ready of ${p.tracks.size} songs")
        Row.Link("@offline:${p.id}", p.title, sub, p.tracks.firstOrNull { has(it.id) }?.thumb ?: "")
    }

    fun rows(id: String): List<Row>? = read().firstOrNull { it.id == id }?.tracks?.filter { has(it.id) }?.map { Row.Song(it) }

    /** Перечитать с диска, какие треки сохранены (для значков в списках). */
    fun refreshSaved() {
        val ids = dir.list()?.filter { it.endsWith(".m4a") || it.endsWith(".webm") }?.map { it.substringBeforeLast('.') }?.toSet() ?: emptySet()
        ui { S.saved = ids }
    }

    /** Сохранить плейлист или альбом на диск. */
    fun save(id: String, title: String) = start {
        report(tr("Офлайн: читаю список треков…", "Offline: reading the track list…"))
        // Офлайн-страница уже знает свой список; сетевой плейлист читаем целиком, с продолжениями.
        val known = read().firstOrNull { it.id == id }?.tracks
        var loaded = Api.browse(id)
        if (loaded == null && known == null) {
            report(tr("Офлайн: нет связи с YouTube Music", "Offline: cannot reach YouTube Music"))
            return@start
        }
        val rows = ArrayList(loaded?.first ?: emptyList())
        var token = loaded?.second
        for (i in 0 until 60) {
            loaded = Api.browseMore(token ?: break) ?: break
            if (loaded.first.isEmpty()) break
            rows.addAll(loaded.first)
            token = loaded.second
        }
        val tracks = ArrayList<Track>()
        for (t in rows.mapNotNull { (it as? Row.Song)?.track } + (known ?: emptyList())) {
            if (tracks.none { it.id == t.id }) tracks.add(t)
        }
        if (tracks.isEmpty()) {
            report(tr("Офлайн: в плейлисте нет треков", "Offline: the playlist has no tracks"))
            return@start
        }
        downloadAll(id, title, tracks)
    }

    /** Сохранить один трек: он попадает в общий список «Скачанные треки». */
    fun saveTrack(track: Track) = start {
        val tracks = ArrayList(read().firstOrNull { it.id == SINGLES }?.tracks ?: emptyList())
        if (tracks.none { it.id == track.id }) tracks.add(track)
        downloadAll(SINGLES, tr("Скачанные треки", "Downloaded songs"), tracks)
    }

    private fun report(message: String) = ui { S.status = message }

    /** Пока идёт скачивание, работает сервис с уведомлением: система не усыпит приложение. */
    private fun start(job: () -> Unit) {
        if (jobs.getAndIncrement() == 0) {
            try {
                app.startForegroundService(Intent(app, DownloadService::class.java))
            } catch (_: Exception) {
            }
        }
        bg {
            try {
                job()
            } finally {
                if (jobs.decrementAndGet() == 0) app.stopService(Intent(app, DownloadService::class.java))
                ui {
                    S.libraryStale = true
                    Nav.refreshActions()
                }
            }
        }
    }

    private fun isCancelled(list: String) = synchronized(cancelled) { list in cancelled }

    /** Записать список в индекс и докачать недостающие файлы в несколько потоков. */
    private fun downloadAll(id: String, title: String, wanted: List<Track>) {
        synchronized(cancelled) { cancelled.remove(id) }
        synchronized(indexLock) {
            val lists = read()
            // Длительности уже скачанных треков сохраняем.
            val known = lists.flatMap { it.tracks }.filter { it.dur > 0 }.associateBy { it.id }
            val tracks = wanted.map { t -> known[t.id]?.let { t.copy(dur = it.dur) } ?: t }
            write(lists.filter { it.id != id } + Saved(id, title, tracks))
        }
        ui { Nav.refreshActions() }
        File(dir, "covers").mkdirs()

        val total = wanted.size
        val done = AtomicInteger(wanted.count { has(it.id) })
        val failed = AtomicInteger(0)
        val todo = ArrayDeque(wanted.filter { !has(it.id) })
        val threads = (0 until WORKERS).map {
            Thread {
                while (true) {
                    val track = synchronized(todo) { todo.removeFirstOrNull() } ?: break
                    if (isCancelled(id)) break
                    val stream = Api.download(track.id, { s -> File(dir, "${track.id}.${if (s.webm) "webm" else "m4a"}") }, { isCancelled(id) })
                    if (stream == null) {
                        failed.incrementAndGet()
                        continue
                    }
                    if (stream.seconds > 0) setDuration(track.id, stream.seconds)
                    if (track.thumb.startsWith("http")) {
                        val cover = coverFile(track.thumb)
                        if (!cover.isFile) Api.fetch(bigThumb(track.thumb))?.let { cover.writeBytes(it) }
                    }
                    ui { S.saved = S.saved + track.id }
                    val n = done.incrementAndGet()
                    report(tr("Офлайн: $n из $total", "Offline: $n of $total"))
                }
            }.also { it.start() }
        }
        threads.forEach { it.join() }
        if (isCancelled(id)) return
        report(
            if (failed.get() == 0) tr("Офлайн: «$title» сохранён ($total)", "Offline: “$title” saved ($total)")
            else tr("Офлайн: сохранено ${done.get()} из $total, не удалось: ${failed.get()}", "Offline: saved ${done.get()} of $total, failed: ${failed.get()}"),
        )
    }

    private fun setDuration(track: String, seconds: Int) = synchronized(indexLock) {
        write(read().map { p -> Saved(p.id, p.title, p.tracks.map { if (it.id == track) it.copy(dur = seconds) else it }) })
    }

    /** Удалить офлайн-копию: убрать из индекса и стереть файлы, на которые никто больше не ссылается. */
    fun remove(id: String) {
        synchronized(cancelled) { cancelled.add(id) }
        bg {
            synchronized(indexLock) { write(read().filter { it.id != id }) }
            sweep(false)
            ui { Nav.refreshActions() }
        }
    }

    /** Стереть файлы, которых нет в индексе; `partials` — заодно недокачанные. */
    fun sweep(partials: Boolean) {
        synchronized(indexLock) {
            val tracks = read().flatMap { it.tracks }
            val ids = tracks.map { it.id }.toSet()
            val covers = tracks.map { coverFile(it.thumb).name }.toSet()
            dir.listFiles()?.forEach { f ->
                val name = f.name
                val audio = name.endsWith(".m4a") || name.endsWith(".webm")
                if (f.isFile && ((audio && name.substringBeforeLast('.') !in ids) || (partials && name.endsWith(".download")))) f.delete()
            }
            File(dir, "covers").listFiles()?.forEach { if (it.name !in covers) it.delete() }
        }
        refreshSaved()
    }
}

/** Держит приложение активным, пока качаются треки. Самой работы здесь нет — она в `Offline`. */
class DownloadService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel("downloads", tr("Скачивание", "Downloads"), NotificationManager.IMPORTANCE_LOW),
        )
        val notification = Notification.Builder(this, "downloads")
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(tr("Скачиваю музыку для офлайна", "Downloading music for offline"))
            .setOngoing(true)
            .build()
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(2, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
            } else {
                startForeground(2, notification)
            }
        } catch (_: Exception) {
            stopSelf()
        }
        return START_NOT_STICKY
    }

    /** Android 15+: система ограничивает такие сервисы по времени — завершаемся по её сигналу. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        stopSelf()
    }
}
